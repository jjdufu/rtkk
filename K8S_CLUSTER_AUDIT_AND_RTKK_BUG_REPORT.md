# Kubernetes 集群体检、问题根因与 `rtkk` 源码关联审计报告

- **审计对象（线上集群）**：13 节点 Kubernetes `v1.37.2`（3 Master `host-p31~33` + 10 Worker `host-p40~49`，Debian 13 / `6.12.107+deb13-amd64` / `containerd://2.4.2` / `Cilium v1.20.5` / 外部 `etcd 3.7.4` / `kube-vip v1.3.2` / `nodelocaldns 1.27.1` / `OpenEBS LocalPV 4.6.0`）
- **底座拓扑**：10 台 Dell PowerEdge R740（PVE `9.3.1` / `7.0.14-33-pve`，1GbE `tg3` 物理口，`host11~18` 为 128G、`host19~20` 为 64G；13 台 VM 同处二层网段 `192.168.26.0/24`，VIP `192.168.26.30:6443`）
- **审计对象（部署工程）**：当前目录 `rtkk`（Rust + YAML 编排引擎，核心配置位于 `configs/`）
- **核验日期**：2026-12-14

---

## 一、实测健康底座（确认无误、无需改动）

以下部分已在线上实测确认配置正确，改造时保持现状即可：

1. **节点与运行态基线**：13/13 节点 `Ready`，全集群无异常 Pod；Swap 已关闭；`containerd 2.4.2`（`config.toml` v3、`overlayfs`、`SystemdCgroup = true`）与 `kubelet`（`cgroupDriver: systemd`）完全对齐。
2. **证书与镜像缓存**：`kubeadm certs check-expiration` 确认全部控制面与 CA 证书有效期 99 年（至 `2126-10-29`）；Harbor（`192.168.26.3/rtkk`）与 `certs.d` 透明镜像加速正常。
3. **外部 `etcd 3.7.4` 集群共识**：3 节点（`.31/.32/.33`）全部在线无 `alarm`，`Leader = host-p31`，`RAFT TERM = 11`，`RAFT INDEX = RAFT APPLIED INDEX = 11879333`。
4. **部分 OS 网络参数**：`bbr`、`somaxconn=32768`、`tcp_max_syn_backlog=32768`、`nf_conntrack_max=262144`、`fs.inotify.max_user_watches=524288`、`fs.inotify.max_user_instances=8192` 已生效。

---

## 二、问题总览矩阵（按优先级排序）

| 编号 | 级别 | 类别 | 线上实测现象 | 根因归属（`rtkk` 源码位置） | 线上热修影响 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **BUG-01** | **P0** | 代码 Bug | Cilium 已开 `kube-proxy-replacement: true`，但 13 台节点同时运行 `kube-proxy (iptables)` | [configs/deploy.yaml](configs/deploy.yaml#L645-L648)、[configs/templates/cilium-values.yaml.gtmpl](configs/templates/cilium-values.yaml.gtmpl#L29-L38)、[configs/roles/cni-cilium/tasks/main.yaml](configs/roles/cni-cilium/tasks/main.yaml#L49-L50) | 无感/短瞬重连 |
| **BUG-02** | **P0** | 代码 Bug | `nodelocaldns` 默认走 iptables 劫持 `10.233.64.10:53`，与 Cilium KPR eBPF 转发面冲突 | [configs/templates/nodelocaldns.yaml.gtmpl](configs/templates/nodelocaldns.yaml.gtmpl#L118-L120)、[configs/templates/kubeadm-config.yaml.gtmpl](configs/templates/kubeadm-config.yaml.gtmpl#L45-L46) | 滚动切换 |
| **GAP-01** | **P0** | 模板缺失 | 节点 `System clock synchronized: no`，`timesyncd` 连公网 `ntp.tencent.com` 报 `Packet count: 0` | [configs/roles/debian13-preflight/tasks/main.yaml](configs/roles/debian13-preflight/tasks/main.yaml#L1-L126) | 无中断 |
| **GAP-02** | **P0** | 模板缺失 | CoreDNS 两个副本全挤在单节点 `host-p46`，仅软反亲和、无 PDB | [configs/deploy.yaml](configs/deploy.yaml#L645-L656)（沿用 `kubeadm` 默认 CoreDNS） | 无中断 |
| **GAP-03** | **P0** | 模板缺失 | Kubelet 无 `systemReserved`/`kubeReserved`，`evictionHard.memory.available=100Mi` | [configs/templates/kubeadm-config.yaml.gtmpl](configs/templates/kubeadm-config.yaml.gtmpl#L42-L48) | 逐台重启 kubelet |
| **BUG-03** | **P1** | 代码 Bug | `cilium-operator` 重启 28/30 次（`192.168.26.30:6443 no route to host`），`kube-vip` 租约写死 `5s/3s/1s` 且内联重复两份 | [configs/deploy.yaml](configs/deploy.yaml#L569-L638)、[configs/deploy.yaml](configs/deploy.yaml#L737-L806) | 逐台更新静态 Pod |
| **BUG-04** | **P1** | 代码回归 | 当前 `cilium-values.yaml.gtmpl` 在 `$l2` 启用块中丢失 `k8sClientRateLimit`（线上旧版存在 `20/40`） | [configs/templates/cilium-values.yaml.gtmpl](configs/templates/cilium-values.yaml.gtmpl#L39-L45) | 仅影响后续新部署/重渲染 |
| **GAP-04** | **P1** | 模板缺失 | 13 台 VM 同二层 `192.168.26.0/24` + 1GbE，Cilium 却写死 `tunnel/vxlan`、`bpf-lb-sock: false` | [configs/templates/cilium-values.yaml.gtmpl](configs/templates/cilium-values.yaml.gtmpl#L27-L28) | **瞬断 Pod 东西向几十秒（趁零业务改）** |
| **GAP-05** | **P1** | 模板缺失 | `etcd` 无 `--quota-backend-bytes`（默认 2.1G）、无 `--auto-compaction`，碎片率已达 74%，无定时快照 | [configs/templates/etcd.service.gtmpl](configs/templates/etcd.service.gtmpl#L8-L28) | 逐台滚动重启 etcd |
| **GAP-06** | **P1** | 模板缺失 | Kubelet `serializeImagePulls: true`；VM `vm.dirty_ratio=10`（64G 机积压 6.4G 脏页）、`swappiness=10` | [configs/templates/kubeadm-config.yaml.gtmpl](configs/templates/kubeadm-config.yaml.gtmpl#L42-L48)、[configs/deploy.yaml](configs/deploy.yaml#L103-L132) | 无中断 |
| **BUG-05** | **P2** | 代码 Bug | 3 处 `kubectl` 调用未传 `--kubeconfig=/etc/kubernetes/admin.conf`，`become` 场景易失败 | [configs/roles/addon-nodelocaldns/tasks/main.yaml](configs/roles/addon-nodelocaldns/tasks/main.yaml#L9)、[configs/roles/addon-openebs/tasks/main.yaml](configs/roles/addon-openebs/tasks/main.yaml#L9)、[configs/deploy.yaml](configs/deploy.yaml#L846) | 仅影响部署期 |
| **GAP-07** | **P2** | 模板缺失 | OpenEBS 默认 `Delete` 且 ClusterRole 权限过宽（`secrets`/`pods/exec` 全 `*`）；缺 `metrics-server` 与 Cilium LB/Gateway 基线 | [configs/templates/local-volume.yaml.gtmpl](configs/templates/local-volume.yaml.gtmpl#L16-L53) | 无中断 |
| **GAP-08** | **P2** | 体验缺口 | 仅初始化 `root` 的 `$HOME/.kube/config`，普通 SSH 登录用户（如 `jwczjzl`）无法直接用 `kubectl` | [configs/deploy.yaml](configs/deploy.yaml#L649-L651)、[configs/deploy.yaml](configs/deploy.yaml#L734-L736) | 无中断 |

---

## 三、实锤代码级 Bug 深度剖析

### BUG-01 [P0]：开启 Cilium KPR / L2 后未跳过或清理 `kube-proxy`，双数据面冲突

#### 1. 线上实测现象
- `/etc/kubernetes/addons/cilium-values.yaml` 与线上 `cm/cilium-config` 明确为：
  ```yaml
  kubeProxyReplacement: "true"
  k8sServiceHost: "192.168.26.30"
  k8sServicePort: 6443
  l2announcements:
    enabled: true
  ```
- 但 `kube-system` 同时运行着 13 个 `daemonset.apps/kube-proxy`（`192.168.26.3/rtkk/kube-proxy:v1.37.2`），且 `cm/kube-proxy` 中 `mode: iptables`。

#### 2. 风险与故障机理
- Cilium KPR 开启后在 eBPF TC / cgroup 层直接完成 ClusterIP / NodePort / ExternalIP / LoadBalancer 负载均衡与 DNAT；
- `kube-proxy` 仍在所有节点持续 watch Endpoints/EndpointSlices 并刷写全套 `KUBE-SERVICES` / `KUBE-SVC-*` / `KUBE-NODEPORTS` iptables 链；
- 后果：① 双倍 CPU/内存与 API Server Watch 负载；② `KUBE-MARK-MASQ`、NodePort 监听端口占用及 conntrack 标记互相干扰，极易出现回包不对称或偶发超时；③ 排障时 iptables 规则与 `cilium bpf lb list` 互相误导。

#### 3. `rtkk` 源码关联
1. [configs/templates/cilium-values.yaml.gtmpl](configs/templates/cilium-values.yaml.gtmpl#L29-L38)：
   ```gotemplate
   {{- $kpr := ne (printf "%v" (default false .cilium_kube_proxy_replacement)) "false" }}
   {{- $l2 := ne (printf "%v" (default false .cilium_l2_announcements)) "false" }}
   {{- if or $kpr $l2 }}
   kubeProxyReplacement: "true"
   ```
   只要用户开启 `cilium_l2_announcements: true`，即便 `cilium_kube_proxy_replacement: false`，模板也会**隐式强制开启 `kubeProxyReplacement: "true"`**。
2. [configs/deploy.yaml](configs/deploy.yaml#L645-L648)：
   ```yaml
   - name: Initialize first Kubernetes control plane node
     shell: "kubeadm init --config /etc/kubernetes/kubeadm-config.yaml --upload-certs"
   ```
   **从未判断 KPR 状态以追加 `--skip-phases=addon/kube-proxy`**。
3. [configs/roles/cni-cilium/tasks/main.yaml](configs/roles/cni-cilium/tasks/main.yaml#L49-L50)：
   直接 `kubectl apply -f /etc/kubernetes/addons/cilium.yaml`，没有清理已有 `kube-proxy` DaemonSet 与 ConfigMap。

#### 4. 存量集群热修复方案
```bash
# 1. 在 host-p31 删除 kube-proxy DaemonSet 与 ConfigMap
kubectl -n kube-system delete ds kube-proxy
kubectl -n kube-system delete cm kube-proxy

# 2. 在 13 台节点逐台清理残留 KUBE-* iptables 规则（推荐在确认 Cilium KPR 接管正常后执行）
# 可借助临时 kube-proxy --cleanup 或直接删 KUBE-* 链：
iptables-save | grep -vE 'KUBE-|CILIUM_.*KUBE' # 先检查，避免误清 Cilium/nodelocaldns 规则
# 最稳妥方式：在单节点运行一次 kube-proxy 镜像的 --cleanup 标志，或重启节点自动以空 iptables 拉起 Cilium
```
*(注：最干净无副作用的清理方式是先删 `ds/kube-proxy` 与 `cm/kube-proxy`，后续结合 Kubelet/Cilium 变更窗口逐台重启节点即可彻底清空残留 `KUBE-*` 链。)*

#### 5. `rtkk` 源码修复方案
- **修改 [configs/deploy.yaml](configs/deploy.yaml#L645-L648)**：按条件跳过 `addon/kube-proxy` 阶段：
  ```yaml
  - name: Initialize first Kubernetes control plane node
    shell: 'kubeadm init --config /etc/kubernetes/kubeadm-config.yaml --upload-certs{{- if and (eq (default "cilium" .cni_plugin) "cilium") (or (ne (printf "%v" (default false .cilium_kube_proxy_replacement)) "false") (ne (printf "%v" (default false .cilium_l2_announcements)) "false")) }} --skip-phases=addon/kube-proxy{{- end }}'
  ```
- **修改 [configs/roles/cni-cilium/tasks/main.yaml](configs/roles/cni-cilium/tasks/main.yaml#L49-L51)**：增加幂等清理步骤（兼容存量升级/重跑场景）：
  ```yaml
  - name: Remove kube-proxy DaemonSet when Cilium kubeProxyReplacement is enabled
    shell: "kubectl --kubeconfig=/etc/kubernetes/admin.conf -n kube-system delete ds/kube-proxy cm/kube-proxy --ignore-not-found=true"
    when: 'or (ne (printf "%v" (default false .cilium_kube_proxy_replacement)) "false") (ne (printf "%v" (default false .cilium_l2_announcements)) "false")'
  ```
- **补充单测**：在 [test/configs_render_tests.rs](test/configs_render_tests.rs) 中断言 KPR/L2 开启时 `deploy.yaml` 渲染含 `--skip-phases=addon/kube-proxy`。

---

### BUG-02 [P0]：`addon-nodelocaldns` 与 Cilium `kubeProxyReplacement: true` 存在数据面冲突

#### 1. 线上实测现象
- 集群同时启用 `Cilium kube-proxy-replacement: true` 与 `daemonset/nodelocaldns`（`13/13` 运行中）。
- `host-p31` 上 `ip -br addr` 显示 `nodelocaldns` dummy 接口绑了两个地址：`169.254.20.10/32` 和 `10.233.64.10/32`。
- `/etc/kubernetes/kubeadm-config.yaml` 中 Kubelet 的 `clusterDNS` 仍是 `10.233.64.10`（`kube-dns` Service ClusterIP）。

#### 2. 风险与故障机理
- `nodelocaldns` 默认以 `-setupiptables=true` 启动，在宿主机 iptables `raw` 表 `PREROUTING`/`OUTPUT` 中插 `NOTRACK` 规则并绑定本地 `10.233.64.10:53`，意图让同机 Pod 访问 `10.233.64.10` 时走本机 `node-cache`；
- **但在 Cilium KPR 模式下**：
  - Pod 发起到 `10.233.64.10:53` 的包先进入 **Cilium eBPF**（`bpf_lxc` 或 `bpf_sock`），Cilium 查 eBPF Service Map 把它直接 DNAT 到后端 `coredns` Pod IP（跨节点发往 `host-p46`），**根本不经过 `nodelocaldns` 的 iptables 规则**；
  - 换句话说，当前 13 个 `nodelocaldns` Pod **白占资源却几乎没有命中缓存**，且若打开 `bpf-lb-sock: true` 会与 `nodelocaldns` 的本地 `10.233.64.10` 绑定产生更隐蔽的拦截分歧。

#### 3. `rtkk` 源码关联
- [configs/templates/nodelocaldns.yaml.gtmpl](configs/templates/nodelocaldns.yaml.gtmpl#L118-L126)：
  ```yaml
  args:
    - -localip
    - "{{ .nodelocaldns_ip }},{{ .cluster_dns_ip }}"
    - -conf
    - /etc/Corefile
    - -upstreamsvc
    - kube-dns-upstream
  ```
  未判断 Cilium KPR 模式；未下发 `CiliumLocalRedirectPolicy`；也未在 KPR 模式下传入 `-skipteardown=true -setupiptables=false`。
- [configs/templates/kubeadm-config.yaml.gtmpl](configs/templates/kubeadm-config.yaml.gtmpl#L45-L46)：
  ```yaml
  clusterDNS:
    - {{ .cluster_dns_ip }}
  ```
  未在启用 `nodelocaldns` + KPR 时改为 `{{ .nodelocaldns_ip }}`（方案 A），或配套 `CiliumLocalRedirectPolicy`（方案 B）。

#### 4. 解决方案（二选一，推荐方案 B 无缝兼容）
- **方案 A（最简，新部署推荐）**：当 `addons.nodelocaldns == true` 且 Cilium KPR 开启时：
  1. `kubeadm-config.yaml.gtmpl` 中 `clusterDNS` 直接填 `{{ .nodelocaldns_ip }}`（`169.254.20.10`）；
  2. `nodelocaldns` 参数改为 `-localip "{{ .nodelocaldns_ip }}"` + `-setupiptables=false` + `-skipteardown=true`（纯本地 link-local 监听，完全不碰 iptables，不与 `kube-dns` ClusterIP 冲突）。
- **方案 B（存量集群零重启 Pod 推荐，Cilium 官方标准）**：
  1. 在 Cilium 配置启用 `localRedirectPolicy: true`（`enable-local-redirect-policy: "true"`）；
  2. `nodelocaldns` 改为仅监听 `{{ .nodelocaldns_ip }}`（`169.254.20.10`）且关闭 iptables 操作（`-setupiptables=false -skipteardown=true`）；
  3. 部署 `CiliumLocalRedirectPolicy`，将发往 `kube-dns` ClusterIP（`10.233.64.10:53` UDP/TCP）的流量在 eBPF 层透明重定向至本机 `nodelocaldns` Pod：
     ```yaml
     apiVersion: cilium.io/v2
     kind: CiliumLocalRedirectPolicy
     metadata:
       name: nodelocaldns
       namespace: kube-system
     spec:
       redirectFrontend:
         serviceMatcher:
           serviceName: kube-dns
           namespace: kube-system
       redirectBackend:
         localEndpointSelector:
           matchLabels:
             k8s-app: nodelocaldns
         toPorts:
           - port: "53"
             name: dns
             protocol: UDP
           - port: "53"
             name: dns-tcp
             protocol: TCP
     ```

---

### BUG-03 [P1]：`kube-vip` 租约过激写死（`5s/3s/1s`）且内联重复两份，导致 VIP 闪断与 `cilium-operator` 反复重启

#### 1. 线上实测现象
- `cilium-operator` 两副本异常累计重启 **`28` / `30` 次**：
  ```text
  cilium-operator-7d9cd74ccd-f56cv  host-p44  Running  RESTARTS=28
  cilium-operator-7d9cd74ccd-r2vgm  host-p43  Running  RESTARTS=30
  ```
- 上次退出日志实证：
  ```text
  level=fatal msg="failed to start: Get \"https://192.168.26.30:6443/api/v1/namespaces/kube-system\": dial tcp 192.168.26.30:6443: connect: no route to host"
  level=fatal msg="Leader election lost, shutting down."
  ```
- `kube-vip` 静态 Pod 实测重启 `5 / 4 / 2` 次，其 env 写死：
  `vip_leaseduration=5`、`vip_renewdeadline=3`、`vip_retryperiod=1`。

#### 2. 风险与故障机理
- 3 秒的 `renewdeadline` 在 Master 发生短暂 GC、etcd 选主、或滚动维护切换 VIP 时过于激进，极易触发 VIP 抢占震荡；ARP 切换空窗期内，依赖 `192.168.26.30:6443` 的 `cilium-operator` 会直接丢锁或报 `no route to host` 退出；
- 此外，首节点在 [configs/deploy.yaml](configs/deploy.yaml#L569-L648) 中**先于 `kubeadm init`** 就部署了挂载 `/etc/kubernetes/super-admin.conf` 的 `kube-vip.yaml`，而 `super-admin.conf` 由 `kubeadm init` 生成，初始化瞬间 `kube-vip` 会因挂载不到文件/连不上 6443 产生无谓重启。
- 主/从控制面两份 `kube-vip.yaml` 在 `deploy.yaml` 里原样复制粘贴了 140 行，维护极易漏改其中一份。

#### 3. `rtkk` 源码关联
- 首控制面内联定义：[configs/deploy.yaml](configs/deploy.yaml#L569-L638)（租约位于 L602-L607）
- 从控制面重复定义：[configs/deploy.yaml](configs/deploy.yaml#L737-L806)（租约位于 L770-L775）

#### 4. 修复方案
- **存量集群热修复**：在 `host-p31`、`host-p32`、`host-p33` 逐台修改 `/etc/kubernetes/manifests/kube-vip.yaml`（先改两个非 VIP 持有节点，最后改当前 VIP 持有节点 `host-p31`）：
  ```yaml
  - name: vip_leaseduration
    value: "15"
  - name: vip_renewdeadline
    value: "10"
  - name: vip_retryperiod
    value: "2"
  ```
- **`rtkk` 源码修复**：
  1. 抽取统一模板 `configs/templates/kube-vip.yaml.gtmpl`，删除 `deploy.yaml` 两处重复的 70 行内联 YAML；
  2. 在 `configs/inventory.yaml` / `inventory.yaml.full` 新增可配变量并设合理默认值：
     ```yaml
     kube_vip_lease_duration: "15"
     kube_vip_renew_deadline: "10"
     kube_vip_retry_period: "2"
     ```
  3. 同步更新 [test/configs_render_tests.rs](test/configs_render_tests.rs) 与 `src/daemon/routes/templates.rs`（若暴露模板预览）。

---

### BUG-04 [P1]：当前 `cilium-values.yaml.gtmpl` 在 L2 模式下丢失 `k8sClientRateLimit`（代码回归）

#### 1. 线上实测对比
- 线上部署时渲染出的 `/etc/kubernetes/addons/cilium-values.yaml` 包含：
  ```yaml
  l2announcements:
    enabled: true
  k8sClientRateLimit:
    qps: 20
    burst: 40
  ```
- 但当前仓库 [configs/templates/cilium-values.yaml.gtmpl](configs/templates/cilium-values.yaml.gtmpl#L39-L45) 中**已不存在 `k8sClientRateLimit`**：
  ```gotemplate
  {{- if $l2 }}
  l2announcements:
    enabled: true
    leaseDuration: '{{ default "15s" .cilium_l2_lease_duration }}'
    leaseRenewDeadline: '{{ default "5s" .cilium_l2_lease_renew_deadline }}'
    leaseRetryPeriod: '{{ default "2s" .cilium_l2_lease_retry_period }}'
  {{- end }}
  ```

#### 2. 风险与修复
- Cilium L2 Announcements 每个 LoadBalancer Service 都会在 `kube-system` 维护 Lease 对象，官方文档明确要求同步提高 `k8sClientRateLimit`（至少 `qps: 20, burst: 40`，大规模可 `50/100`），否则默认的 `5 QPS / 10 Burst` 会在节点/Service 增多时触发 client-side throttling 导致 L2 ARP VIP 丢租约。
- **源码修复**：在 `cilium-values.yaml.gtmpl` 的 `{{- if $l2 }}` 块内补回可参数化的 `k8sClientRateLimit`：
  ```gotemplate
  k8sClientRateLimit:
    qps: {{ int (default "20" .cilium_k8s_client_qps) }}
    burst: {{ int (default "40" .cilium_k8s_client_burst) }}
  ```

---

### BUG-05 [P2]：多处 `kubectl` 未显式指定 `--kubeconfig`，`become` 提权场景存在脆弱性

#### 1. `rtkk` 源码位置
- [configs/roles/addon-nodelocaldns/tasks/main.yaml](configs/roles/addon-nodelocaldns/tasks/main.yaml#L9)：`shell: "kubectl apply -f /etc/kubernetes/addons/nodelocaldns.yaml"`
- [configs/roles/addon-openebs/tasks/main.yaml](configs/roles/addon-openebs/tasks/main.yaml#L9)：`shell: "kubectl apply -f /etc/kubernetes/addons/local-volume.yaml"`
- [configs/deploy.yaml](configs/deploy.yaml#L846)：`shell: "kubectl taint nodes --all node-role.kubernetes.io/control-plane- || true"`

#### 2. 风险与修复
- 对比 [configs/roles/cni-cilium/tasks/main.yaml](configs/roles/cni-cilium/tasks/main.yaml#L50) 与 [configs/deploy.yaml](configs/deploy.yaml#L653) 均显式写了 `--kubeconfig=/etc/kubernetes/admin.conf`。
- 当用户以普通账号（如 `jwczjzl`）配合 `ansible_become: true`（`sudo` 默认可能保留原 `$HOME` 或不加载 `/root/.kube/config`）部署时，这 3 处裸 `kubectl` 会回退连接 `localhost:8080` 导致部署中途失败。
- **源码修复**：上述 3 处统一改为 `kubectl --kubeconfig=/etc/kubernetes/admin.conf ...`。

---

## 四、模板架构缺失与线上性能/可靠性隐患深度剖析

### GAP-01 [P0]：全集群 NTP 时间同步失效，Preflight 完全漏检

#### 1. 线上实测现象
```text
Time zone: Asia/Shanghai (CST, +0800)
System clock synchronized: no
NTP service: active
Server: 106.55.184.199 (ntp.tencent.com)
Poll interval: 34min 8s
Packet count: 0
```
- 机房内网屏蔽了公网 UDP 123，导致 `systemd-timesyncd` 0 收包，13 台 K8s 节点时钟处于**完全失同步状态**。

#### 2. `rtkk` 源码关联
- [configs/roles/debian13-preflight/tasks/main.yaml](configs/roles/debian13-preflight/tasks/main.yaml#L1-L126)：仅检查 Debian 13、CPU 架构、cgroup v2、VIP 网卡、基础 apt 包与 `iptables-nft`，**对时钟同步（NTP/chrony）零配置、零检查**。

#### 3. 修复方案
- **存量集群修复**：
  1. 先确定机房内网可达的 NTP 源（如现网 NTP 服务器，或让 `dns-p02` `192.168.26.2` / PVE 宿主机起 `chrony` `local stratum 8` + `allow 192.168.26.0/24` 作为内网统一授时源）；
  2. 13 台 K8s 节点统一配置 `/etc/systemd/timesyncd.conf`（最轻量，不需额外装包）或安装 `chrony` 指向该内网 IP，验证 `timedatectl status` 输出 `System clock synchronized: yes`。
- **`rtkk` 源码增强**：
  1. `configs/inventory.yaml` 新增 `ntp_servers: []`（及 `timezone: "Asia/Shanghai"`、`require_time_sync: false/true`）；
  2. 在 `debian13-preflight` 或 Play 1 增加任务：当配置了 `ntp_servers` 时自动写入 `/etc/systemd/timesyncd.conf.d/99-rtkk-ntp.conf` 并重启 `systemd-timesyncd`；并在 preflight 检测 3 台 etcd 节点间时钟偏差（建议 `< 500ms` 才放行）。

---

### GAP-02 [P0]：CoreDNS 双副本挤在单节点 `host-p46`，存在全集群 DNS 单点故障

#### 1. 线上实测现象
```text
kube-system  coredns-66fff7c445-fd9fx  host-p46  Running  2
kube-system  coredns-66fff7c445-qqcf8  host-p46  Running  2
```
- CoreDNS Deployment 仅有 `preferredDuringSchedulingIgnoredDuringExecution`（软反亲和），且无 `PodDisruptionBudget`。
- 节点滚动维护期间，两个副本先后被调度到了同一台 `host-p46`（`host17`），后续只要重启 `host17` 或 `host-p46`，集群 DNS 立刻完全中断。

#### 2. `rtkk` 源码关联
- [configs/deploy.yaml](configs/deploy.yaml#L645-L656) 直接使用 `kubeadm init` 默认生成的 2 副本 CoreDNS，未在 Play 6 对其做高可用加固。

#### 3. 修复方案
- **存量集群热修复**（零中断）：
  ```bash
  # 1. 扩容至 3 副本并加上 topologySpreadConstraints 强制跨节点打散
  kubectl -n kube-system patch deploy coredns --type='strategic' -p '{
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

  # 2. 创建 PodDisruptionBudget 防止维护 drain 同时驱逐全部副本
  kubectl apply -f - <<'EOF'
  apiVersion: policy/v1
  kind: PodDisruptionBudget
  metadata:
    name: coredns
    namespace: kube-system
  spec:
    minAvailable: 1
    selector:
      matchLabels:
        k8s-app: kube-dns
  EOF
  ```
- **`rtkk` 源码增强**：在 Play 6（或独立 role）当 `len(groups.kube_node) >= 2` 时自动为 `coredns` 与 `cilium-operator` 打上 `topologySpreadConstraints (DoNotSchedule)` + `PodDisruptionBudget`。

---

### GAP-03 [P0]：Kubelet 无资源预留且 `evictionHard.memory.available=100Mi` 过低

#### 1. 线上实测现象
- 13 台节点 `kubelet configz` 全部缺失 `systemReserved` / `kubeReserved`：
  - `host-p40`（64G Worker）：`capacity.memory=65780292Ki`，`allocatable.memory=65677892Ki`（仅扣了 `100Mi`）；
  - `host-p48`（48G Worker）：`capacity.memory=49265228Ki`，`allocatable.memory=49162828Ki`；
  - `evictionHard` 仅默认 `memory.available: 100Mi`。
- 48G/64G 节点上剩 100Mi 时 Linux 早已进入剧烈 page reclaim / OOM Killer 阶段，kubelet 根本来不及按 QoS 驱逐 BestEffort/Burstable Pod，内核直接强杀 `containerd`、`cilium-agent`、`kubelet` 或 `etcd`。

#### 2. `rtkk` 源码关联
- [configs/templates/kubeadm-config.yaml.gtmpl](configs/templates/kubeadm-config.yaml.gtmpl#L42-L48) 仅渲染了 4 个字段：
  ```yaml
  apiVersion: kubelet.config.k8s.io/v1beta1
  kind: KubeletConfiguration
  cgroupDriver: systemd
  clusterDNS:
    - {{ .cluster_dns_ip }}
  clusterDomain: {{ .cluster_domain }}
  resolvConf: "..."
  ```

#### 3. 修复方案
- **存量集群修复**：逐台在 `/var/lib/kubelet/config.yaml` 补齐配置（同步更新 `kube-system/kubelet-config` ConfigMap 供新加节点继承），然后逐台 `systemctl restart kubelet`：
  ```yaml
  # Worker (48G / 64G) 推荐值（Master 16G 可将 evictionHard.memory.available 设为 500Mi）
  systemReserved:
    cpu: "500m"
    memory: "1Gi"
    ephemeral-storage: "2Gi"
  kubeReserved:
    cpu: "500m"
    memory: "1Gi"
    ephemeral-storage: "2Gi"
  evictionHard:
    memory.available: "1Gi"
    nodefs.available: "10%"
    nodefs.inodesFree: "5%"
    imagefs.available: "15%"
  evictionSoft:
    memory.available: "2Gi"
  evictionSoftGracePeriod:
    memory.available: "1m30s"
  serializeImagePulls: false
  maxParallelImagePulls: 3
  containerLogMaxSize: "50Mi"
  containerLogMaxFiles: 5
  ```
- **`rtkk` 源码增强**：在 [configs/templates/kubeadm-config.yaml.gtmpl](configs/templates/kubeadm-config.yaml.gtmpl#L42-L48) 中将上述参数默认纳入，并开放 inventory 变量覆盖。

---

### GAP-04 [P1]：Cilium 硬编码 `tunnel/vxlan`，同二层 1GbE 环境下白白损耗带宽与 MTU

#### 1. 线上实测现象
- `cm/cilium-config` 实测：`routing-mode: tunnel`、`tunnel-protocol: vxlan`、`auto-direct-node-routes: false`、`bpf-lb-sock: false`。
- 实际情况：13 台 K8s VM 全在同一个 PVE 二层网段 `192.168.26.0/24`，物理网口是 1GbE（最大瓶颈），走 VXLAN 每包多 50B 头部（MTU 缩至 1450）、增加宿主机/VM 封包解包 CPU 且影响 TSO/GRO 效率。

#### 2. `rtkk` 源码关联
- [configs/templates/cilium-values.yaml.gtmpl](configs/templates/cilium-values.yaml.gtmpl#L27-L28)：
  ```yaml
  routingMode: "tunnel"
  tunnelProtocol: "vxlan"
  ```
  完全写死，未参数化；也未暴露 `autoDirectNodeRoutes`、`ipv4NativeRoutingCIDR`、`bpf.masquerade`、`socketLB.enabled`。

#### 3. 修复方案
- **存量集群热切换**（趁当前零业务，预计中断 Pod 东西向网络 30~60 秒）：
  在 `/etc/kubernetes/addons/cilium-values.yaml` 将隧道段替换为：
  ```yaml
  routingMode: "native"
  autoDirectNodeRoutes: true
  ipv4NativeRoutingCIDR: "10.233.0.0/18"
  bpf:
    masquerade: true
  socketLB:
    enabled: true
  ```
  用离线 chart 重新 `helm template` 并 `kubectl apply -f /etc/kubernetes/addons/cilium.yaml`，随后 `kubectl -n kube-system rollout restart ds/cilium` 并清理旧 `cilium_vxlan` 接口。
- **`rtkk` 源码增强**：在 `inventory.yaml` 增加：
  ```yaml
  cilium_routing_mode: "tunnel"          # "tunnel" | "native"
  cilium_tunnel_protocol: "vxlan"        # routing_mode == "tunnel" 时生效
  cilium_auto_direct_node_routes: false  # routing_mode == "native" 时推荐 true
  cilium_bpf_masquerade: false           # KPR + native 下推荐 true
  cilium_socket_lb: false                # KPR 下推荐 true（与 BUG-02 NodeLocalDNS 方案协同）
  ```

---

### GAP-05 [P1]：外部 `etcd 3.7.4` 缺配额、自动压缩与定时快照备份

#### 1. 线上实测现象
- `etcdctl endpoint status -w table` 实测：
  - `QUOTA = 2.1 GB`（默认值，未设置 `--quota-backend-bytes`）
  - `DB SIZE = 17 MB`、`IN USE = 4.3~4.4 MB`、`PERCENTAGE NOT IN USE = 74%`（未开启自动压缩，虽当前绝对体积小，上业务后碎片和历史版本会持续膨胀直至触发 `NOSPACE` 全集群只读）
  - 未配置任何定时 `etcdctl snapshot save`。

#### 2. `rtkk` 源码关联
- [configs/templates/etcd.service.gtmpl](configs/templates/etcd.service.gtmpl#L8-L28)：
  仅含集群地址与 TLS 参数，缺失 `--quota-backend-bytes`、`--auto-compaction-mode`、`--auto-compaction-retention`，且 `LimitNOFILE=65536` 偏低（建议 `1048576`）。

#### 3. 修复方案
- **`etcd.service`（3 台 Master 逐台滚动修改、确认健康后再动下一台）**：
  ```ini
    --quota-backend-bytes=4294967296 \
    --auto-compaction-mode=periodic \
    --auto-compaction-retention=1 \
    --snapshot-count=10000
  ```
  并将 `LimitNOFILE=1048576`。
- **补齐定时快照备份**（配合 PVE 侧删除 `[clean]` 快照后的灾备闭环）：在 `host-p31` 加 `systemd timer` 每 6 小时执行：
  ```bash
  etcdctl --endpoints=https://127.0.0.1:2379 \
    --cacert=/etc/ssl/etcd/ssl/ca.pem \
    --cert=/etc/ssl/etcd/ssl/apiserver-etcd-client.pem \
    --key=/etc/ssl/etcd/ssl/apiserver-etcd-client-key.pem \
    snapshot save /var/backups/etcd/etcd-$(date +%Y%m%d-%H%M).db
  ```
  保留最近 7 天并定期同步到异机（如宿主机 `5.5T /dev/sdb`）。
- **`rtkk` 源码增强**：在 [configs/templates/etcd.service.gtmpl](configs/templates/etcd.service.gtmpl#L8-L28) 参数化 `etcd_quota_backend_bytes`（默认 `4294967296`）与 `etcd_auto_compaction_retention`（默认 `1`）。

---

### GAP-06 [P1]：Kubelet 串行拉镜像 & 节点 VM 脏页与 Swap 参数未收敛

#### 1. 线上实测现象
- 13 台节点 Kubelet `serializeImagePulls: true`（单节点同时启动多个 Pod 时排队拉取内网 Harbor `192.168.26.3`）。
- VM 内核 `/etc/sysctl.d/99-kubernetes.conf` 只有 5 行，`vm.dirty_ratio = 10`（`vm.dirty_bytes = 0`）、`vm.swappiness = 10`；在 64G Worker VM 上意味着可积压 **6.4 GiB 脏页**才强制回写，在宿主机 `cache=none` 下会造成明显 IO 尖刺。

#### 2. `rtkk` 源码关联
- [configs/deploy.yaml](configs/deploy.yaml#L103-L132)：Play 1 仅写了 5 个 `sysctl` 项（`ip_forward`、`bridge-nf-call-ip(6)tables`、`inotify` 两项）。
- [configs/templates/kubeadm-config.yaml.gtmpl](configs/templates/kubeadm-config.yaml.gtmpl#L42-L48)：未设 `serializeImagePulls: false` / `maxParallelImagePulls: 3`。

#### 3. 修复方案
- 在 13 台 K8s VM 与 `rtkk` Play 1 统一追加 `/etc/sysctl.d/99-kubernetes.conf`：
  ```ini
  vm.swappiness = 1
  vm.dirty_ratio = 0
  vm.dirty_background_ratio = 0
  vm.dirty_background_bytes = 67108864
  vm.dirty_bytes = 268435456
  net.core.somaxconn = 32768
  net.netfilter.nf_conntrack_max = 262144
  ```
- Kubelet 开启并行拉镜像：`serializeImagePulls: false` + `maxParallelImagePulls: 3`（契合 1GbE 内网 Harbor 带宽，避免无限制并发打满千兆口）。

---

### GAP-07 [P2]：OpenEBS 权限/回收策略缺口与可观测性/入口组件缺失

#### 1. 线上实测现象与源码关联
- [configs/templates/local-volume.yaml.gtmpl](configs/templates/local-volume.yaml.gtmpl#L16-L18)：默认 StorageClass `local` 写死 `reclaimPolicy: Delete`、`allowVolumeExpansion` 未开启（hostPath 本身不支持在线扩容）；
- [configs/templates/local-volume.yaml.gtmpl](configs/templates/local-volume.yaml.gtmpl#L36-L53)：`openebs-maya-operator` 的 ClusterRole 对 `secrets`、`pods/exec`、`deployments`、`configmaps` 等授予了全量 `*` 权限，远超 hostpath provisioner 实际所需（仅需 `nodes`、`pods`、`pv`/`pvc`/`sc`、`events`、`leases` 及辅助 Job Pod）；
- 集群未部署 `metrics-server`（`kubectl top nodes` 报 `Metrics API not available`，HPA 不可用）；
- 集群已跑 `Cilium v1.20.5 + cilium-envoy`（`enable-l7-proxy: true` + `l2announcements: true`），后续入口直接配 `CiliumLoadBalancerIPPool` + `CiliumL2AnnouncementPolicy` + Gateway API/Ingress 即可，**不要再叠装 MetalLB + Nginx Ingress**。

#### 2. 修复建议
- 为重要有状态组件额外建一个 `local-retain` StorageClass（`reclaimPolicy: Retain`）防止误删 PVC 丢数据；
- `rtkk` 侧收紧 `local-volume.yaml.gtmpl` 的 RBAC 至最小权限，并把 `openebs_reclaim_policy`（默认 `Delete` 或 `Retain`）参数化；
- 在 `rtkk` 的 `custom_manifests` 或可选 addon 中补充 `metrics-server`（内网自签证书场景需带 `--kubelet-insecure-tls`）。

---

### GAP-08 [P2]：非 `root` 登录用户未初始化 kubeconfig

- **源码位置**：[configs/deploy.yaml](configs/deploy.yaml#L649-L651) 与 [configs/deploy.yaml](configs/deploy.yaml#L734-L736) 仅执行 `cp -f /etc/kubernetes/admin.conf $HOME/.kube/config`（提权执行时 `$HOME` 为 `/root`）。
- **建议**：在 `inventory.yaml` 允许可选配置 `kubeconfig_extra_users: []`（或当 `ansible_user != "root"` 且 `ansible_become == true` 时自动为 `ansible_user` 同步 `~/.kube/config` 并设 `600` 权限）。

---

## 五、`rtkk` 源码改造落盘文件清单

经排查，`rtkk` 的 Rust 核心代码 `src/` 保持了良好的数据驱动设计，**不硬编码上述部署参数**；全部修复集中在配置模板、Playbook、渲染单测及可选 WebUI 字段：

| 文件 | 改动摘要 |
| :--- | :--- |
| [configs/deploy.yaml](configs/deploy.yaml) | ① `kubeadm init` 条件追加 `--skip-phases=addon/kube-proxy`（BUG-01）；② 抽取并引用 `templates/kube-vip.yaml.gtmpl`（BUG-03）；③ 补齐 `kubectl --kubeconfig`（BUG-05）；④ Play 1 补充 `sysctl` 脏页/swap 与可选 NTP 配置（GAP-01/06）；⑤ Play 6 补 CoreDNS 硬反亲和 + PDB（GAP-02）；⑥ 可选给普通登录用户初始化 `~/.kube/config`（GAP-08） |
| [configs/templates/cilium-values.yaml.gtmpl](configs/templates/cilium-values.yaml.gtmpl) | ① `$l2` 块补回 `k8sClientRateLimit`（BUG-04）；② 参数化 `routingMode` / `tunnelProtocol` / `autoDirectNodeRoutes` / `ipv4NativeRoutingCIDR` / `bpf.masquerade` / `socketLB` / `localRedirectPolicy`（GAP-04 / BUG-02） |
| [configs/roles/cni-cilium/tasks/main.yaml](configs/roles/cni-cilium/tasks/main.yaml) | KPR/L2 开启时幂等清理残留 `ds/kube-proxy` 与 `cm/kube-proxy`（BUG-01） |
| [configs/templates/nodelocaldns.yaml.gtmpl](configs/templates/nodelocaldns.yaml.gtmpl) | KPR 模式下关闭 iptables 操作（`-setupiptables=false -skipteardown=true`）并配套 `CiliumLocalRedirectPolicy` 或仅监听 `nodelocaldns_ip`（BUG-02） |
| [configs/roles/addon-nodelocaldns/tasks/main.yaml](configs/roles/addon-nodelocaldns/tasks/main.yaml) & [configs/roles/addon-openebs/tasks/main.yaml](configs/roles/addon-openebs/tasks/main.yaml) | 统一显式传 `--kubeconfig=/etc/kubernetes/admin.conf`（BUG-05） |
| `configs/templates/kube-vip.yaml.gtmpl` *(新增)* | 替代 `deploy.yaml` 两份重复内联 YAML，租约默认 `15/10/2` 且可配（BUG-03） |
| [configs/templates/kubeadm-config.yaml.gtmpl](configs/templates/kubeadm-config.yaml.gtmpl) | `KubeletConfiguration` 补齐 `systemReserved`、`kubeReserved`、`evictionHard/Soft`、`serializeImagePulls: false`、`maxParallelImagePulls: 3`、`containerLogMaxSize/Files`（GAP-03/06） |
| [configs/templates/etcd.service.gtmpl](configs/templates/etcd.service.gtmpl) | 补齐 `--quota-backend-bytes`、`--auto-compaction-mode/retention`、`LimitNOFILE=1048576`（GAP-05） |
| [configs/roles/debian13-preflight/tasks/main.yaml](configs/roles/debian13-preflight/tasks/main.yaml) | 增加时钟同步检查与可选内网 NTP 配置（GAP-01） |
| [configs/templates/local-volume.yaml.gtmpl](configs/templates/local-volume.yaml.gtmpl) | 收紧 ClusterRole 最小权限、参数化 `reclaimPolicy`（GAP-07） |
| [configs/inventory.yaml](configs/inventory.yaml) & [configs/inventory.yaml.full](configs/inventory.yaml.full) | 声明所有新增变量及安全默认值（注意不留任何真实内网 IP/口令以通过 `configs-guard.py`） |
| [test/configs_render_tests.rs](test/configs_render_tests.rs) & [web/src/pages/InventoryPage.tsx](web/src/pages/InventoryPage.tsx) | 补充渲染回归单测；按需在 WebUI 暴露新参数 |

### 源码修改后必跑验证
```bash
python3 scripts/configs-guard.py
cargo test --test configs_render_tests
./scripts/gate/all.sh
```

---

## 六、线上存量集群分阶段修复执行顺序（趁零业务窗口）

1. **阶段 1（无中断止血）**：
   - 修复 13 台节点内网 NTP 同步（验证全部 `System clock synchronized: yes`）→ **GAP-01**
   - 补齐 13 台节点 `sysctl`（`vm.swappiness=1` + `dirty_bytes`）→ **GAP-06**
   - CoreDNS 扩 3 副本 + 硬反亲和 `topologySpreadConstraints` + `PDB`（立刻打散离开单节点 `host-p46`）→ **GAP-02**
2. **阶段 2（控制面稳定性加固，逐台滚动）**：
   - 3 台 Master 逐台更新 `kube-vip` 租约至 `15/10/2`（先 `.32/.33` 后 `.31`）→ **BUG-03**
   - 3 台 Master 逐台更新 `etcd.service`（4G quota + 1h auto-compaction），做一次 `etcdctl defrag`，并部署每 6 小时定时快照 → **GAP-05**
3. **阶段 3（数据面彻底理顺，趁零业务一次性切换）**：
   - 删除冗余 `ds/kube-proxy` 与 `cm/kube-proxy` → **BUG-01**
   - Cilium 切为 `native` 直连路由 + `autoDirectNodeRoutes: true` + `bpf.masquerade: true` + `socketLB: true` + `localRedirectPolicy: true` → **GAP-04**
   - `nodelocaldns` 切为 `-setupiptables=false -skipteardown=true` 并下发 `CiliumLocalRedirectPolicy` 接管 `kube-dns` → **BUG-02**
4. **阶段 4（节点 Kubelet 与底座补齐）**：
   - 13 台节点逐台更新 `/var/lib/kubelet/config.yaml`（资源预留 + `evictionHard 1Gi` + 并行拉镜像）并重启 `kubelet` → **GAP-03/06**
   - 部署 `metrics-server`、补充 `local-retain` StorageClass、按需启用 Cilium LB IPAM + L2 Policy → **GAP-07**
