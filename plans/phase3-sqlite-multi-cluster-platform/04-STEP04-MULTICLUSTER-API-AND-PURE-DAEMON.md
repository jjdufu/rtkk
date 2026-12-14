# 04 · Phase 3 · Step 04（Stage 3.4 Track A）：纯 Daemon 入口（去 CLI）、多集群 REST/SSE API 与 `v0.0.7` 迁移闭环

本步骤与 [05-STEP05](./05-STEP05-PARKUI-WORKSPACES-COMPOSE-AND-GATES.md) 构成 **Stage 3.4 原子收口合流波次**的后端与契约主轨（对应需求 **R01、R03、R09**，能力 `C41`）：彻底移除 `src/cli.rs`、`src/logging/progress.rs`、`terminal_size` 及全部 7 个运维 CLI 子命令，将启动入口收敛为扁平根级参数的纯 Daemon；下线旧版单集群路由（`/api/v1/inventory*`），一次性挂载完整的平台全局端点与 `/api/v1/clusters/{cid}/*` 多集群端点（含大文件原子流式上传、`v0.0.7` `inventory.yaml` 一键导入与 Agent 全链路 `curl` 无交互闭环）。

---

## 1. 跨分队职责与文件变更矩阵（Stage 3.4 后端与契约部分）

| 负责角色 | 动作 | 文件路径 | 变更内容说明 |
| :--- | :---: | :--- | :--- |
| `orchestrator` | 删除 | [src/cli.rs](../../src/cli.rs) / [src/logging/progress.rs](../../src/logging/progress.rs) | 移除全部运维 CLI 子命令实现与终端自适应进度条渲染器 |
| `orchestrator` | 新建 / 修改 | `src/args.rs` / [src/main.rs](../../src/main.rs) / [src/lib.rs](../../src/lib.rs) | 实现扁平化纯 Daemon 启动参数解析（`--listen`、`--data-dir`、`--token-file`、`--master-key-file`、`--healthcheck`、`-l/--log-file`、`--version`） |
| `orchestrator` | 修改 | [Cargo.toml](../../Cargo.toml) / `Cargo.lock` / [docs/standards/A6-DEPENDENCY-BASELINE.md](../../docs/standards/A6-DEPENDENCY-BASELINE.md) | 移除不再使用的 `terminal_size` 依赖；更新测试目标列表（移除或迁移 `prep_and_cli_tests` 中的旧 CLI 子命令断言至纯 API/引擎测试） |
| `orchestrator` | 修改 | [src/daemon/routes/mod.rs](../../src/daemon/routes/mod.rs) | 卸载旧单集群路由，统一挂载全局路由与 `/api/v1/clusters/{cid}/*` 路由树 |
| `orchestrator` | 修改 | [docs/API_CONTRACT.md](../../docs/API_CONTRACT.md) / [docs/standards/A1-CONVENTIONS-ENUMS-ROUTES.md](../../docs/standards/A1-CONVENTIONS-ENUMS-ROUTES.md) / [docs/standards/A4-API-CONTRACT-INDEX.md](../../docs/standards/A4-API-CONTRACT-INDEX.md) / [docs/standards/A7-REQUIREMENTS-TRACEABILITY.md](../../docs/standards/A7-REQUIREMENTS-TRACEABILITY.md) | 全面切换至 `v1.0` 纯 Daemon 参数、`RTKK_DATA_DIR` / `RTKK_MASTER_KEY_FILE` 环境变量、多集群路由全表（通过 `check_routes.py` 双向强校验）及 `C35`～`C42` 追踪矩阵 |
| `squad-daemon` | 新建 | `src/daemon/routes/clusters.rs` | 多集群生命周期 CRUD、克隆（`copy_secrets` 开关）、结构化/YAML/Merge-Patch 配置读写、脱敏导出、修订历史列表与保留当前有效凭据的回滚 |
| `squad-daemon` | 新建 | `src/daemon/routes/cluster_assets.rs` | 集群托管凭据（`secrets/ssh-key` 支持 PEM + 可选 `passphrase`、`secrets/registry-ca`）与自定义清单（`manifests` 在线增删改排序） |
| `squad-daemon` | 新建 | `src/daemon/routes/inspections.rs` | 按需触发巡检（`inspections/run`）、最新/分页历史报告查询与定时巡检策略开关（`PATCH .../monitoring`） |
| `squad-daemon` | 删除 / 修改 | 删除 [src/daemon/routes/inventory.rs](../../src/daemon/routes/inventory.rs)；修改 `src/daemon/routes/{health,artifacts,jobs,templates,harbor,operations,pki}.rs` | 全局离线制品新增流式原子上传 `POST /api/v1/artifacts/upload`；模板预览、私库同步、Harbor 治理、剧本运行（`deploy`/`harden`/`scale-add`/`scale-remove`/`cleanup`）、PKI 与鉴权审计解密备份导出全部迁移至 `/api/v1/clusters/{cid}/*` |

---

## 2. 纯 Daemon 根级启动参数与环境变量契约

执行无参数 `rtkk` 直接启动 HTTP/SSE 控制面与内嵌 Park UI：

| 命令行选项 | 绑定环境变量 | 默认值 | 行为说明 |
| :--- | :--- | :--- | :--- |
| `--listen <ADDR>` | `RTKK_BIND_ADDR` | `127.0.0.1:19912` | 宿主机默认仅绑定本地回环；Compose 容器显式传 `0.0.0.0:19912` |
| `--data-dir <PATH>` | `RTKK_DATA_DIR` | `./data` | 统一承载 `rtkk.db`、`downloads/`、`known_hosts` 及默认令牌/密钥文件（自动收敛为 `0700`） |
| `--token-file <PATH>` | `RTKK_TOKEN_FILE` | `<data-dir>/admin.token` | 管理令牌持久化路径（自动生成 CSPRNG 高熵令牌并锁定 `0600`，同时兼容 `RTKK_AUTH_TOKEN` 环境变量注入） |
| `--master-key-file <PATH>` | `RTKK_MASTER_KEY_FILE` | `<data-dir>/master.key` | 32 字节 `AES-256-GCM` 主密钥路径（`0600`），支持容器挂载于独立凭据卷与数据卷物理分离 |
| `--healthcheck [URL]` | — | `http://127.0.0.1:19912/api/v1/health` | 单次探活指定或当前 `--listen` 对应的健康端点，状态 `200` 退出码 `0`，否则返回非 `0` |
| `-l, --log-file <PATH>` | `RTKK_LOG_FILE` | 标准错误流 / 按需落盘 | 结构化运行日志输出文件路径（兼容 `debian13-build.sh` 与 systemd 重定向） |
| `-V, --version` | — | `CARGO_PKG_VERSION` | 打印单行版本号并退出 |

---

## 3. `v1.0` 全量 REST / SSE 路由契约表（与 `A4` 双向严格等价）

### 3.1 平台全局与任务流端点（16 条）

| 方法 | 路由路径 | 鉴权 | 并发锁策略 | 核心行为规格 |
| :---: | :--- | :---: | :--- | :--- |
| `GET` | `/api/v1/health` | `public` | 无锁 | 返回 `{status: "ok", version, uptime_secs}` |
| `POST` | `/api/v1/auth/login` | `public` | 无锁 | 常量时间比对令牌，签发 `HttpOnly; SameSite=Strict` 会话 Cookie |
| `POST` | `/api/v1/auth/logout` | `authenticated` | 无锁 | 销毁服务端会话并清除 Cookie |
| `GET` | `/api/v1/auth/me` | `authenticated` | 无锁 | 返回认证状态、`data_dir` 与版本信息 |
| `GET` | `/api/v1/system/overview` | `authenticated` | 无锁 | 返回多集群总数、各健康态计数、活跃集群/全局任务数及共享 `downloads/` 缓存就绪摘要 |
| `GET` | `/api/v1/playbooks` | `authenticated` | 无锁 | 列出 `builtin_assets` 中 6 份官方剧本（`deploy`、`harden`、`scale-add`、`scale-remove`、`cleanup`、`download`）及适用作用域 |
| `GET` | `/api/v1/playbooks/{name}/outline` | `authenticated` | 无锁 | 从 `builtin_assets` 静态编译指定剧本，返回 Play 列表、Task 树与可用 `tags` 集合 |
| `GET` | `/api/v1/artifacts/status` | `authenticated` | 无锁 | 盘点 `<data_dir>/downloads/{bin,tar,images}` 已缓存文件、体积与镜像归档完整性 |
| `POST` | `/api/v1/artifacts/download` | `authenticated` | `GlobalArtifacts::Write` | 异步执行全局 `download` 剧本预拉取离线二进制/Chart/镜像，返回 `{job_id}` |
| `POST` | `/api/v1/artifacts/upload` | `authenticated` | `GlobalArtifacts::Write` | 流式接收离线二进制、归档包、`debian13-deps.tar.gz` 或镜像 `.tar`（支持 `?category=bin\|tar\|images&filename=...&sha256=...`），先写入 `<data_dir>/downloads/.upload-<rand>.part` 边流式计算 SHA256，校验一致后原子 `rename` 就位（设置请求体上限 `4 GiB` 流式零全量驻留内存） |
| `GET` | `/api/v1/jobs` | `authenticated` | 无锁 | 支持 `?scope=cluster\|global&cluster_id=...&status=...&cursor=...` 分页检索 SQLite `jobs` |
| `GET` | `/api/v1/jobs/{id}` | `authenticated` | 无锁 | 返回单个任务元数据与 `host_stats` |
| `GET` | `/api/v1/jobs/{id}/events` | `authenticated` | 无锁 | SSE 流：先按 `seq ASC` 回放 SQLite `job_events` 历史记录，未结束任务无缝衔接内存实时广播流 |
| `GET` | `/api/v1/jobs/{id}/logs` | `authenticated` | 无锁 | 短连接 JSON 增量轮询（`?after_seq=0&limit=200&tail=50&failed_only=false`），利用 `idx_job_events_failed` 毫秒级提取报错事件 |
| `POST` | `/api/v1/jobs/{id}/cancel` | `authenticated` | 无锁 | 触发协作式 `JobCancelHandle` 取消运行中任务 |

### 3.2 多集群作用域端点（`/api/v1/clusters/{cid}/*`，36 条）

| 分组 | 方法与路径 | 并发锁策略 | 核心行为与安全边界 |
| :--- | :--- | :--- | :--- |
| **集群生命周期** | `GET /api/v1/clusters`<br>`POST /api/v1/clusters`<br>`GET /api/v1/clusters/{cid}`<br>`PATCH /api/v1/clusters/{cid}`<br>`DELETE /api/v1/clusters/{cid}`<br>`POST /api/v1/clusters/{cid}/clone` | 读无锁；改/删持 `ClusterLock(cid)` | `POST /clusters` 支持空白创建、拓扑预设或直接传 `Content-Type: application/x-yaml` 导入 `v0.0.7` `inventory.yaml`（自动拆分非敏感拓扑入 `cluster_config_revisions`，敏感密码/`auth_basic` 加密入 `cluster_secrets`）；`DELETE` 必须先抢占空闲 `ClusterLock(cid)`（有活跃任务返回 `409`）再级联清理 12 表关联数据；`clone` 默认 `copy_secrets: false` 且绝不复制源集群 `certificates` 与 `backups` |
| **配置、修订、凭据与清单** | `GET / PUT / PATCH / DELETE .../config`<br>`GET .../config/export`<br>`GET .../config/revisions`<br>`POST .../config/rollback`<br>`POST .../config/validate`<br>`POST .../config/probe`<br>`PUT / DELETE .../secrets/ssh-key`<br>`PUT / DELETE .../secrets/registry-ca`<br>`GET .../manifests`<br>`PUT / DELETE .../manifests/{name}` | 校验/探活/读/导出无锁；其余持 `ClusterLock(cid)` | `GET .../config` 仅通过 `secret_fingerprints: HashMap<String, String>` 返回 12 位 SHA256 指纹标识凭据已配置状态，零明文/密文回显；`PUT`/`PATCH` 支持 JSON、RFC 7396 Merge Patch 与 `application/x-yaml`，自动递增 `current_revision`；`export` 输出标准脱敏 `.yaml`/`.json`（不含绑定 `master.key` 的密文）；`rollback` 生成一条 `source = 'rollback'` 新修订恢复历史拓扑与参数，**保留当前有效 `cluster_secrets` 不回退**；`secrets/ssh-key` 支持 `{private_key_pem, passphrase?}` 双字段加密入库 |
| **预览与私库/Harbor** | `POST .../templates/render`<br>`POST .../registry/{ping,pull,push}`<br>`GET .../harbor/projects`<br>`POST .../harbor/projects/sync`<br>`GET .../harbor/projects/{project}/repositories`<br>`GET / DELETE .../harbor/projects/{project}/artifacts`<br>`POST .../harbor/mirror/{plan,import}` | `pull`/`import` 持 `GlobalArtifacts::Write`；`push` 持 `ClusterLock` + `GlobalArtifacts::Read` | `templates/render` 按选定主机实时渲染 8 份内置 `.gtmpl` + `specs/images.yaml` + 当前集群已启用的 `cluster_manifests`；私库与 Harbor 客户端自动从内存注入当前集群 `registry_ca_crt` 与认证凭据 |
| **运维编排、监测与加密灾备** | `POST .../operations/run`<br>`POST .../operations/prep-hosts`<br>`GET .../jobs`<br>`POST .../inspections/run`<br>`GET .../inspections/latest`<br>`GET .../inspections`<br>`PATCH .../monitoring`<br>`GET .../pki/certificates`<br>`POST .../pki/{generate,verify}`<br>`GET .../backups`<br>`GET .../backups/archive`<br>`GET .../backups/kubeconfig` | `deploy`/`harden`/`scale-add` 持 `ClusterLock` + `GlobalArtifacts::Read`；`cleanup`/`scale-remove`/`prep-hosts`/`pki/generate` 持 `ClusterLock`；`inspections/run` 避让 `ClusterLock` | `operations/run` 仅允许执行集群级内置只读剧本（`deploy`、`harden`、`scale-add`、`scale-remove`、`cleanup`），`configured == false` 时快速返回 `400`；`PATCH .../monitoring` 强制校验 `monitor_interval_s >= 300`；`pki/certificates` 严禁查询私钥密文列；`backups/archive` 与 `backups/kubeconfig` 鉴权通过后写入 `tracing::info!` 审计事件，在内存中解密 `backups.ciphertext` 流式写出 `.tar.gz` 或首控 `admin.conf` |

---

## 4. Agent 纯 `curl` 多集群全链路操作范式（写入 `docs/API_CONTRACT.md`）

```bash
BASE="http://127.0.0.1:19912/api/v1"
AUTH="Authorization: Bearer $(tr -d '\r\n' < ./data/admin.token)"

# 1. 创建生产集群（或以 Content-Type: application/x-yaml 直接导入 v0.0.7 inventory.yaml）
CID="$(curl -fsS -X POST -H "$AUTH" -H "Content-Type: application/json" \
  -d '{"name":"prod-k8s","description":"Debian 13 HA Cluster"}' "$BASE/clusters" | jq -r '.id')"

# 2. 零落盘托管加密 SSH 私钥（含可选私钥口令）、私库自签 CA 与自定义 Cilium L2 清单
curl -fsS -X PUT -H "$AUTH" -H "Content-Type: application/json" "$BASE/clusters/${CID}/secrets/ssh-key" \
  -d "{\"private_key_pem\":$(jq -Rs . < ~/.ssh/id_ed25519),\"passphrase\":\"\"}"
curl -fsS -X PUT -H "$AUTH" -H "Content-Type: text/plain" \
  --data-binary @./harbor-ca.crt "$BASE/clusters/${CID}/secrets/registry-ca"
curl -fsS -X PUT -H "$AUTH" -H "Content-Type: application/json" \
  "$BASE/clusters/${CID}/manifests/01-l2-pool.yaml" \
  -d '{"enabled":true,"apply_order":10,"is_template":false,"content":"apiVersion: cilium.io/v2alpha1\nkind: CiliumLoadBalancerIPPool\n..."}'

# 3. 增量提交异构节点拓扑与 Master/Worker 分档 Kubelet 变量
curl -fsS -X PATCH -H "$AUTH" -H "Content-Type: application/json" "$BASE/clusters/${CID}/config" -d '{
  "vars": {"control_plane_endpoint":"192.168.26.30:6443","vip_interface":"ens18","dns_upstream":"192.168.26.1",
           "cilium_kube_proxy_replacement":true,"cilium_routing_mode":"native","cilium_auto_direct_node_routes":true,
           "registry":{"url":"192.168.26.3/rtkk","host":"192.168.26.3","username":"admin","password":"<SECRET>"}},
  "hosts": {"cp-1":"192.168.26.31","wk-1":"192.168.26.40"},
  "roles": {"kube_control_plane":["cp-1"],"kube_node":["wk-1"],"etcd":["cp-1"]},
  "role_vars": {"kube_node":{"kubelet_kube_reserved_memory":"1Gi","kubelet_eviction_hard_memory_available":"1Gi"}}
}'

# 4. 预览模板、触发部署或滚动加固、轮询结构化日志、读取 12 项健康巡检与导出 0600 kubeconfig
curl -fsS -X POST -H "$AUTH" -H "Content-Type: application/json" -d '{"templates":["all"]}' "$BASE/clusters/${CID}/templates/render"
JOB_ID="$(curl -fsS -X POST -H "$AUTH" -H "Content-Type: application/json" \
  -d '{"playbook":"harden","tags":["ntp","baseline","etcd","cni"]}' "$BASE/clusters/${CID}/operations/run" | jq -r '.job_id')"
curl -fsS -H "$AUTH" "$BASE/jobs/${JOB_ID}/logs?tail=30"
curl -fsS -H "$AUTH" "$BASE/clusters/${CID}/inspections/latest"
umask 0077 && curl -fsS -H "$AUTH" "$BASE/clusters/${CID}/backups/kubeconfig" > ~/.kube/config
```
