# Phase 3（`v1.0`）实施总纲：嵌入式 SQLite 多集群部署、滚动加固与基础设施健康监测平台（去 CLI · 零外部配置）

本目录承载 `rtkk` 从文件驱动的单集群 `CLI + Daemon` 工具（`v0.0.7`）演进为「**纯 Daemon 单二进制（默认 `:19912`）+ 嵌入式 SQLite（`WAL` + `AES-256-GCM` 信封加密）+ Park UI 多集群交付、存量滚动加固与基础设施健康监测平台（`v1.0`）**」的分阶段工程实施契约。全部演进严格受 [IRON_RULES.md](../../../IRON_RULES.md)、[MULTI_AGENT_TEAM_WORKFLOW.md](../../../docs/MULTI_AGENT_TEAM_WORKFLOW.md) 与 [QUALITY_GATES_AND_VERIFICATION.md](../../../docs/QUALITY_GATES_AND_VERIFICATION.md) 约束。

---

## 1. 产品边界与三大支柱定案

- **启动形态**：单一可执行文件 `rtkk --listen 127.0.0.1:19912 --data-dir /var/lib/rtkk`，宿主机零预置 YAML 配置文件、零落盘 Playbook 目录、零明文私钥或 CA 文件；全部多集群生命周期由内嵌 **Park UI Web 控制台** 或无状态 **`curl` + Bearer Token REST API** 闭环驱动。
- **三大核心支柱**：
  1. **多集群交付（Deploy & Scale）**：多套 Debian 13 / Kubernetes `v1.37.2` 集群独立拓扑建模、凭据/PKI/备份物理隔离、共享 `<data_dir>/downloads/` 离线制品缓存（异步读写锁保护）、一键全新部署及 Worker（`kube_node`）在线扩容（`scale-add`）与安全缩容（`scale-remove`）。
  2. **部署后优化与存量加固（Optimize & Harden）**：内置四阶段零中断带健康门滚动加固剧本（`harden`），支持按漂移标签（`tags`）增量收敛、配置修订历史 Diff 与一键回滚。
  3. **基础设施健康与漂移监测（Inspect & Monitor）**：零额外 Agent 的 12 项黄金只读探针（受控 SSH 并发 `<= 8`、单探针 `10s` 硬超时、变更写锁自动避让），输出 `0..100` 量化评分与结构化修复分类（`harden_tags` / `global_artifacts` / `manual`）。
- **明确非目标（严格排除）**：不做业务 Pod/Deployment 日常 CRUD、容器 WebShell 或业务日志查看器；不做多租户 RBAC/OIDC；不做高频时序监控库（非 Prometheus 替代品）；不做外部 `etcd` 或多控制面节点的在线弹性增删；不引入外部 PostgreSQL/MySQL/Redis，也不要求受控节点预装 Python 或 Ansible。

---

## 2. 源码交叉核验与六项关键工程修正

在将提案转化为分队可执行契约前，对照当前代码库真实实现完成独立核验，锁定以下六项防故障架构修正：

| 序号 | 耦合模块 | 提案原始假设 / 潜在陷阱 | 源码核验结论与锁定工程设计 |
| :---: | :--- | :--- | :--- |
| **1** | **分队写入锁** | 提案第 11 节将 [scripts/check-write-scope.sh](../../../scripts/check-write-scope.sh) 更新排在 Stage 3.4 | 当前 `check-write-scope.sh` 中 `squad-engine` 白名单不含 `src/db/*` 与 `src/monitor/*`；若延至 Stage 3.4 才更新，Stage 3.1 与 Stage 3.3 分队自检将直接报错阻断。**锁定修正**：在 **Step 01（Stage 3.1）** 的 `orchestrator` 契约提交中即刻将 `src/db/*` 与 `src/monitor/*` 纳入 `squad-engine` 授权目录并扩充 `--self-test` 用例 |
| **2** | **`harden` 滚动顺序** | `harden` 要求 `etcd` 按 `Follower → Follower → Leader`、控制面按 `非 VIP → VIP` 顺序执行 `serial: 1` | 核验 [src/playbook/helpers.rs](../../../src/playbook/helpers.rs) `resolve_play_hosts` 仅按静态分组列表解析主机，不对 `Play.hosts` 求值动态模板。**锁定修正**：无需改动 Playbook DSL，采用「前置探针 Play（`run_once: true` + `register` + `set_global: true` 探测 `.global.etcd_leader_ip` 与 `.global.vip_holder_host`）+ 连续两个 `serial: 1` Play（Pass 1 `when: ne ...` 先滚从节点/非 VIP 节点，Pass 2 `when: eq ...` 最后滚原主节点/VIP 节点）」，100% 复用现有引擎确定性滚动语义 |
| **3** | **内存私钥口令** | 扩展 `SshConnector` 支持加密 PEM 私钥解密口令与托管 `known_hosts` | 核验 [src/connector/ssh.rs](../../../src/connector/ssh.rs) L142 `session.userauth_pubkey_memory(username, None, pkey_content, None)` 第 4 参数原生即为 `passphrase: Option<&str>`。**锁定修正**：在 `SshConfig` 新增 `private_key_passphrase: Option<String>` 直传第 4 参数，零新增 SSH 依赖；`known_hosts` 默认路径收口至 `<data_dir>/known_hosts`（`0600`） |
| **4** | **`cluster_manifests` 桥接** | 提案 `Task::copy` 列举了内联/`downloads://`/`cert://`/`secret://` 四类源，未明确 `roles/custom-manifests` 如何消费 `cluster_manifests` 表 | 核验 [configs/roles/custom-manifests/tasks/main.yaml](../../../configs/roles/custom-manifests/tasks/main.yaml) 现通过遍历 `.custom_manifests` 磁盘路径执行 `template` 或 `copy`。**锁定修正**：统一增加第 5 类受控 URI `manifest://<name>`（同时支持 `Task::template` 读取 `is_template=1` 与 `Task::copy` 读取 `is_template=0`），集群运行时自动按 `(apply_order ASC, name ASC)` 注入启用清单列表至 `.cluster_manifests`，彻底解耦宿主机路径 |
| **5** | **PKI 锁与平滑过渡** | Stage 3.2 需在无磁盘 `pki/` 下运行数据库编排，同时保持 `step00`～`step08` 门禁持续全绿至 Stage 3.4 原子切换 | 核验 [src/tasks/gen_cert.rs](../../../src/tasks/gen_cert.rs) 现以本地 `PathBuf` 加静态 `OnceLock` 互斥锁。**锁定修正**：`ExecutionEngine` 注入可选 `asset_store: Option<Arc<dyn AssetStore>>` 与 `cluster_id: Option<String>`；当绑定 `AssetStore` 时，`gen_cert` 以 `(cluster_id, logical_path)` 内存互斥锁读写 `certificates` 表（支持显式 `logical_path` 或从 `out_cert` 确定性派生）；未绑定时在 Stage 3.2～3.3 暂保留磁盘回退以兼容旧 `step00` CLI 门禁，并于 Stage 3.4 彻底移除磁盘分支 |
| **6** | **根参数与静态守卫** | Stage 3.4 移除 CLI 子命令与 `configs/` 运行时释放后，可能冲击 `.github/scripts/release/debian13-build.sh` 与 `configs-guard.py` | 核验 [.github/scripts/release/debian13-build.sh](../../../.github/scripts/release/debian13-build.sh) 已预装 `build-essential`（可直接静态编译 `rusqlite` `bundled`）且启动命令使用 `-l <log_file>`。**锁定修正**：根级参数保留 `-l / --log-file <PATH>`；编译期源 YAML/模板继续存放于仓库 `configs/` 目录供 `include_str!` 内嵌与 [scripts/configs-guard.py](../../../scripts/configs-guard.py) 静态权限审计，仅取消运行时向 `<data_dir>/configs/` 解压 |

---

## 3. 需求与能力追踪映射（`R01` ～ `R09` → `C35` ～ `C42`）

| 提案需求 | 新增能力编号 | 领域 | 能力规格摘要 | 归属实施文档 | 终态门禁绑定 |
| :---: | :---: | :--- | :--- | :--- | :--- |
| **R02 / R05** | `C35` | G 存储底座 | 嵌入式 SQLite `WAL` 12 表架构、单写微批线程 + 读连接池、外键级联、崩溃恢复与有界保留期增量裁剪 | [01-STEP01](./01-STEP01-SQLITE-STORE-CRYPTO-AND-ASSET-SEED.md) | `test/db_store_tests.rs` · `step09` `"sqlite-wal-and-encrypted-at-rest"` |
| **R02 / R05** | `C36` | C 安全与种子 | `master.key`（`0600` / 可独立挂载）随机 12B Nonce `AES-256-GCM` 信封加密器与编译期内嵌资产按 `asset_path` 启动事务对账 | [01-STEP01](./01-STEP01-SQLITE-STORE-CRYPTO-AND-ASSET-SEED.md) | `test/db_store_tests.rs` · `step09` `"builtin-assets-reconcile"` |
| **R06** | `C37` | B/D 引擎去文件化 | `AssetStore` 无盘 Playbook 编译、`downloads://`/`cert://`/`secret://`/`manifest://` 受控源、进程内原生 `pull_images`/`push_images` 与内存加密私钥 SSH 免落盘 | [02-STEP02](./02-STEP02-DISKLESS-ENGINE-OCI-TASKS-AND-SCOPED-LOCKS.md) | `test/diskless_engine_tests.rs` · `step05` / `step06` |
| **R03** | `C38` | G 并发锁与事件 | `ClusterLock(cid)` 单集群排他写锁 + `GlobalArtifactsRwLock` 共享缓存读写分离锁 + SQLite 任务事件回放与实时 SSE | [02-STEP02](./02-STEP02-DISKLESS-ENGINE-OCI-TASKS-AND-SCOPED-LOCKS.md) | `test/daemon_core_tests.rs` · `step09` `"multicluster-lock-isolation"` |
| **R07** | `C39` | E 生命周期编排 | 存量集群四阶段零中断滚动加固（`harden.yaml`：前置快照、`etcd` 逐台健康门、`kube-vip`/`apiserver` 滚动修补、`cordon/always uncordon`）及 Worker 在线扩缩容（`scale-add`/`scale-remove`） | [03-STEP03](./03-STEP03-ROLLING-HARDEN-WORKER-SCALE-AND-MONITOR.md) | `test/harden_and_scale_tests.rs` · `step09` `"harden-and-scale-playbooks"` |
| **R08** | `C40` | J 监测与漂移 | 12 项黄金基础设施只读探针（并发 `<= 8`、`10s` 超时）、写锁避让定时调度器、`0..100` 健康评分与 `fix_kind` 修复标签映射 | [03-STEP03](./03-STEP03-ROLLING-HARDEN-WORKER-SCALE-AND-MONITOR.md) | `test/monitor_tests.rs` · `step09` `"cluster-inspect-and-lock-avoidance"` |
| **R01 / R03 / R09** | `C41` | G/C 纯 Daemon 与多集群 API | 移除全部 CLI 子命令收敛为纯 Daemon 根参数；全量切换 `/api/v1/clusters/{cid}/*`、流式制品上传、修订 Diff/回滚、加密灾备导出、`v0.0.7` YAML 一键导入与 Agent 纯 `curl` 闭环 | [04-STEP04](./04-STEP04-MULTICLUSTER-API-AND-PURE-DAEMON.md) | `step00`～`step09`（`step09` `"v007-yaml-import-and-agent-curl"`） |
| **R04** | `C42` | H/I Park UI 多集群工作台 | 顶栏集群切换器 + 6 大零文件全托管工作区（总览 12 探针雷达、私钥/CA/Manifest/角色分档配置台、模板预览、共享制品上传、部署/加固/扩缩容、证书倒计时与备份）及单卷 `/data` 容器门禁收口 | [05-STEP05](./05-STEP05-PARKUI-WORKSPACES-COMPOSE-AND-GATES.md) | `step07` `"playwright-parkui-offline-e2e"` · `step07` `"compose-lifecycle-19912"` |

---

## 4. 四阶段门禁自洽推进路线与多代理 Worktree 编排

严格遵守铁律五（**每次合入 `main` 分支必须保持 `bash scripts/gate/all.sh` 100% 全绿并输出 `ALL GATES PASS`**），按「建库加密 → 引擎脱盘 → 扩充剧本与监测 → 原子切换多集群接口/UI/纯 Daemon 与门禁」分 4 个合流波次推进：

| 合流波次 | 方案文档 | 参与分队与 `WT_SLOT` | 合入 `main` 时的门禁自洽策略 |
| :--- | :--- | :--- | :--- |
| **Stage 3.1（L1）** | [01-STEP01-SQLITE-STORE-CRYPTO-AND-ASSET-SEED.md](./01-STEP01-SQLITE-STORE-CRYPTO-AND-ASSET-SEED.md) | `orchestrator`（契约/依赖/写锁）→ `squad-engine`（`WT_SLOT=1`：`src/db/`）+ `squad-ops-qa`（`WT_SLOT=2`：`test/db_store_tests.rs`） | 先登记 `A6` 准入 `rusqlite(bundled)` 与 `aes-gcm`；落地 12 表 SQLite 底座、信封加密与 25 份资产启动对账；暂不改动现行 `Workspace` 与路由，既有 `step00`～`step08` 零破坏全绿 |
| **Stage 3.2（L2）** | [02-STEP02-DISKLESS-ENGINE-OCI-TASKS-AND-SCOPED-LOCKS.md](./02-STEP02-DISKLESS-ENGINE-OCI-TASKS-AND-SCOPED-LOCKS.md) | `orchestrator` → `squad-engine`（`WT_SLOT=1`：引擎/任务/SSH/原生 OCI）+ `squad-daemon`（`WT_SLOT=2`：双层锁与 SQLite `JobManager`）+ `squad-ops-qa`（`WT_SLOT=3`） | 引擎、原生 `pull_images`/`push_images`、内存私钥口令与双层读写锁全面对接 `SqliteStore`；旧单集群路由与 CLI 通过默认集群薄适配层桥接，既有 `step00`～`step08` 持续全绿 |
| **Stage 3.3（L3）** | [03-STEP03-ROLLING-HARDEN-WORKER-SCALE-AND-MONITOR.md](./03-STEP03-ROLLING-HARDEN-WORKER-SCALE-AND-MONITOR.md) | `orchestrator` → `squad-engine`（`WT_SLOT=1`：`src/monitor/` 与内置资产表扩展）+ `squad-ops-qa`（`WT_SLOT=2`：`harden`/`scale-*` 剧本与探针单测） | 新增 `harden.yaml`、`scale-add.yaml`、`scale-remove.yaml`（内置资产升至 28 份）与 `src/monitor/` 12 项只读探针调度器；既有 `step00`～`step08` 与新增剧本/监测单测全部通过 |
| **Stage 3.4（L4 原子收口）** | [04-STEP04-MULTICLUSTER-API-AND-PURE-DAEMON.md](./04-STEP04-MULTICLUSTER-API-AND-PURE-DAEMON.md)<br>[05-STEP05-PARKUI-WORKSPACES-COMPOSE-AND-GATES.md](./05-STEP05-PARKUI-WORKSPACES-COMPOSE-AND-GATES.md) | `orchestrator`（契约/去 CLI/`A1`/`A4`/`A6`/`A7`/守卫）→ `squad-daemon`（`WT_SLOT=1`：`/api/v1/clusters/{cid}/*`）+ `squad-web`（`WT_SLOT=2`：集群切换器与 6 工作区）+ `squad-ops-qa`（`WT_SLOT=3`：Compose/`step00`～`step09`/Playwright） | 在分队 Worktree 并行完成后**同一批次合流 `main`**：移除旧单集群路由与 `src/cli.rs`、`terminal_size`，启用纯 Daemon 入口、多集群 API、6 大 Park UI 工作区与升级后的 `step00`～`step09` 全量门禁，输出 `ALL GATES PASS` |

```mermaid
flowchart TD
    S31C["Stage 3.1 契约 (orchestrator)\nA6 准入 rusqlite + aes-gcm · check-write-scope 开放 src/db 与 src/monitor"] --> S31E["Stage 3.1 实现 (WT_SLOT=1..2)\nsquad-engine: src/db 12表+加密+种子\nsquad-ops-qa: db_store_tests"]
    S31E --> M1["合入 main #1\n(G1/G2 + step00..step08 PASS)"]
    M1 --> S32["Stage 3.2 实现 (WT_SLOT=1..3)\nsquad-engine: AssetStore 编译 · 无盘 Task · 原生 OCI · SSH 口令\nsquad-daemon: ClusterLock + GlobalArtifactsRwLock + SQLite JobManager"]
    S32 --> M2["合入 main #2\n(G1/G2 + 无盘编排单测 + step00..step08 PASS)"]
    M2 --> S33["Stage 3.3 实现 (WT_SLOT=1..2)\nsquad-ops-qa: harden / scale-add / scale-remove 剧本\nsquad-engine: src/monitor 12 探针 + 写锁避让调度"]
    S33 --> M3["合入 main #3\n(G1/G2 + 滚动加固/监测单测 + step00..step08 PASS)"]
    M3 --> S34A["Stage 3.4a (WT_SLOT=1 · Step 04)\nsquad-daemon: /api/v1/clusters/{cid}/* 全量路由 + 制品流式上传"]
    M3 --> S34B["Stage 3.4b (WT_SLOT=2 · Step 05)\nsquad-web: 集群切换器 + 6 大零文件托管工作区"]
    M3 --> S34C["Stage 3.4c (WT_SLOT=3 · Step 05)\nsquad-ops-qa: Dockerfile/Compose /data · step00..step09 · Playwright E2E"]
    S34A & S34B & S34C --> M4["Stage 3.4 原子收口合入 main #4 (orchestrator)\n移除 src/cli.rs 与旧路由 · 更新 A1/A4/A6/A7 与静态守卫 -> ALL GATES PASS (v1.0)"]
```

---

## 5. 全局零豁免架构红线

1. **全量敏感数据随机 Nonce 信封加密**：`cluster_secrets`、`certificates.key_ciphertext` 与 `backups.ciphertext` 强制使用每次 CSPRNG 随机生成 12 字节 Nonce 的 `AES-256-GCM` 加密落库，严禁明文降级列或固定 Nonce；`<data_dir>` 强制 `0700`，`rtkk.db` / `admin.token` / `master.key` / `known_hosts` 强制 `0600`，支持 `RTKK_MASTER_KEY_FILE` 独立凭据卷挂载。
2. **官方编排资产只读内嵌**：所有 Playbook、Role 与系统 `.gtmpl` 模板由二进制内嵌并在启动时按 `(asset_path, content_sha256)` 事务自动对账更新，不开放任意自定义 Playbook 远程 root 命令注入入口；集群扩展严格收敛至 `cluster_manifests`。
3. **单一正交多集群 API 边界**：Stage 3.4 一步到位切换至 `/api/v1/clusters/{cid}/*` 与全局平台端点，不保留 `/api/v1/inventory` 双轨转发；通过 `POST /api/v1/clusters`（支持 `application/x-yaml`）原生一键导入 `v0.0.7` `inventory.yaml` 并复用既有 `<data_dir>/downloads/` 离线缓存。
4. **Rust 严格静态契约**：SQLite 行列读取与时间戳/字节数转换全面遵守 `unsafe_code = "forbid"`、`as_conversions = "deny"`、`indexing_slicing = "deny"`、`unwrap_used = "deny"`，统一采用 `i64::try_from` / `u64::try_from` 与结构化 `RtkkError` 传播。
