# 04 · Phase 2 · Step 04：Rust 内嵌工作区、Daemon 模板预览、Park UI 配置台与 `step08` 三级门禁

本步骤完成 `configs/` 改造向 Rust 单二进制内嵌资产、Daemon HTTP 模板预览接口、内嵌 Park UI 前端工作台及 `G1 / G2 / G3` 自动化门禁的全栈闭环对齐。

---

## 1. 跨分队职责与文件变更矩阵

严格遵循 [MULTI_AGENT_TEAM_WORKFLOW.md](../../docs/MULTI_AGENT_TEAM_WORKFLOW.md) 独占写入白名单拆分：

| 负责角色 | 动作 | 文件路径 | 变更内容说明 |
| :--- | :---: | :--- | :--- |
| `orchestrator` | 修改 | [docs/standards/A7-REQUIREMENTS-TRACEABILITY.md](../../docs/standards/A7-REQUIREMENTS-TRACEABILITY.md) | 新增 Phase 2 能力条目 `C30` ～ `C33` 并绑定 `step08` 门禁断言 |
| `orchestrator` | 修改 | [docs/QUALITY_GATES_AND_VERIFICATION.md](../../docs/QUALITY_GATES_AND_VERIFICATION.md) | 更新模板预览计数说明（8 个 `.gtmpl` + `images.yaml`）并登记 `step08.sh` |
| `orchestrator` | 修改 | [scripts/gate/all.sh](../../scripts/gate/all.sh) | 将默认 `ACTIVE_GATES` 扩展为 `step00 step01 step02 step03 step04 step05 step06 step07 step08` |
| `squad-engine` | 修改 | [src/workspace.rs](../../src/workspace.rs) | `EMBEDDED_CONFIG_FILES` 增补 `kube-vip.yaml.gtmpl`、`metrics-server.yaml.gtmpl` 及 `addon-metrics-server` Role 文件 |
| `squad-daemon` | 修改 | [src/daemon/routes/templates.rs](../../src/daemon/routes/templates.rs) | `PREVIEW_TEMPLATES` 增补 `kube-vip.yaml` 与 `metrics-server.yaml`（共 9 项实时渲染预览） |
| `squad-web` | 修改 | [web/src/pages/InventoryPage.tsx](../../web/src/pages/InventoryPage.tsx) | 在对应 `@ark-ui/react` 标签页暴露 Cilium 路由模式、`kube-vip` 租约、`etcd` 配额/快照、Kubelet 预留、内网 NTP、`metrics-server` 等结构化表单控件 |
| `squad-ops-qa` | 修改 | [test/configs_render_tests.rs](../../test/configs_render_tests.rs) | `TEMPLATE_FILES` 扩展至 8 项；新增 BUG-01..05 与 GAP-01..08 全分支回归单测 |
| `squad-ops-qa` | 修改 | [test/workspace_and_events_tests.rs](../../test/workspace_and_events_tests.rs) | 校验空工作区首次自举释放 `kube-vip.yaml.gtmpl`、`metrics-server.yaml.gtmpl` 与 `addon-metrics-server` |
| `squad-ops-qa` | 新建 | `scripts/gate/step08.sh` | Phase 2 端到端沙盒黑盒门禁脚本（验证 CLI + Daemon API 渲染、语法核验与离线制品盘点联动） |

---

## 2. Rust 与 Daemon 变更契约

### 2.1 工作区编译期内嵌清单（`src/workspace.rs`）

在 `EMBEDDED_CONFIG_FILES` 按字典序新增 4 项静态资产（保持绝不内嵌 `configs/inventory.yaml.full`）：
1. `"configs/roles/addon-metrics-server/defaults/main.yaml"`
2. `"configs/roles/addon-metrics-server/tasks/main.yaml"`
3. `"configs/templates/kube-vip.yaml.gtmpl"`
4. `"configs/templates/metrics-server.yaml.gtmpl"`

### 2.2 在线模板渲染预览扩展（`src/daemon/routes/templates.rs`）

`PREVIEW_TEMPLATES` 从 7 项扩展为 9 项（兼容 `step04.sh` 中 `count >= 7` 与 `invalid_count == 0` 门禁断言）：
- `("kubeadm-config.yaml", "templates/kubeadm-config.yaml.gtmpl", "yaml")`
- `("kube-vip.yaml", "templates/kube-vip.yaml.gtmpl", "yaml")`
- `("containerd-config.toml", "templates/containerd-config.toml.gtmpl", "toml")`
- `("etcd.service", "templates/etcd.service.gtmpl", "systemd")`
- `("cilium-values.yaml", "templates/cilium-values.yaml.gtmpl", "yaml")`
- `("nodelocaldns.yaml", "templates/nodelocaldns.yaml.gtmpl", "yaml")`
- `("local-volume.yaml", "templates/local-volume.yaml.gtmpl", "yaml")`
- `("metrics-server.yaml", "templates/metrics-server.yaml.gtmpl", "yaml")`
- `("images.yaml", "images.yaml", "yaml")`

[web/src/pages/TemplatesPage.tsx](../../web/src/pages/TemplatesPage.tsx) 已采用动态列表渲染 `res.files`，无需硬编码改动即可直接展示新增的 `kube-vip.yaml` 与 `metrics-server.yaml` 预览及字节体积、语法校验徽标。

---

## 3. Park UI 前端配置台扩展契约（`web/src/pages/InventoryPage.tsx`）

严格遵守铁律三与 Clean Craft 微文案标准（零原生 `<select>`、零 `any`、2–4 字简练标签、字面量格式占位符、全数值输入框附加 `tabular-nums`）：

| 所属标签页 | 控件类型 | 字段标签 | 绑定 `vars` 键路径 | 占位符 / 选项值 |
| :--- | :--- | :--- | :--- | :--- |
| `连接提权` | `Switch` | `同步登录账号凭据` | `sync_login_user_kubeconfig` | 开启时同步 `~/.kube/config`（`0600`） |
| `集群网络` | `Select`（Ark UI） | `Cilium 路由模式` | `cilium_routing_mode` | `tunnel`（VXLAN 隧道） / `native`（同二层直连） |
| `集群网络` | `Switch` | `自动节点直连路由` | `cilium_auto_direct_node_routes` | `routing_mode === "native"` 时展示 |
| `集群网络` | `Switch` | `eBPF 源地址伪装` | `cilium_bpf_masquerade` | Cilium CNI 下展示 |
| `集群网络` | `Input` | `VIP 租约秒数` | `kube_vip_lease_duration` | `15`（`tabular-nums`） |
| `集群网络` | `Input` | `VIP 续租期限` | `kube_vip_renew_deadline` | `10`（`tabular-nums`） |
| `集群网络` | `Input` | `VIP 重试间隔` | `kube_vip_retry_period` | `2`（`tabular-nums`） |
| `集群网络` | `Switch` | `启用 Metrics Server` | `addons.metrics_server` | 联动离线镜像同步与版本字段 |
| `组件版本` | `Input` | `Metrics Server` | `metrics_server_version` | `v0.8.1`（`tabular-nums`） |
| `系统基线` | `Input` | `内网 NTP 服务器` | `ntp_servers`（逗号/换行拆分为字符串数组） | `10.0.0.1, 10.0.0.2`（`tabular-nums`） |
| `系统基线` | `Switch` | `强制时钟同步校验` | `require_time_sync` | 失同步时阻断预检 |
| `系统基线` | `Input` | `etcd 配额字节` | `etcd_quota_backend_bytes` | `4294967296`（`tabular-nums`） |
| `系统基线` | `Switch` | `etcd 定时快照` | `etcd_snapshot_enabled` | 启用本机 `0600` 周期快照 |
| `系统基线` | `Input` | `Kubelet 驱逐阈值` | `kubelet_eviction_hard_memory_available` | `500Mi`（`tabular-nums`） |

---

## 4. 新增需求追踪条目（`C30` ～ `C33`）与 `scripts/gate/step08.sh` 规格

### 4.1 `A7-REQUIREMENTS-TRACEABILITY.md` 增量定义

| 编号 | 领域 | 能力规格描述 | 核心实现模块 | 绑定门禁脚本断言 |
| :--- | :--- | :--- | :--- | :--- |
| `C30` | E 集群交付 | Debian 13 内网 NTP 授时自动下发/同步预检与内核脏页/连接跟踪 `sysctl` 基线收敛 | `configs/roles/debian13-preflight/`、`configs/deploy.yaml` | `step08` `"preflight-ntp-and-sysctl-render"` |
| `C31` | E 集群交付 | `kube-vip` 统一模板与稳健租约、外部 `etcd` 配额压缩/`0600` 定时快照及 Kubelet 资源预留与异构 `conf.d` 覆盖 | `configs/templates/{kube-vip,etcd.service,kubeadm-config}*` | `step08` `"control-plane-kubevip-etcd-kubelet"` |
| `C32` | E 集群交付 | Cilium KPR/L2 自动跳过并清理 `kube-proxy`、`native` 直连路由、`nodelocaldns` LRP 无环路重定向与 CoreDNS 跨节点高可用 | `configs/roles/cni-cilium/`、`configs/templates/{cilium-values,nodelocaldns}*` | `step08` `"cilium-kpr-lrp-and-coredns-ha"` |
| `C33` | E/H 扩展与预览 | 全仓 `kubectl --kubeconfig` 自包含、OpenEBS 最小权限 RBAC、可选离线 `metrics-server` 及 Daemon 9 模板在线预览联动 | `configs/templates/{local-volume,metrics-server}*`、`src/daemon/routes/templates.rs` | `step08` `"addons-rbac-metrics-and-preview"` |

### 4.2 `scripts/gate/step08.sh` 黑盒验收流程

运行于 `.gate/tmp-step08-slot${WT_SLOT}/` 独立沙盒并支持多槽位并发：
1. `"preflight-ntp-and-sysctl-render"`：执行 `configs_render_tests` 中 NTP `timesyncd`/`chrony` 条件分支与 Play 1 脏页 `sysctl` 断言，并在沙盒本地 Playbook 验证 `0700` 快照目录收敛。
2. `"control-plane-kubevip-etcd-kubelet"`：通过 Daemon `PUT /api/v1/inventory` 注入 3 Master + 10 Worker 拓扑参数，调用 `POST /api/v1/templates/render` 验证 `kube-vip.yaml`（租约 `15/10/2`）、`etcd.service`（`4294967296` + `periodic/1h` + `LimitNOFILE=1048576`）与 `kubeadm-config.yaml`（资源预留、`evictionHard`、`maxParallelImagePulls: 3`、`enable-aggregator-routing`）全部 `syntax_valid == true`。
3. `"cilium-kpr-lrp-and-coredns-ha"`：在 Daemon 开启 `cilium_l2_announcements: true` + `cilium_routing_mode: "native"` + `cilium_auto_direct_node_routes: true`，在线渲染并断言 `cilium-values.yaml` 包含 `routingMode: "native"`、`localRedirectPolicies.enabled: true`、`socketLB.hostNamespaceOnly: true`、`k8sClientRateLimit`（`20/40`），且 `nodelocaldns.yaml` 包含 `CiliumLocalRedirectPolicy`、`dnsPolicy: Default`、无 `hostNetwork: true`；同时运行 `kubeadm init --skip-phases=addon/kube-proxy` 与 CoreDNS HA 拓扑单测。
4. `"addons-rbac-metrics-and-preview"`：开启 `addons.metrics_server: true`，验证 `POST /api/v1/templates/render` 返回全部 9 份文件语法合法、`local-volume.yaml` `ClusterRole` 零 `secrets`/`pods/exec`/`*` 越权，且 `GET /api/v1/artifacts/status` 的 `images` 列表动态纳入 `metrics-server`；脚本末行输出 `GATE step08 PASS`。
