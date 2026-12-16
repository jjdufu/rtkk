# A1 · 模块词表、纯 Daemon 启动参数、前端路由、公共枚举与环境变量规范

本文档作为全仓命名、枚举序列化字面量、前端路由与环境变量的唯一标准词典，供 Rust 核心引擎、Daemon 路由与 Park UI 前端强类型层同源对齐。

---

## 1. Rust 顶层模块词表（`src/`）

| 模块路径 | 状态 | 核心职责边界 |
| :--- | :--- | :--- |
| `src/main.rs` | 已交付 | 二进制唯一入口，驱动 Tokio 运行时与日志优雅刷新 |
| `src/lib.rs` | 已交付 | 库根导出与 Workspace 级零豁免 Lint 契约 |
| `src/args.rs` | 已交付 | 纯 Daemon 扁平根级参数解析（`--listen`、`--data-dir`、`--token-file`、`--master-key-file`、`--healthcheck`、`-l/--log-file`） |
| `src/error.rs` | 已交付 | 统一结构化错误枚举 `RtkkError`（含 `Storage`、`Crypto`） |
| `src/db/` | 已交付 | 嵌入式 SQLite 12 表架构、单写微批线程、读连接池、`AES-256-GCM` 信封加密与 `AssetStore` 事务对账 |
| `src/monitor/` | 已交付 | 12 项只读基础设施健康探针、0..100 评分聚合、去重 `harden_tags` 与写锁避让周期调度器 |
| `src/connector/` | 已交付 | `LocalConnector`、`SshConnector`、`PrivilegeConfig`（`sudo`/`su`）、内存私钥口令与 `<data_dir>/known_hosts` |
| `src/inventory/` | 已交付 | 扁平/层级双模 Inventory 解析、DAG 环路检测、`TargetConfig` 构建、SQLite 凭据注入与 Worker 扩缩容守卫 |
| `src/playbook/` | 已交付 | 面向 `AssetStore` 的无盘 Playbook 编译、Roles 展开、并发批次引擎与集群动态变量注入 |
| `src/tasks/` | 已交付 | 12 类内置原子任务模块执行器（含进程内 `pull_images`/`push_images`、`ensure_harbor_projects` 与 6 类受控无盘 URI） |
| `src/template/` | 已交付 | `gtmpl` 严格渲染封装、40 个基础设施辅助函数与实例级 `TemplateRegistry` |
| `src/cert.rs` | 已交付 | ECDSA P-256 内存态证书签发、99 年 `GeneralizedTime`、叶证书截齐与链核验 |
| `src/registry/` | 已交付 | 纯 Rust OCI Distribution v2 进程内拉取/推送、SHA256 全链路校验、Bearer 交换与 Harbor v2 透明镜像 |
| `src/prep.rs` | 已交付 | 远端 OS 主机名探测与集群 `/etc/hosts` 标记块同步 |
| `src/logging/` | 已交付 | 文件/标准错误流结构化日志及作用域化 `ExecutionEvent` / `EventSink` |
| `src/utils.rs` | 已交付 | 八进制权限解析、Base64 编解码与通用路径工具 |
| `src/workspace.rs` | 已交付 | 静态编译期内置资产元数据索引与路径辅助 |
| `src/daemon/` | 已交付 | Axum 常驻 HTTP 服务（`:19912`）、令牌会话鉴权、脱敏器、双层作用域锁 `JobManager`、SQLite SSE 回放与内嵌静态资产 |

---

## 2. 纯 Daemon 根级启动参数全集

直接执行 `rtkk` 启动 HTTP/SSE 控制面与内嵌 Park UI，不提供独立运维子命令：

| 命令行选项 | 绑定环境变量 | 默认值 | 用途说明 |
| :--- | :--- | :--- | :--- |
| `--listen <ADDR>` | `RTKK_BIND_ADDR` | `127.0.0.1:19912` | HTTP/SSE 绑定监听地址（容器内 Compose 显式传入 `0.0.0.0:19912`） |
| `--data-dir <PATH>` | `RTKK_DATA_DIR` | `./data` | 统一 `<data_dir>`，承载 `rtkk.db`、`downloads/`、`known_hosts` 与默认令牌/主密钥（`0700`） |
| `--token-file <PATH>` | `RTKK_TOKEN_FILE` | `<data-dir>/admin.token` | 管理令牌持久化路径（自动生成 CSPRNG 高熵令牌并锁定 `0600`） |
| `--master-key-file <PATH>` | `RTKK_MASTER_KEY_FILE` | `<data-dir>/master.key` | 32 字节 `AES-256-GCM` 主密钥路径（`0600`），支持挂载独立凭据卷 |
| `--healthcheck [URL]` | — | `http://127.0.0.1:19912/api/v1/health` | 单次探活指定或当前监听地址健康端点（状态 `200` 退出码 `0`，否则非 `0`） |
| `-l, --log-file <PATH>` | `RTKK_LOG_FILE` | 标准错误流 | 可选结构化运行日志输出文件路径 |
| `-V, --version` | — | `CARGO_PKG_VERSION` | 打印单行版本号并退出 |

---

## 3. Park UI 前端页面路由注册表（`web/src/modules/registry.ts`）

所有导航标签严格遵守 2–5 字简练领域名词规范，侧栏按 3 组 11 项平铺，集群上下文页面联动顶栏集群切换器：

| 分组 | 路由 Key | URL 路径 | 侧栏导航名 | 鉴权要求 |
| :--- | :--- | :--- | :--- | :--- |
| 集群运维 | `clusters` | `/clusters`（`/` 别名） | `集群管理` | 已登录 |
| 集群运维 | `cluster_overview` | `/clusters/:id`（`/overview` 别名） | `概览巡检` | 已登录 |
| 集群运维 | `cluster_nodes` | `/clusters/:id/nodes`（`/nodes` 别名） | `节点拓扑` | 已登录 |
| 集群运维 | `cluster_config` | `/clusters/:id/config`（`/config` 别名） | `集群参数` | 已登录 |
| 集群运维 | `cluster_deploy` | `/clusters/:id/deploy`（`/deploy` 别名） | `部署运维` | 已登录 |
| 集群运维 | `cluster_certs` | `/clusters/:id/certs`（`/certs` 别名） | `证书与备份` | 已登录 |
| 离线资产 | `packages` | `/packages`（`/artifacts` 别名） | `安装包缓存` | 已登录 |
| 离线资产 | `images` | `/images`（`/harbor` 别名） | `容器镜像` | 已登录 |
| 平台中心 | `jobs` | `/jobs` | `任务记录` | 已登录 |
| 平台中心 | `sources` | `/sources`（`/settings`、`/stacks` 别名） | `下载源` | 已登录 |
| 平台中心 | `assets` | `/assets`（`/settings?tab=assets` 别名） | `编排脚本` | 已登录 |
| — | `job_detail` | `/jobs/:id` | —（统一任务进度、分组步骤流与实时 SSE 日志详情页） | 已登录 |
| — | `login` | `/login` | —（独立登录页） | 公开 |

---

## 4. 前后端共享枚举字面量契约

Rust `serde` 与前端 `web/src/lib/api/enums.ts` 统一使用小写 `snake_case` 或配置约定的精确字符串字面量：

| 枚举类型 | 允许字面量集合 | 说明 |
| :--- | :--- | :--- |
| `ClusterStatus` | `"draft"` \| `"configured"` \| `"running"` \| `"healthy"` \| `"degraded"` \| `"error"` | 托管集群生命周期与健康状态 |
| `JobScope` | `"cluster"` \| `"global"` | 异步任务所属作用域 |
| `PlaybookName` | `"deploy"` \| `"harden"` \| `"scale-add"` \| `"scale-remove"` \| `"renew-certs"` \| `"cleanup"` \| `"download"` | 7 份官方只读内置剧本标识 |
| `CleanupProfile` | `"rtkk"` \| `"universal"` | 集群节点深度清理档案模式 |
| `InspectionStatus` | `"healthy"` \| `"degraded"` \| `"critical"` | 12 探针巡检聚合状态 |
| `ProbeSeverity` | `"ok"` \| `"warn"` \| `"critical"` \| `"skipped"` | 单项探针分级结果 |
| `FixKind` | `"none"` \| `"harden_tags"` \| `"manual_action"` \| `"redeploy"` | 漂移项建议修复类型 |
| `ConnectorType` | `"local"` \| `"ssh"` | 节点执行连接器类型 |
| `BecomeMethod` | `"sudo"` \| `"su"` | 非 `root` 账号提权协议 |
| `HostKeyPolicy` | `"off"` \| `"accept-new"` \| `"strict"` | SSH `known_hosts` 主机公钥校验策略 |
| `CertPolicy` | `"always"` \| `"ifnotpresent"` \| `"none"` | 证书重签与复用策略 |
| `RegistryScheme` | `"auto"` \| `"https"` \| `"http"` | 镜像仓库传输协议模式 |
| `CniPlugin` | `"cilium"` \| `"custom"` \| `"none"` | 集群可插拔 CNI 网络插件选项 |
| `JobStatus` | `"queued"` \| `"running"` \| `"succeeded"` \| `"failed"` \| `"cancelled"` | Daemon 异步任务生命周期状态 |
| `JobConcurrencyClass` | `"mutating"` \| `"readonly"` | 写锁互斥分类 |
| `ExecutionEvent.kind` | `"play_started"` \| `"task_started"` \| `"task_progress"` \| `"task_finished"` \| `"artifact_progress"` \| `"log_line"` | 结构化实时执行事件判别标签 |
| `ApiErrorCode` | `"INVALID_ARGUMENT"` \| `"UNAUTHORIZED"` \| `"NOT_FOUND"` \| `"CONFLICT"` \| `"CONFLICT_ACTIVE_JOB"` \| `"TEMPLATE_RENDER_ERROR"` \| `"AUTH_RATE_LIMITED"` \| `"INTERNAL_ERROR"` \| `"UPSTREAM_UNREACHABLE"` | `/api/v1/*` 统一错误码集合 |

---

## 5. `RTKK_*` 与门禁环境变量全集

| 变量名 | 默认值 | 作用范围与语义 |
| :--- | :--- | :--- |
| `RTKK_BIND_ADDR` | `127.0.0.1:19912` | Daemon 监听地址（容器内 Compose 注入 `0.0.0.0:19912`） |
| `RTKK_DATA_DIR` | `./data` | 统一数据目录根路径（容器内单卷挂载 `/data`） |
| `RTKK_AUTH_TOKEN` | 未设置（自动生成落盘） | 显式注入 Daemon 管理令牌（至少 16 字符） |
| `RTKK_TOKEN_FILE` | `<data_dir>/admin.token` | 管理令牌持久化文件路径（强制 `0600` 权限） |
| `RTKK_MASTER_KEY_FILE` | `<data_dir>/master.key` | 32 字节 `AES-256-GCM` 主密钥路径（强制 `0600` 权限） |
| `RTKK_LOG_FILE` | 未设置（标准错误流） | 可选结构化运行日志落盘路径 |
| `RTKK_MAX_CMD_OUTPUT_BYTES` | `67108864`（64 MiB） | 单次远端/本地命令 `stdout`/`stderr` 最大内存缓冲上限 |
| `RTKK_HTTP_TIMEOUT_SECS` | `600` | `http_get_file` 任务单文件下载超时时间（秒） |
| `RTKK_EMPTY_HOSTS` | `fail` | Play 匹配目标主机为空时的策略（`fail` 或 `skip`/`warn`/`ok`） |
| `RTKK_PORT` | `19912` | `deploy/compose/config/.env` 宿主机映射端口 |
| `RTKK_VERSION` | 当前发版号（如 `1.0.0`） | `deploy/compose/config/.env` 引用的 `dex2all/rtkk` 镜像标签 |
| `WT_SLOT` | `0` | 多 `git worktree` 并发门禁槽位号（`0..4` → 端口 `19912` / `29912`～`59912`） |
| `RTKK_ACTIVE_GATES` | `step00..step09` | `scripts/gate/all.sh` 串行执行的激活门禁列表 |
| `RTKK_VPS_INVENTORY` | 未设置 | `scripts/gate/vps-cluster-e2e.sh` 指向真实 Debian 13 虚拟 VPS 集群的 Inventory 路径 |
