# 04 · Phase 2 · Step 04：干净空态自举、Agent 全链路 `curl` 接口、Rust/Park UI 联动与 `step08` 三级门禁

本步骤完成平台「部署即干净空态（零预置测试配置）」与「Agent 100% `curl` 无交互配置/排障/凭据闭环」底座改造，并实现 `configs/` 资产向 Rust 单二进制内嵌、Daemon 9 模板预览、内嵌 Park UI 空态与配置台及 `G1 / G2 / G3` 自动化门禁的全栈对齐（对应能力 `C30` ～ `C34`）。

---

## 1. 跨分队职责与文件变更矩阵

严格遵循 [MULTI_AGENT_TEAM_WORKFLOW.md](../../../docs/MULTI_AGENT_TEAM_WORKFLOW.md) 独占写入白名单拆分：

| 负责角色 | 动作 | 文件路径 | 变更内容说明 |
| :--- | :---: | :--- | :--- |
| `orchestrator` | 修改 | [src/daemon/routes/mod.rs](../../../src/daemon/routes/mod.rs) | 挂载新增的 5 条 Agent `curl` 路由（`PATCH`/`DELETE /api/v1/inventory`、`PUT /api/v1/inventory/ssh-key`、`GET /api/v1/jobs/{id}/logs`、`GET /api/v1/backups/kubeconfig`） |
| `orchestrator` | 修改 | [docs/API_CONTRACT.md](../../../docs/API_CONTRACT.md) | 补充干净空态 `configured` 契约与「Agent 纯 `curl` 全生命周期无交互操作规范」 |
| `orchestrator` | 修改 | [docs/standards/A4-API-CONTRACT-INDEX.md](../../../docs/standards/A4-API-CONTRACT-INDEX.md) | 登记新增的 5 条已挂载路由（总计 39 条），同步 `POST /api/v1/templates/render` 为 8 个 `.gtmpl` + `images.yaml` |
| `orchestrator` | 修改 | [docs/standards/A7-REQUIREMENTS-TRACEABILITY.md](../../../docs/standards/A7-REQUIREMENTS-TRACEABILITY.md) | 同步 `C23` 模板计数；按 6 列规范新增 `C30` ～ `C34` 并绑定 `step08` 门禁断言 |
| `orchestrator` | 修改 | [docs/QUALITY_GATES_AND_VERIFICATION.md](../../../docs/QUALITY_GATES_AND_VERIFICATION.md) | 更新模板预览计数说明（8 个 `.gtmpl` + `images.yaml`）、干净空态规则并登记 `step08.sh` |
| `orchestrator` | 修改 | [scripts/gate/all.sh](../../../scripts/gate/all.sh) | 将默认 `ACTIVE_GATES` 扩展为 `step00 step01 step02 step03 step04 step05 step06 step07 step08` |
| `squad-engine` | 修改 | [src/inventory/resolver.rs](../../../src/inventory/resolver.rs) | `resolve_simple_inventory` 支持扁平 `hosts`/`roles` 清单按角色拓扑继承 `<role>.vars` |
| `squad-engine` | 修改 | [src/workspace.rs](../../../src/workspace.rs) | `EMBEDDED_CONFIG_FILES` 增补 `kube-vip.yaml.gtmpl`、`metrics-server.yaml.gtmpl` 及 `addon-metrics-server` Role 文件，并提供干净空态默认 `inventory.yaml` 文本访问器供重置路由复用 |
| `squad-daemon` | 修改 | [src/daemon/routes/health.rs](../../../src/daemon/routes/health.rs) | `GET /api/v1/system/overview` 增加 `configured: bool` 字段，空态 `hosts == 0` 时零报错返回完整概览统计 |
| `squad-daemon` | 修改 | [src/daemon/routes/inventory.rs](../../../src/daemon/routes/inventory.rs) | 增加 `configured` 判定；`PUT` 支持 `application/x-yaml` 原文件直传并返回 `warnings`；新增 `PATCH`（JSON Merge Patch）、`DELETE`（重置回干净空态）与 `PUT /ssh-key`（`0600` 托管工作区 SSH 私钥） |
| `squad-daemon` | 修改 | [src/daemon/routes/jobs.rs](../../../src/daemon/routes/jobs.rs) | 新增 `GET /api/v1/jobs/{id}/logs` 非流式结构化 JSON 事件与失败任务摘要查询路由 |
| `squad-daemon` | 修改 | [src/daemon/routes/operations.rs](../../../src/daemon/routes/operations.rs) | `prep-hosts` 与集群类 Playbook（`deploy`/`cleanup`）在 `configured == false` 时快速返回 `400 INVALID_ARGUMENT` |
| `squad-daemon` | 修改 | [src/daemon/routes/pki.rs](../../../src/daemon/routes/pki.rs) | 新增 `GET /api/v1/backups/kubeconfig` 单端点直出已回收的首控 `admin.conf` |
| `squad-daemon` | 修改 | [src/daemon/routes/templates.rs](../../../src/daemon/routes/templates.rs) | `PREVIEW_TEMPLATES` 增补 `kube-vip.yaml` 与 `metrics-server.yaml`（共 9 项实时渲染预览）并同步文档注释 |
| `squad-web` | 修改 | [web/src/lib/api/auth.ts](../../../web/src/lib/api/auth.ts) | `SystemOverviewResponse` 同步 `configured: boolean` 强类型字段 |
| `squad-web` | 修改 | [web/src/lib/api/inventory.ts](../../../web/src/lib/api/inventory.ts) | `GetInventoryResponse` / `PutInventoryResponse` 同步 `configured`、`hosts_count`、`warnings` 类型定义 |
| `squad-web` | 修改 | [web/src/pages/OverviewPage.tsx](../../../web/src/pages/OverviewPage.tsx) | `configured === false` 时渲染干净的「未配置集群」空态提示与跳转「集群配置」主操作入口 |
| `squad-web` | 修改 | [web/src/pages/InventoryPage.tsx](../../../web/src/pages/InventoryPage.tsx) | 清除 `batchPrefix` 预填的 `"c23-p"` 测试前缀（改为空串 `""`）；在各 `@ark-ui/react` 标签页暴露 Phase 2 新增结构化表单控件 |
| `squad-ops-qa` | 新建 | `test/fixtures/inventory-ha-sample.yaml` | 承载 6 节点 3M+3W 高可用测试夹具，彻底将单测样本与生产内嵌 `configs/inventory.yaml` 解耦 |
| `squad-ops-qa` | 修改 | [test/inventory_tests.rs](../../../test/inventory_tests.rs) | 新增扁平 `hosts`/`roles` 拓扑下 `vars` < `<role>.vars` < `hosts.<host>` 变量优先级单测 |
| `squad-ops-qa` | 修改 | [test/configs_render_tests.rs](../../../test/configs_render_tests.rs) | 切换读取 `test/fixtures/inventory-ha-sample.yaml`；校验生产 `configs/inventory.yaml` 零预置主机与零非空口令；`TEMPLATE_FILES` 扩至 8 项并覆盖 BUG-01..05 与 GAP-01..08 |
| `squad-ops-qa` | 修改 | [test/workspace_and_events_tests.rs](../../../test/workspace_and_events_tests.rs) | 校验空工作区首次自举释放新增模板/Role，且释放后的 `inventory.yaml` 为零节点干净空态 |
| `squad-ops-qa` | 修改 | [scripts/gate/step04.sh](../../../scripts/gate/step04.sh) | 先断言新实例干净空态，再通过 `curl -X PATCH /api/v1/inventory` 创建节点与密钥后验证脱敏、保密与模板预览 |
| `squad-ops-qa` | 修改 | [scripts/gate/step05.sh](../../../scripts/gate/step05.sh) | 改用 `curl -X PATCH /api/v1/inventory` 注入本地模拟 Harbor 地址（替代对旧预置 `10.0.0.10` 的 `sed` 替换） |
| `squad-ops-qa` | 修改 | [web/e2e/parkui-and-journey.spec.ts](../../../web/e2e/parkui-and-journey.spec.ts) | Gate 5 适配干净空态：验证初始 `0` 节点引导态后，在表单中添加控制面节点与私库配置并完成保存、模板预览与编排闭环 |
| `squad-ops-qa` | 新建 | `scripts/gate/step08.sh` | Phase 2 端到端沙盒黑盒门禁脚本（验证干净空态、Agent 纯 `curl` 全生命周期、9 模板渲染核验与离线制品联动） |

---

## 2. Rust 与 Daemon 变更契约

### 2.1 干净空态自举与 `configured` 就绪判定

1. **零预置测试数据铁律**：
   - `Workspace::ensure_initialized()` 在全新目录或容器 `/data` 挂载卷启动时，仅释放内置编排剧本、Role、`.gtmpl` 模板与空白拓扑骨架 [configs/inventory.yaml](../../../configs/inventory.yaml)（`hosts: {}`、角色组为空数组、`control_plane_endpoint`/`vip_interface`/`dns_upstream`/`registry.url`/`registry.host`/`registry.username`/`registry.password`/`ansible_ssh_pass` 均为空字符串 `""`）；
   - 因口令字段均为空串，[src/daemon/mask.rs](../../../src/daemon/mask.rs) 不会输出误导性的 `"********"` 掩码。
2. **`configured: bool` 统一判定准则**：
   - 当且仅当以下 4 项同时满足时 `configured == true`：① 解析后非 `localhost` 节点总数 `> 0`；② `kube_control_plane` 组非空；③ `vars.control_plane_endpoint` 非空；④ `vars.registry.url` 非空。
   - `GET /api/v1/system/overview` 与 `GET / PUT / PATCH / DELETE /api/v1/inventory` 统一返回 `configured: bool`；
   - 当 `configured == false` 时，`GET /api/v1/artifacts/status` 与 `POST /api/v1/artifacts/download`（`hosts: localhost` 离线预拉取）正常可用；而 `POST /api/v1/operations/prep-hosts` 及 `POST /api/v1/operations/run`（`playbook` 为 `"deploy"` 或 `"cleanup"`）立即返回 HTTP `400 INVALID_ARGUMENT`，明确提示需先创建集群主机与私库配置。

### 2.2 面向 Agent 的全链路 `curl` 自动化接口契约

所有端点统一支持无状态 `Authorization: Bearer <admin_token>` 头（Agent 可在启动前通过环境变量 `RTKK_AUTH_TOKEN` 注入确定性高熵令牌，或直接读取 `<work_dir>/.rtkk-daemon/admin.token`），无需维护浏览器 Cookie：

| 方法 | 路由路径 | 互斥级别 | 请求与响应规格 |
| :--- | :--- | :--- | :--- |
| `PATCH` | `/api/v1/inventory` | `mutating` | 遵循 RFC 7396 JSON Merge Patch：接收局部 JSON（如仅传 `{"vars":{"control_plane_endpoint":"...","registry":{...}},"hosts":{...},"roles":{...}}`），与磁盘现存配置执行深度合并（字段值传 `null` 即删除该主机或键，未提及字段与磁盘已有密文无损保留），校验通过后留存 `.bak`（`0600`）并原子落盘，返回 `{saved, backup_path, configured, hosts_count, groups, derived, warnings}` |
| `PUT` | `/api/v1/inventory` | `mutating` | 除既有 JSON `{"mode":"structured"\|"yaml", ...}` 外，原生识别 `Content-Type: application/x-yaml`（或 `text/yaml`）原始请求体，支持 `curl -X PUT --data-binary @inventory.yaml` 零 JSON 转义直传；响应体补齐 `{saved, backup_path, configured, hosts_count, groups, derived, warnings}` |
| `DELETE` | `/api/v1/inventory` | `mutating` | 将当前 `configs/inventory.yaml` 备份至 `configs/inventory.yaml.bak`（`0600`），并原子恢复为内嵌干净空态骨架，返回 `{reset: true, configured: false, hosts_count: 0}` |
| `PUT` | `/api/v1/inventory/ssh-key` | `mutating` | 接收 JSON `{"private_key_pem": "-----BEGIN OPENSSH PRIVATE KEY-----..."}` 或 `text/plain` PEM 原文，校验非空 PEM 头尾后创建 `0700` 目录 `<work_dir>/pki/ssh/`，以 `0600` 权限原子落盘 `pki/ssh/id_ssh` 并自动将 `vars.ansible_ssh_private_key_file` 设为 `"pki/ssh/id_ssh"`，返回 `{saved: true, key_rel_path: "pki/ssh/id_ssh"}`（任何读取接口绝不回显私钥原文） |
| `GET` | `/api/v1/jobs/{id}/logs` | `readonly` | 支持查询参数 `?after_seq=0&limit=200&tail=50&failed_only=false`，直接读取 `<work_dir>/logs/jobs/<job_id>.jsonl` 返回结构化 JSON `{job_id, status, exit_code, next_seq, failed_tasks, events}`，供 Agent 短连接 `curl` 轮询进度与精准提取报错节点 `stderr` |
| `GET` | `/api/v1/backups/kubeconfig` | `readonly` | 从 `<work_dir>/rtkk_bak/nodes/*/kubeconfig/admin.conf`（优先匹配当前 `first_control_plane` IP）直接返回 `admin.conf` 原文（`Content-Type: application/x-yaml`）；尚未回收生成时返回 `404 NOT_FOUND` |

**Agent 纯 `curl` 从空白实例到集群交付标准调用序列**（写入 [docs/API_CONTRACT.md](../../../docs/API_CONTRACT.md)）：

```bash
BASE="http://127.0.0.1:19912/api/v1"
AUTH="Authorization: Bearer $(tr -d '\r\n' < .rtkk-daemon/admin.token)"

# 1. 确认新实例处于干净空态 (configured=false, hosts=0)
curl -fsS -H "$AUTH" "$BASE/system/overview"

# 2. 托管 0600 SSH 登录私钥并增量创建集群拓扑与参数
curl -fsS -X PUT -H "$AUTH" -H "Content-Type: text/plain" \
  --data-binary @~/.ssh/id_ed25519 "$BASE/inventory/ssh-key"

curl -fsS -X PATCH -H "$AUTH" -H "Content-Type: application/json" "$BASE/inventory" -d '{
  "vars": {
    "control_plane_endpoint": "192.168.26.30:6443",
    "vip_interface": "ens18",
    "dns_upstream": "192.168.26.1",
    "cilium_kube_proxy_replacement": true,
    "cilium_routing_mode": "native",
    "cilium_auto_direct_node_routes": true,
    "registry": {"url": "192.168.26.3/rtkk", "host": "192.168.26.3", "username": "admin", "password": "<SECRET>"}
  },
  "hosts": {"cp-1": "192.168.26.31", "wk-1": "192.168.26.40"},
  "roles": {"kube_control_plane": ["cp-1"], "kube_node": ["wk-1"], "etcd": ["cp-1"]}
}'

# 3. 连通性探活、9 模板语法预检与异步编排执行
curl -fsS -X POST -H "$AUTH" -H "Content-Type: application/json" -d '{}' "$BASE/inventory/probe"
curl -fsS -X POST -H "$AUTH" -H "Content-Type: application/json" -d '{"templates":["all"]}' "$BASE/templates/render"
JOB_ID="$(curl -fsS -X POST -H "$AUTH" -H "Content-Type: application/json" \
  -d '{"playbook":"deploy","tags":[]}' "$BASE/operations/run" | jq -r '.job_id')"

# 4. 结构化 JSON 日志轮询与单命令导出 0600 kubeconfig
curl -fsS -H "$AUTH" "$BASE/jobs/${JOB_ID}/logs?tail=30"
umask 0077 && curl -fsS -H "$AUTH" "$BASE/backups/kubeconfig" > ~/.kube/config
```

### 2.3 扁平 Inventory 角色组变量继承（`src/inventory/resolver.rs`）

无需改动 [src/inventory/model.rs](../../../src/inventory/model.rs)（顶层 `<role_name>: { vars: { ... } }` 已由 `#[serde(flatten)] pub groups: HashMap<String, GroupConfig>` 原生反序列化，且 [src/daemon/mask.rs](../../../src/daemon/mask.rs) 递归脱敏与 [web/src/pages/InventoryPage.tsx](../../../web/src/pages/InventoryPage.tsx) 深拷贝写回均天然无损保留未知顶层块）：
- 在 `resolve_simple_inventory` 解析完各角色组成员集合与父子角色有向无环图后，按**父角色 → 子角色**确定性拓扑顺序合并主机所属角色在 `inventory.groups` 中声明的 `vars`；
- 最终单机变量优先级固定为：`inventory.vars` < `inventory.all.vars` < `<parent_role>.vars` < `<child_role>.vars` < `hosts.<hostname>` 单机字段，支撑异构集群在扁平 `inventory.yaml` 中为 `kube_control_plane`（如 16G Master）与 `kube_node`（如 48G/64G Worker）声明分档 `kubelet_*` 预留参数。

### 2.4 工作区编译期内嵌清单（`src/workspace.rs`）

在 `EMBEDDED_CONFIG_FILES` 按字典序新增 4 项静态资产（内嵌的 `configs/inventory.yaml` 为干净空态骨架，绝不内嵌任何测试拓扑夹具）：
1. `"configs/roles/addon-metrics-server/defaults/main.yaml"`
2. `"configs/roles/addon-metrics-server/tasks/main.yaml"`
3. `"configs/templates/kube-vip.yaml.gtmpl"`
4. `"configs/templates/metrics-server.yaml.gtmpl"`

### 2.5 在线模板渲染预览扩展（`src/daemon/routes/templates.rs`）

`PREVIEW_TEMPLATES` 从 7 项扩展为 9 项（同步更新 `RenderTemplatesRequest::templates` 文档注释，兼容 `step04.sh` 中 `count >= 7` 与 `invalid_count == 0` 门禁断言）：
- `("kubeadm-config.yaml", "templates/kubeadm-config.yaml.gtmpl", "yaml")`
- `("kube-vip.yaml", "templates/kube-vip.yaml.gtmpl", "yaml")`
- `("containerd-config.toml", "templates/containerd-config.toml.gtmpl", "toml")`
- `("etcd.service", "templates/etcd.service.gtmpl", "systemd")`
- `("cilium-values.yaml", "templates/cilium-values.yaml.gtmpl", "yaml")`
- `("nodelocaldns.yaml", "templates/nodelocaldns.yaml.gtmpl", "yaml")`
- `("local-volume.yaml", "templates/local-volume.yaml.gtmpl", "yaml")`
- `("metrics-server.yaml", "templates/metrics-server.yaml.gtmpl", "yaml")`
- `("images.yaml", "images.yaml", "yaml")`

[web/src/pages/TemplatesPage.tsx](../../../web/src/pages/TemplatesPage.tsx) 已内置 `hosts.length === 0` 空态视图（「暂无可渲染节点」→ 跳转「集群配置」）并动态渲染 `res.files`，无需硬编码改动即可兼容干净初始空态及 9 项模板实时预览。

---

## 3. Park UI 前端空态与配置台扩展契约（`OverviewPage.tsx` / `InventoryPage.tsx`）

1. **干净初始空态交互**：
   - [web/src/pages/OverviewPage.tsx](../../../web/src/pages/OverviewPage.tsx)：当 `data.configured === false` 时，顶部状态徽标显示 `待创建配置`，并展示空态卡片（标题 `未配置集群`，主操作按钮 `创建配置` 导航至 `/inventory`）；
   - [web/src/pages/InventoryPage.tsx](../../../web/src/pages/InventoryPage.tsx)：移除 `batchPrefix` 默认硬编码的实验室前缀 `"c23-p"`（初始值设为 `""`，仅以 `placeholder="node-"` 展示格式示例）。
2. **新增结构化参数控件**（严格遵守铁律三与 Clean Craft 微文案标准：零原生 `<select>`、零 `any`、简练领域名词标签、纯字面量格式占位符、全数值输入框附加 `tabular-nums`）：

| 所属标签页 | 控件类型 | 字段标签 | 绑定 `vars` 写入方式 | 占位符 / 选项规格 |
| :--- | :--- | :--- | :--- | :--- |
| `连接提权` | `Switch` | `同步登录凭据` | `updateVarField("sync_login_user_kubeconfig", checked)` | 开启时同步 `~/.kube/config`（`0600`） |
| `集群网络` | `Select`（Ark UI） | `Cilium 路由模式` | `updateVarField("cilium_routing_mode", val)` | `tunnel`（VXLAN 隧道） / `native`（同二层直连） |
| `集群网络` | `Switch` | `节点直连路由` | `updateVarField("cilium_auto_direct_node_routes", checked)` | `cilium_routing_mode === "native"` 时展示 |
| `集群网络` | `Switch` | `eBPF 源伪装` | `updateVarField("cilium_bpf_masquerade", checked)` | Cilium CNI 下展示 |
| `集群网络` | `Input` | `VIP 租约秒数` | `updateVarField("kube_vip_lease_duration", val)` | `15`（`tabular-nums`） |
| `集群网络` | `Input` | `VIP 续租期限` | `updateVarField("kube_vip_renew_deadline", val)` | `10`（`tabular-nums`） |
| `集群网络` | `Input` | `VIP 重试间隔` | `updateVarField("kube_vip_retry_period", val)` | `2`（`tabular-nums`） |
| `集群网络` | `Switch` | `Metrics Server` | `updateNestedVarField("addons", "metrics_server", checked)` | 嵌套写入 `vars.addons.metrics_server`，联动 `images.yaml` |
| `组件版本` | `Input` | `Metrics Server` | `updateVarField("metrics_server_version", val)` | `v0.8.1`（`tabular-nums`） |
| `系统基线` | `Input` | `内网 NTP 源` | 本地草稿态输入，`onBlur` / 保存时按 `/[\s,]+/` 拆分为 `ntp_servers` 数组 | `10.0.0.1, 10.0.0.2`（`tabular-nums`，防输入期吞分隔符） |
| `系统基线` | `Switch` | `时钟同步强校验` | `updateVarField("require_time_sync", checked)` | 失同步时阻断预检 |
| `系统基线` | `Input` | `etcd 配额字节` | `updateVarField("etcd_quota_backend_bytes", val)` | `4294967296`（`tabular-nums`） |
| `系统基线` | `Switch` | `etcd 定时快照` | `updateVarField("etcd_snapshot_enabled", checked)` | 启用本机 `0600` 周期快照 |
| `系统基线` | `Input` | `Kubelet 驱逐阈值` | `updateVarField("kubelet_eviction_hard_memory_available", val)` | `500Mi`（`tabular-nums`） |

---

## 4. 新增需求追踪条目（`C30` ～ `C34`）与 `scripts/gate/step08.sh` 规格

### 4.1 `A7-REQUIREMENTS-TRACEABILITY.md` 增量定义（严格对齐 6 列 `check_traceability.py` 解析契约）

| 编号 | 领域 | 能力规格描述 | 状态 / 步骤 | 核心实现模块 | 绑定门禁脚本断言 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `C30` | E 集群交付 | Debian 13 内网 NTP 授时互斥下发/有界同步预检与内核脏页/连接跟踪 `sysctl` 基线收敛 | 已交付（Step 08） | `configs/roles/debian13-preflight/`、`configs/deploy.yaml` | step08 `"preflight-ntp-and-sysctl-render"` |
| `C31` | E 集群交付 | `kube-vip` 统一模板与稳健租约、外部 `etcd` 配额压缩/`0600` 定时快照及 Kubelet `.conf` 异构角色分档覆盖 | 已交付（Step 08） | `src/inventory/resolver.rs`、`configs/templates/{kube-vip,etcd.service,kubeadm-config}*` | step08 `"control-plane-kubevip-etcd-kubelet"` |
| `C32` | E 集群交付 | Cilium KPR/L2 自动跳过并全节点清理 `kube-proxy`、`native` 直连路由、`nodelocaldns` LRP 无环路重定向与 CoreDNS 高可用 | 已交付（Step 08） | `configs/roles/cni-cilium/`、`configs/templates/{cilium-values,nodelocaldns}*` | step08 `"cilium-kpr-lrp-and-coredns-ha"` |
| `C33` | E/H 扩展与预览 | 全仓 `kubectl --kubeconfig` 自包含、OpenEBS 最小权限 RBAC、可选离线 `metrics-server` 及 Daemon 9 模板在线预览联动 | 已交付（Step 08） | `configs/templates/{local-volume,metrics-server}*`、`src/daemon/routes/templates.rs` | step08 `"addons-rbac-metrics-and-preview"` |
| `C34` | G/H 空态与自动化 | 平台部署零预置测试配置（干净空态自举）与 Agent 全链路 `curl` 自动化接口（`PATCH`/YAML/`DELETE`/`ssh-key`/`logs`/`kubeconfig`） | 已交付（Step 08） | `configs/inventory.yaml`、`src/daemon/routes/{inventory,jobs,pki,health}.rs` | step08 `"clean-slate-and-agent-curl-workflow"` |

### 4.2 `scripts/gate/step08.sh` 黑盒验收流程

运行于 `.gate/tmp-step08-slot${WT_SLOT}/` 独立沙盒并支持多槽位并发，通过 `run_assertion "<name>" <fn>` 逐项执行（与 `scripts/check_traceability.py` 双向强绑定）：
1. `run_assertion "clean-slate-and-agent-curl-workflow"`: 在全新空白工作区启动 `rtkk serve`，使用纯 `curl` 断言初始 `GET /api/v1/system/overview` 与 `GET /api/v1/inventory` 返回 `configured == false`、`counts.hosts == 0`、零 `"********"` 假掩码，且此时触发 `deploy` 返回 `400` 拦截；随后全程仅用 `curl` 依次验证 `PUT /api/v1/inventory/ssh-key`（断言 `pki/ssh/id_ssh` 权限 `0600` 且 API 零私钥回显）、`PATCH /api/v1/inventory` 增量创建配置（返回 `configured == true`）、`PUT /api/v1/inventory` `application/x-yaml` 原生 YAML 直传、触发本地异步任务并通过 `GET /api/v1/jobs/{id}/logs` 获取结构化 JSON 事件、验证 `GET /api/v1/backups/kubeconfig` 导出，最后执行 `DELETE /api/v1/inventory` 确认重置回 `configured == false` 干净空态。
2. `run_assertion "preflight-ntp-and-sysctl-render"`: 执行 `configs_render_tests` 中 NTP `chrony`/`timesyncd` 互斥分支与 Play 1 脏页 `sysctl` 断言，并在沙盒本地 Playbook 验证 `0700` 快照目录收敛。
3. `run_assertion "control-plane-kubevip-etcd-kubelet"`: 通过 `curl -X PATCH /api/v1/inventory` 注入含 `kube_control_plane` / `kube_node` 分组变量覆盖的 3 Master + 10 Worker 拓扑参数，验证角色分档合并生效，并调用 `POST /api/v1/templates/render` 验证 `kube-vip.yaml`（租约 `15/10/2`）、`etcd.service`（`4294967296` + `periodic/1h` + `LimitNOFILE=1048576`）与 `kubeadm-config.yaml`（资源预留、`evictionHard`、`maxParallelImagePulls: 3`、`enable-aggregator-routing`）全部 `syntax_valid == true`。
4. `run_assertion "cilium-kpr-lrp-and-coredns-ha"`: 通过 `curl -X PATCH /api/v1/inventory` 开启 `cilium_l2_announcements: true` + `cilium_routing_mode: "native"` + `cilium_auto_direct_node_routes: true`，在线渲染并断言 `cilium-values.yaml` 包含 `routingMode: "native"`、`localRedirectPolicies.enabled: true`、`socketLB.hostNamespaceOnly: true`、`k8sClientRateLimit`（`20/40`），且 `nodelocaldns.yaml` 包含 `CiliumLocalRedirectPolicy`、`dnsPolicy: Default`、无 `hostNetwork: true`；同时运行 `kubeadm init --skip-phases=addon/kube-proxy`、Play 6b 全节点清理与单/多节点 CoreDNS 拓扑单测。
5. `run_assertion "addons-rbac-metrics-and-preview"`: 通过 `curl -X PATCH /api/v1/inventory` 开启 `addons.metrics_server: true`，验证 `POST /api/v1/templates/render` 返回全部 9 份文件语法合法、`metrics-server.yaml` 包含 `/tmp` `emptyDir` 与 `insecureSkipTLSVerify: true`、`local-volume.yaml` `ClusterRole` 零 `secrets`/`pods/exec`/`*` 越权，且 `GET /api/v1/artifacts/status` 的 `images` 列表动态纳入 `metrics-server`；脚本末行调用 `gate_pass "step08"` 输出 `GATE step08 PASS`。
