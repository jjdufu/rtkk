# 02 · Phase 2 · Step 02：Cilium KPR/LRP eBPF 数据面收敛、直连路由参数化与集群 DNS 高可用

本步骤消除集群网络与 DNS 数据面的双重冲突与单点隐患（覆盖 **BUG-01、BUG-02、BUG-04、GAP-02、GAP-04**，对应能力 `C32`），实现 Cilium KPR/L2 开启时 `kube-proxy` 彻底退场、`nodelocaldns` 基于 `CiliumLocalRedirectPolicy`（LRP）零 iptables 命中本地缓存、同二层 `native` 直连路由可配，以及 CoreDNS 跨节点硬反亲和与 `PodDisruptionBudget` 保护。

---

## 1. 文件变更清单（`squad-ops-qa` 独占作用域）

| 动作 | 文件路径 | 变更内容说明 |
| :---: | :--- | :--- |
| 修改 | [configs/inventory.yaml](../../../configs/inventory.yaml) | 新增 Cilium `routing_mode`、`auto_direct_node_routes`、`ipv4_native_routing_cidr`、`bpf_masquerade`、`socket_lb`、`k8s_client_qps`/`burst`、`local_redirect_policy` 与 `coredns_replicas` 参数 |
| 修改 | [configs/deploy.yaml](../../../configs/deploy.yaml) | Play 4 `kubeadm init` 在 Cilium KPR/L2 开启时追加 `--skip-phases=addon/kube-proxy`；Play 6 收敛 CoreDNS 副本数、跨节点 `topologySpreadConstraints` 与 PDB；新增 Play 6b（`hosts: k8s_cluster`）在全量节点幂等清理残留 `kube-proxy` 规则与 `nodelocaldns` dummy 虚拟网卡 |
| 修改 | [configs/templates/cilium-values.yaml.gtmpl](../../../configs/templates/cilium-values.yaml.gtmpl) | 参数化 `routingMode` / `tunnelProtocol` / `autoDirectNodeRoutes` / `ipv4NativeRoutingCIDR` / `bpf.masquerade` / `k8sClientRateLimit` / `localRedirectPolicies` / `socketLB` |
| 修改 | [configs/roles/cni-cilium/tasks/main.yaml](../../../configs/roles/cni-cilium/tasks/main.yaml) | KPR/L2 开启时幂等删除 `ds/kube-proxy` 与 `cm/kube-proxy`；LRP 开启时等待 `crd/ciliumlocalredirectpolicies.cilium.io` `Established` |
| 修改 | [configs/templates/nodelocaldns.yaml.gtmpl](../../../configs/templates/nodelocaldns.yaml.gtmpl) | 按 `$lrp` 双模分支：KPR 模式下渲染非特权 Pod 网络 + `dnsPolicy: Default` + `bind 0.0.0.0` + `CiliumLocalRedirectPolicy`；传统模式保持兼容 |

---

## 2. 新增 `inventory.yaml` 网络与 DNS 变量契约

```yaml
  # Cilium routing, eBPF masquerade, socketLB, LRP, and API client rate limit (BUG-02 / BUG-04 / GAP-04)
  cilium_routing_mode: "tunnel"          # "tunnel" | "native"
  cilium_tunnel_protocol: "vxlan"        # active when cilium_routing_mode == "tunnel"
  cilium_auto_direct_node_routes: false  # set true for same-L2 native routing
  cilium_ipv4_native_routing_cidr: ""    # defaults to pod_subnet when routing_mode == "native"
  cilium_bpf_masquerade: false           # recommended true under KPR + native
  cilium_socket_lb: false                # automatically enabled with hostNamespaceOnly under LRP
  cilium_local_redirect_policy: "auto"   # "auto" (true when Cilium KPR + nodelocaldns) | true | false
  cilium_k8s_client_qps: 20
  cilium_k8s_client_burst: 40

  # CoreDNS high availability (GAP-02; 0 or empty auto-derives min(3, len(k8s_cluster)))
  coredns_replicas: 0
```

---

## 3. 关键模块详细技术规格

### 3.1 Cilium KPR / L2 与 `kube-proxy` 互斥收敛（BUG-01）

统一判定表达式 `$cilium_kpr`：
```gotemplate
and (eq (default "cilium" .cni_plugin) "cilium") (or (ne (printf "%v" (default false .cilium_kube_proxy_replacement)) "false") (ne (printf "%v" (default false .cilium_l2_announcements)) "false"))
```

1. **新集群初始化跳过安装**（[configs/deploy.yaml](../../../configs/deploy.yaml) Play 4）：
   - `kubeadm init --config /etc/kubernetes/kubeadm-config.yaml --upload-certs` 在 `$cilium_kpr` 为真时自动追加 `--skip-phases=addon/kube-proxy`，从源头避免 `kube-proxy` DaemonSet 与 `KUBE-*` iptables 链产生。
2. **存量集群重跑幂等清理**：
   - 控制面对象下线（[configs/roles/cni-cilium/tasks/main.yaml](../../../configs/roles/cni-cilium/tasks/main.yaml)）：在 `Apply Cilium manifest` 并确认 `cilium-operator` 就绪后，当 `$cilium_kpr` 为真时执行：
     `kubectl --kubeconfig=/etc/kubernetes/admin.conf -n kube-system delete ds/kube-proxy cm/kube-proxy --ignore-not-found=true`
   - 全节点宿主机数据面清扫（[configs/deploy.yaml](../../../configs/deploy.yaml) Play 6b，`hosts: k8s_cluster`，`tags: ["cni", "addons"]`）：由于 Play 6 各 Role 仅在 `first_control_plane` 单机执行，新增 `Play 6b` 遍历全集群所有控制面与工作节点：
     - 当 `$cilium_kpr` 为真且节点存在残留 `iptables -t nat -S KUBE-SERVICES` 规则时，使用本机已缓存的 `{{ .registry.url }}/kube-proxy:{{ .kube_version }}` 容器（或传入 `--hosts-dir=/etc/containerd/certs.d` 拉取）执行一次 `kube-proxy --cleanup`，彻底摘除与 Cilium eBPF 冲突的 `KUBE-*` 链；
     - 当 `$cilium_lrp` 为真时，幂等执行 `ip link delete nodelocaldns 2>/dev/null || true` 清理各宿主机残留 dummy 虚拟网卡。
3. **离线镜像列表保留 `kube-proxy`**：[configs/images.yaml](../../../configs/images.yaml) 保留 `kube-proxy` 条目，兼顾 `kubeadm` 预检镜像清单与存量节点离线执行 `kube-proxy --cleanup`。

### 3.2 `cilium-values.yaml.gtmpl` 路由、限流与 LRP/SocketLB 规格（BUG-02 / BUG-04 / GAP-04）

严格采用 `gtmpl 0.7` 单次 `:=` 绑定与空映射安全的 `index` 取值（不依赖 `=` 重新赋值或非短路 `and` 嵌套字段访问）：

```gotemplate
{{- $kpr := or (ne (printf "%v" (default false .cilium_kube_proxy_replacement)) "false") (ne (printf "%v" (default false .cilium_l2_announcements)) "false") }}
{{- $l2 := ne (printf "%v" (default false .cilium_l2_announcements)) "false" }}
{{- $ndns := ne (printf "%v" (default true (index . "addons" "nodelocaldns"))) "false" }}
{{- $lrpCfg := printf "%v" (default "auto" .cilium_local_redirect_policy) }}
{{- $lrp := or (eq $lrpCfg "true") (and (eq $lrpCfg "auto") $kpr $ndns) }}
{{- $mode := default "tunnel" .cilium_routing_mode }}
routingMode: "{{ $mode }}"
{{- if eq $mode "native" }}
ipv4NativeRoutingCIDR: "{{ if .cilium_ipv4_native_routing_cidr }}{{ .cilium_ipv4_native_routing_cidr }}{{ else }}{{ .pod_subnet }}{{ end }}"
autoDirectNodeRoutes: {{ ne (printf "%v" (default false .cilium_auto_direct_node_routes)) "false" }}
{{- else }}
tunnelProtocol: "{{ default "vxlan" .cilium_tunnel_protocol }}"
{{- end }}
{{- if ne (printf "%v" (default false .cilium_bpf_masquerade)) "false" }}
bpf:
  masquerade: true
{{- end }}
{{- if $lrp }}
localRedirectPolicies:
  enabled: true
socketLB:
  enabled: true
  hostNamespaceOnly: true
{{- else if and $kpr (ne (printf "%v" (default false .cilium_socket_lb)) "false") }}
socketLB:
  enabled: true
{{- end }}
{{- if or $l2 .cilium_k8s_client_qps .cilium_k8s_client_burst }}
k8sClientRateLimit:
  qps: {{ int (default "20" .cilium_k8s_client_qps) }}
  burst: {{ int (default "40" .cilium_k8s_client_burst) }}
{{- end }}
```

同步在 [configs/roles/cni-cilium/tasks/main.yaml](../../../configs/roles/cni-cilium/tasks/main.yaml) 的 `Wait for Cilium CRDs to become established` 任务中：当 `$lrp` 为真时追加等待 `crd/ciliumlocalredirectpolicies.cilium.io`，保证后续 `addon-nodelocaldns` 下发 `CiliumLocalRedirectPolicy` 时零竞态失败。

### 3.3 `nodelocaldns.yaml.gtmpl` 双模渲染与防环路规格（BUG-02）

在 [configs/templates/nodelocaldns.yaml.gtmpl](../../../configs/templates/nodelocaldns.yaml.gtmpl) 顶部计算与 Cilium 同源的 `$lrp` 布尔量：

| 配置项 | Cilium KPR + LRP 模式（`$lrp == true`） | 传统 `kube-proxy` 模式（`$lrp == false`） |
| :--- | :--- | :--- |
| `hostNetwork` | **省略（`false`，接入 Cilium CNI 纳管为 `CiliumEndpoint`）** | `true` |
| `dnsPolicy` | **`Default`（强制继承节点 `resolv.conf`，严禁 `ClusterFirst`）** | `Default` |
| `securityContext` | 非特权（移除 `privileged: true` 与 `xtables-lock` hostPath） | `privileged: true` + `xtables-lock` |
| Corefile `bind` & `health` | `bind 0.0.0.0`、`health :9254` | `bind __PILLAR__LOCAL__DNS__`、`health {{ .nodelocaldns_ip }}:9254` |
| `node-cache` 启动参数 | `-localip {{ .nodelocaldns_ip }} -conf /etc/Corefile -upstreamsvc kube-dns-upstream -skipteardown=true -setupinterface=false -setupiptables=false -metrics-listen-address 0.0.0.0:9353` | `-localip {{ .nodelocaldns_ip }},{{ .cluster_dns_ip }} -conf /etc/Corefile -upstreamsvc kube-dns-upstream -metrics-listen-address 127.0.0.1:9353` |
| 存活/就绪探针 | `httpGet: { path: /health, port: 9254, scheme: HTTP }`（无 `host` 字段） | `httpGet: { host: "{{ .nodelocaldns_ip }}", path: /health, port: 9254 }` |
| `terminationGracePeriodSeconds` | `10` | `0` |
| 附加 CRD 文档 | 渲染 `cilium.io/v2` `CiliumLocalRedirectPolicy`（拦截 `kube-system/kube-dns` 透明转发至本机 `k8s-app: nodelocaldns` 的 `53/UDP` `dns` 与 `53/TCP` `dns-tcp`） | 不渲染 Cilium CRD |

### 3.4 CoreDNS 跨节点拓扑打散与 PDB 加固（GAP-02）

在 [configs/deploy.yaml](../../../configs/deploy.yaml) Play 6 `tasks`（在同 Play 全部 `roles` 执行完毕、所有集群节点已加入且 CNI 就绪后）于 `first_control_plane` 执行（`tags: ["cni", "addons", "coredns"]`）：
1. **自适应副本数**：若显式设置 `coredns_replicas > 0` 则取该值；否则 `1` 节点取 `1`、`2` 节点取 `2`、`>= 3` 节点取 `3`。
2. **单节点收敛分支**（当 `eq (len .groups.k8s_cluster) 1` 时）：
   - 将 `kubeadm` 默认创建的 2 副本收敛至目标副本数（默认 `1`），清空 `topologySpreadConstraints: null` 并执行 `kubectl --kubeconfig=/etc/kubernetes/admin.conf -n kube-system delete pdb/coredns --ignore-not-found=true`，避免单节点多余副本或阻塞维护。
3. **多节点硬拓扑打散与中断预算保护**（当 `gt (len .groups.k8s_cluster) 1` 时）：
   - 通过 `kubectl --kubeconfig=/etc/kubernetes/admin.conf -n kube-system patch deployment coredns --type=strategic -p ...` 幂等合并 `topologySpreadConstraints`（`maxSkew: 1`、`topologyKey: kubernetes.io/hostname`、`whenUnsatisfiable: DoNotSchedule`、`labelSelector.matchLabels.k8s-app: kube-dns`）与目标 `replicas`；
   - 渲染并 `kubectl --kubeconfig=/etc/kubernetes/admin.conf apply -f /etc/kubernetes/addons/coredns-pdb.yaml`（`policy/v1` `PodDisruptionBudget`，`maxUnavailable: 1`）。

---

## 4. 对抗审查要点（Verifier & RedTeam Checklist）

1. **防 DNS 递归死循环**：单测显式解析 LRP 模式下渲染出的 `nodelocaldns` DaemonSet YAML，断言 `spec.template.spec.hostNetwork` 不为 `true` 且 `spec.template.spec.dnsPolicy == "Default"`，同时上游转发指向独立 `kube-dns-upstream` Service。
2. **非 Cilium 模式零污染**：当 `cni_plugin: "custom"` 或 `cilium_kube_proxy_replacement: false` 且 `cilium_l2_announcements: false` 时，断言 `nodelocaldns.yaml` 不包含 `CiliumLocalRedirectPolicy` 且 `kubeadm init` 不携带 `--skip-phases=addon/kube-proxy`。
3. **单节点集群调度安全**：当 `len(.groups.k8s_cluster) == 1` 时，断言 CoreDNS 保持单副本且不下发多副本 `DoNotSchedule` 约束或阻塞 drain 的 PDB。
