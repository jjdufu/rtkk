# 05 · 线上 13 节点存量集群（`v1.37.2`）零业务窗口分阶段热修复与回滚手册

本手册针对线上已运行的 13 节点集群（控制面 `host-p31~33` `.31~.33` 16G；工作节点 `host-p40~47` 64G、`host-p48~49` 48G；同二层 `192.168.26.0/24`，VIP `192.168.26.30:6443`，私库 `192.168.26.3/rtkk`）制定四阶段收敛步骤、验收指标与单步回滚指令。

---

## 0. 变更前强制快照与基线留存（在 `host-p31` 执行）

开始任何热修操作前，先落盘一份 `0600` 权限的外部 `etcd` 快照与当前核心对象备份：

```bash
install -d -m 0700 /var/backups/etcd /var/backups/k8s-pre-hotfix
umask 0077
ETCDCTL_API=3 /usr/local/bin/etcdctl \
  --endpoints=https://127.0.0.1:2379 \
  --cacert=/etc/ssl/etcd/ssl/ca.pem \
  --cert=/etc/ssl/etcd/ssl/etcd.pem \
  --key=/etc/ssl/etcd/ssl/etcd-key.pem \
  snapshot save "/var/backups/etcd/pre-phase2-$(date +%Y%m%d-%H%M%S).db"

kubectl --kubeconfig=/etc/kubernetes/admin.conf -n kube-system get \
  cm/cilium-config cm/nodelocaldns cm/kubelet-config ds/nodelocaldns deploy/coredns -o yaml \
  > /var/backups/k8s-pre-hotfix/kube-system-baseline.yaml
cp -a /etc/kubernetes/addons /var/backups/k8s-pre-hotfix/addons-bak
```

---

## 1. 阶段一：无中断底座止血（GAP-01 / GAP-06 / GAP-02）

### 1.1 修复 13 台节点内网 NTP 授时（GAP-01）

在全部 13 台节点（`host-p31~33`、`host-p40~49`）按 `chrony` / `systemd-timesyncd` 互斥分支写入内网可达 NTP 源（以 `<INTERNAL_NTP_IP>` 表示机房内网授时地址或 PVE `chrony` 网关 IP）：

```bash
if systemctl list-unit-files chrony.service >/dev/null 2>&1 && command -v chronyd >/dev/null 2>&1; then
  install -d -m 0755 /etc/chrony/sources.d
  printf 'server %s iburst\n' "<INTERNAL_NTP_IP>" > /etc/chrony/sources.d/99-rtkk-ntp.sources
  chmod 0644 /etc/chrony/sources.d/99-rtkk-ntp.sources
  systemctl restart chrony
else
  install -d -m 0755 /etc/systemd/timesyncd.conf.d
  cat > /etc/systemd/timesyncd.conf.d/99-rtkk-ntp.conf <<'EOF'
[Time]
NTP=<INTERNAL_NTP_IP>
EOF
  chmod 0644 /etc/systemd/timesyncd.conf.d/99-rtkk-ntp.conf
  timedatectl set-ntp true
  systemctl restart systemd-timesyncd
fi
```

- **验收标准**：13 台节点执行 `timedatectl show -p NTPSynchronized --value` 均输出 `yes`。

### 1.2 收敛 13 台节点 VM 脏页与 Swap 内核参数（GAP-06）

在全部 13 台节点幂等更新并立即加载 `/etc/sysctl.d/99-kubernetes.conf`（有则原地覆盖、无则追加，不写入 `dirty_*_ratio` 以防覆盖字节阈值）：

```bash
touch /etc/sysctl.d/99-kubernetes.conf
while IFS='=' read -r k v; do
  [ -z "$k" ] && continue
  if grep -Eq "^[[:space:]]*${k}[[:space:]]*=" /etc/sysctl.d/99-kubernetes.conf; then
    sed -i -E "s|^[[:space:]]*${k}[[:space:]]*=.*|${k} = ${v}|" /etc/sysctl.d/99-kubernetes.conf
  else
    printf '%s = %s\n' "$k" "$v" >> /etc/sysctl.d/99-kubernetes.conf
  fi
done <<'EOF'
vm.swappiness=1
vm.dirty_background_bytes=67108864
vm.dirty_bytes=268435456
net.core.somaxconn=32768
net.netfilter.nf_conntrack_max=262144
EOF
sysctl --system
```

- **验收标准**：`sysctl -n vm.dirty_bytes vm.dirty_ratio vm.swappiness` 输出 `268435456`、`0`、`1`。

### 1.3 CoreDNS 扩容 3 副本、跨节点硬打散与 PDB（GAP-02）

在 `host-p31` 执行（零流量中断）：

```bash
kubectl --kubeconfig=/etc/kubernetes/admin.conf -n kube-system patch deploy coredns --type='strategic' -p '{
  "spec": {
    "replicas": 3,
    "template": {
      "spec": {
        "topologySpreadConstraints": [{
          "maxSkew": 1,
          "topologyKey": "kubernetes.io/hostname",
          "whenUnsatisfiable": "DoNotSchedule",
          "labelSelector": {"matchLabels": {"k8s-app": "kube-dns"}}
        }]
      }
    }
  }
}'

kubectl --kubeconfig=/etc/kubernetes/admin.conf apply -f - <<'EOF'
apiVersion: policy/v1
kind: PodDisruptionBudget
metadata:
  name: coredns
  namespace: kube-system
spec:
  maxUnavailable: 1
  selector:
    matchLabels:
      k8s-app: kube-dns
EOF
```

- **验收标准**：`kubectl -n kube-system get pod -l k8s-app=kube-dns -o wide` 显示 3 个 `Running` 副本分布于 3 台不同宿主机。

---

## 2. 阶段二：控制面滚动加固（BUG-03 / GAP-05）

### 2.1 逐台更新 `kube-vip` 租约至 `15 / 10 / 2`（BUG-03）

严格按**先非 VIP 持有节点（`host-p32` → `host-p33`）、最后当前 VIP 持有节点（`host-p31`）**顺序逐台操作，每台间隔 20 秒观察静态 Pod 重建 `Running`：

```bash
sed -i \
  -e '/name: vip_leaseduration/{n;s/value: "5"/value: "15"/}' \
  -e '/name: vip_renewdeadline/{n;s/value: "3"/value: "10"/}' \
  -e '/name: vip_retryperiod/{n;s/value: "1"/value: "2"/}' \
  /etc/kubernetes/manifests/kube-vip.yaml
```

- **验收标准**：`curl -sk https://192.168.26.30:6443/readyz` 返回 `ok`，`kube-vip` 与 `cilium-operator` 重启计数停止增长。

### 2.2 逐台滚动加固外部 `etcd` 并部署 `0600` 定时快照（GAP-05）

1. 先在 `host-p31` 确认当前 Leader（`etcdctl endpoint status -w table`），**严格按 Follower → Follower → Leader 顺序**逐台编辑 `/etc/systemd/system/etcd.service`：
   - 在 `ExecStart` 末尾追加 `--quota-backend-bytes=4294967296`、`--auto-compaction-mode=periodic`、`--auto-compaction-retention=1h`；
   - 将 `LimitNOFILE=65536` 更新为 `LimitNOFILE=1048576`；
   - 执行 `systemctl daemon-reload && systemctl restart etcd`，待 3 节点全部 `endpoint health` 恢复健康后再操作下一台。
2. 对历史 74% 碎片执行一次在线压缩与逐台 `defrag`（Follower 优先，零 `jq` 外部工具依赖）：
   ```bash
   rev="$(ETCDCTL_API=3 /usr/local/bin/etcdctl --endpoints=https://127.0.0.1:2379 --cacert=/etc/ssl/etcd/ssl/ca.pem --cert=/etc/ssl/etcd/ssl/etcd.pem --key=/etc/ssl/etcd/ssl/etcd-key.pem endpoint status -w fields | awk -F' : ' '/"Revision"/ {print $2; exit}')"
   ETCDCTL_API=3 /usr/local/bin/etcdctl --endpoints=https://127.0.0.1:2379 --cacert=/etc/ssl/etcd/ssl/ca.pem --cert=/etc/ssl/etcd/ssl/etcd.pem --key=/etc/ssl/etcd/ssl/etcd-key.pem compact "$rev"
   # 随后按 host-p32 -> host-p33 -> host-p31 逐台单点执行 defrag
   ```
3. 在 `host-p31`（或全部 3 台 `etcd` 节点）部署 `rtkk-etcd-snapshot.service`（`UMask=0077`，目录 `/var/backups/etcd` 权限 `0700`）与 `rtkk-etcd-snapshot.timer`（每 `6h` 快照，保留 7 天）。

---

## 3. 阶段三：数据面一次性切换（零业务窗口，预计东西向瞬断 30～60s）

### 3.1 Cilium 切换同二层 `native` 直连 + LRP + `socketLB`（GAP-04 / BUG-02 / BUG-04）

1. 在 `host-p31` 更新 `/etc/kubernetes/addons/cilium-values.yaml`：
   - 将 `routingMode: "tunnel"` / `tunnelProtocol: "vxlan"` 替换为：
     ```yaml
     routingMode: "native"
     ipv4NativeRoutingCIDR: "10.233.0.0/18"
     autoDirectNodeRoutes: true
     bpf:
       masquerade: true
     localRedirectPolicies:
       enabled: true
     socketLB:
       enabled: true
       hostNamespaceOnly: true
     k8sClientRateLimit:
       qps: 20
       burst: 40
     ```
2. 从 `rtkk` 控制机将离线 Chart 归档上传至 `host-p31:/tmp/cilium-chart.tgz`，在 `host-p31` 重新渲染并下发：
   ```bash
   # 在 rtkk 控制机工作区执行：
   # scp ./downloads/tar/cilium-chart.tgz root@192.168.26.31:/tmp/cilium-chart.tgz

   helm template cilium /tmp/cilium-chart.tgz \
     --namespace kube-system --kube-version 1.37.2 \
     -f /etc/kubernetes/addons/cilium-values.yaml > /etc/kubernetes/addons/cilium.yaml
   chmod 0600 /etc/kubernetes/addons/cilium.yaml
   rm -f /tmp/cilium-chart.tgz
   kubectl --kubeconfig=/etc/kubernetes/admin.conf apply -f /etc/kubernetes/addons/cilium.yaml
   kubectl --kubeconfig=/etc/kubernetes/admin.conf -n kube-system rollout restart ds/cilium deploy/cilium-operator
   kubectl --kubeconfig=/etc/kubernetes/admin.conf -n kube-system rollout status ds/cilium --timeout=180s
   kubectl --kubeconfig=/etc/kubernetes/admin.conf wait --for=condition=Established --timeout=60s crd/ciliumlocalredirectpolicies.cilium.io
   ```

### 3.2 `nodelocaldns` 切换至 Pod 网络 + `CiliumLocalRedirectPolicy`（BUG-02）

1. 更新 `/etc/kubernetes/addons/nodelocaldns.yaml`（按 [02-STEP02](./02-STEP02-CILIUM-KPR-LRP-AND-DNS-HA.md) §3.3 规格：移除 `hostNetwork: true`、`privileged: true` 与 `xtables-lock`，保持 `dnsPolicy: Default`，Corefile `bind 0.0.0.0` + `health :9254`，参数 `-localip 169.254.20.10 -conf /etc/Corefile -upstreamsvc kube-dns-upstream -skipteardown=true -setupinterface=false -setupiptables=false -metrics-listen-address 0.0.0.0:9353`，并附加 `CiliumLocalRedirectPolicy/nodelocaldns`），执行 `kubectl --kubeconfig=/etc/kubernetes/admin.conf apply -f /etc/kubernetes/addons/nodelocaldns.yaml`。
2. 待 13 个新 `nodelocaldns` Pod 全部 `Running` 且出现在 `kubectl -n kube-system get cep` 后，在全部 13 台节点清理旧虚拟接口：
   ```bash
   ip link delete nodelocaldns 2>/dev/null || true
   ip link delete cilium_vxlan 2>/dev/null || true
   ```

### 3.3 下线冗余 `kube-proxy` 并即刻清空 13 节点残留 `KUBE-*` 规则（BUG-01）

1. 在 `host-p31` 移除 `kube-proxy` DaemonSet 与 ConfigMap：
   ```bash
   kubectl --kubeconfig=/etc/kubernetes/admin.conf -n kube-system delete ds/kube-proxy cm/kube-proxy --ignore-not-found=true
   ```
2. 紧接着在全部 13 台节点清理宿主机残留 `KUBE-*` iptables/ipvs 规则，杜绝旧链在阶段三与阶段四之间同 Cilium eBPF 抢占 Service 流量：
   ```bash
   if iptables -t nat -S KUBE-SERVICES >/dev/null 2>&1; then
     if ! ctr -n k8s.io images ls -q | grep -qx '192.168.26.3/rtkk/kube-proxy:v1.37.2'; then
       ctr -n k8s.io images pull --hosts-dir /etc/containerd/certs.d 192.168.26.3/rtkk/kube-proxy:v1.37.2
     fi
     ctr -n k8s.io run --rm --net-host --privileged 192.168.26.3/rtkk/kube-proxy:v1.37.2 kp-clean kube-proxy --cleanup
   fi
   ```

- **验收标准**：
  - `kubectl -n kube-system get cep -l k8s-app=nodelocaldns` 返回 13 个 Endpoint；
  - 13 台节点执行 `iptables -t nat -S KUBE-SERVICES` 均返回非零（残留链清空）；
  - 任一业务测试 Pod 执行 `nslookup kubernetes.default.svc.cluster.local 10.233.64.10` 成功，且所在节点 `nodelocaldns` Pod `:9353/metrics` 中 `coredns_dns_requests_total` 计数递增。
- **阶段三紧急回滚**：若东西向网络或 DNS 异常，`kubectl --kubeconfig=/etc/kubernetes/admin.conf delete clrp -n kube-system nodelocaldns --ignore-not-found=true`，并用 `/var/backups/k8s-pre-hotfix/addons-bak/` 备份的 `cilium.yaml` 与 `nodelocaldns.yaml` 重新 `kubectl apply` 及 `rollout restart ds/cilium ds/nodelocaldns`。

---

## 4. 阶段四：Kubelet `.conf` 分档预留与存储/指标加固（GAP-03 / GAP-06 / GAP-07）

1. **分档落盘 Kubelet `.conf` drop-in 配置并滚动重启**：
   - 同步更新 `kube-system/kubelet-config` ConfigMap 注入稳健基线；
   - 在全部 13 台节点的 `/etc/systemd/system/kubelet.service` `ExecStart` 中补齐 `--config-dir=/etc/kubernetes/kubelet.conf.d`，并 `install -d -m 0755 /etc/kubernetes/kubelet.conf.d`；
   - `host-p31~33`（16G Master）写入 `/etc/kubernetes/kubelet.conf.d/90-rtkk-tuning.conf`（必须使用 `.conf` 后缀并声明 `apiVersion: kubelet.config.k8s.io/v1beta1` 与 `kind: KubeletConfiguration`）：设置 `systemReserved`/`kubeReserved` 各 `cpu: 500m, memory: 512Mi, ephemeral-storage: 2Gi`，`evictionHard.memory.available: 500Mi`，`serializeImagePulls: false`，`maxParallelImagePulls: 3`，`containerLogMaxSize: 50Mi`，`containerLogMaxFiles: 5`；
   - `host-p40~49`（48G/64G Worker）写入 `/etc/kubernetes/kubelet.conf.d/90-rtkk-tuning.conf`：设置 `systemReserved`/`kubeReserved` 各 `cpu: 500m, memory: 1Gi, ephemeral-storage: 2Gi`，`evictionHard.memory.available: 1Gi`，`evictionSoft.memory.available: 2Gi`（`1m30s`），以及相同的并行拉取与日志轮转参数；
   - 按 `kubectl cordon <node>` → `systemctl daemon-reload && systemctl restart kubelet` → 确认节点 `Ready` 后 `kubectl uncordon <node>` 顺序逐台滚动执行。
2. **新增 `local-retain` StorageClass、最小权限 RBAC 与离线 `metrics-server`（GAP-07）**：
   - 应用收紧后的 `openebs-maya-operator` `ClusterRole`（含 `events.k8s.io` 写入权限）并创建并存的 `local-retain` StorageClass（`reclaimPolicy: Retain`，保留存量不可变的 `local` 类）；
   - 按需在 `host-p31~33` 的 `/etc/kubernetes/manifests/kube-apiserver.yaml` 逐台滚动补齐 `- --enable-aggregator-routing=true`，使用 `rtkk mirror-image` 或 `sync-images` 将 `metrics-server:v0.8.1` 推入 `192.168.26.3/rtkk` 后下发 `metrics-server.yaml`（含 `/tmp` `emptyDir` 与聚合 RBAC），验证 `kubectl top nodes` 正常返回 13 节点指标。
