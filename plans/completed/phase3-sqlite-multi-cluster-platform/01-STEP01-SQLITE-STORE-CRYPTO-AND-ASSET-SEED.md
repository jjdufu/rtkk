# 01 · Phase 3 · Step 01（Stage 3.1）：依赖准入、SQLite 12 表存储底座、信封加密与内置资产对账

本步骤构建 `v1.0` 平台的数据持久化与密码学安全地基（对应需求 **R02、R05**，能力 `C35`、`C36`）：完成 `rusqlite`（`bundled`）与 `aes-gcm` 许可证准入登记，开放多代理分队 `src/db/*` 与 `src/monitor/*` 写入白名单，交付单写微批线程 + 只读连接池的 `SqliteStore`、12 张核心表迁移、`AES-256-GCM` `SecretCipher`、`AssetStore` 抽象接口及编译期内置资产启动事务对账。本阶段保持现行 CLI 与单集群路由不变，合入 `main` 时既有 `step00` ～ `step08` 零改动全绿。

---

## 1. 跨分队职责与文件变更矩阵

| 负责角色 | 动作 | 文件路径 | 变更内容说明 |
| :--- | :---: | :--- | :--- |
| `orchestrator` | 修改 | [docs/standards/A6-DEPENDENCY-BASELINE.md](../../../docs/standards/A6-DEPENDENCY-BASELINE.md) | 增设「Phase 3（`v1.0`）新增依赖基线」小节，登记 `rusqlite`（`0.34`，`features = ["bundled"]`，`MIT`）与 `aes-gcm`（`0.10`，默认最小集，`MIT OR Apache-2.0`）准入理由与许可证核验结论 |
| `orchestrator` | 修改 | [Cargo.toml](../../../Cargo.toml) / `Cargo.lock` | 引入 `rusqlite`（`default-features = false, features = ["bundled"]`）与 `aes-gcm`；注册 `[[test]] name = "db_store_tests"` |
| `orchestrator` | 修改 | [docs/MULTI_AGENT_TEAM_WORKFLOW.md](../../../docs/MULTI_AGENT_TEAM_WORKFLOW.md) | 在 `squad-engine` 独占写入路径白名单增补 `src/db/` 与 `src/monitor/` |
| `orchestrator` | 修改 | [scripts/check-write-scope.sh](../../../scripts/check-write-scope.sh) | `squad-engine` 分支增补 `src/db/*|src/monitor/*`，并在 `run_self_test` 增加对应正反例自检 |
| `orchestrator` | 修改 | [src/error.rs](../../../src/error.rs) / [src/lib.rs](../../../src/lib.rs) | `RtkkError` 新增结构化 `Storage(String)` 与 `Crypto(String)` 变体；导出 `pub mod db;` |
| `squad-engine` | 新建 | `src/db/mod.rs` | `DataDirLayout`（`<data_dir>` `0700`、`rtkk.db` / `admin.token` / `master.key` / `known_hosts` `0600` 强校验）、`SqliteStore` 门面与 `AssetStore` Trait 定义 |
| `squad-engine` | 新建 | `src/db/schema.rs` | 连接级 `PRAGMA` 初始化器、12 张核心表与索引幂等迁移执行器、启动崩溃任务状态恢复 |
| `squad-engine` | 新建 | `src/db/cipher.rs` | `SecretCipher`：32 字节主密钥自举/独立路径加载（`0600`）、CSPRNG 12B 随机 Nonce `AES-256-GCM` 加解密、明文 SHA256 前 12 位指纹计算 |
| `squad-engine` | 新建 | `src/db/writer.rs` | 专用系统单写线程、`mpsc` 有界命令队列、`job_events` `50ms` / 32 条微批事务提交、每集群历史保留期自动裁剪与 `incremental_vacuum` |
| `squad-engine` | 新建 | `src/db/reader.rs` | 有界只读连接池 + `tokio::task::spawn_blocking` 异步查询执行器（绝不阻塞 Tokio 工作线程） |
| `squad-engine` | 新建 | `src/db/assets.rs` | 编译期内嵌官方编排资产清单（规范化 `asset_path` 映射）与进程启动单事务 SHA256 对账清理 |
| `squad-engine` | 新建 | `src/db/models.rs` | 多集群、配置修订、脱敏凭据指纹、Manifest、任务、事件、证书元数据、备份元数据与巡检报告强类型记录结构 |
| `squad-ops-qa` | 新建 | `test/db_store_tests.rs` | 覆盖 12 表外键级联删除、并发读写无锁死、随机 Nonce 密文不可预测性、主密钥不匹配拒绝启动、内置资产升级自动覆盖与废弃清理、事件微批幂等落库与保留期裁剪 |

---

## 2. 数据目录权限模型与信封加密规格

### 2.1 `<data_dir>` 目录布局与权限自举（`DataDirLayout`）

```text
<data_dir>/                   (强制 0700)
├── rtkk.db                   (SQLite 主文件, 强制 0600)
├── rtkk.db-wal / rtkk.db-shm (WAL 运行态文件, 继承 0700 父目录隔离)
├── admin.token               (管理访问令牌, 强制 0600; 可由 --token-file 覆盖路径)
├── master.key                (32 字节原始随机主密钥, 强制 0600; 可由 --master-key-file / RTKK_MASTER_KEY_FILE 指向独立凭据卷)
├── known_hosts               (托管 OpenSSH 主机公钥指纹库, 强制 0600)
└── downloads/                (多集群共享大体积离线缓存目录, 0755)
    ├── bin/
    ├── tar/
    └── images/
```

- **权限收敛与校验**：`DataDirLayout::ensure_initialized()` 在 Unix 下显式将 `<data_dir>` 设为 `0o700`，将 `rtkk.db`、`admin.token`、`master.key`、`known_hosts` 设为 `0o600`；当外部传入已存在的 `--master-key-file` 长度非 32 字节（或 Base64/Hex 解码后非 32 字节）时，立即返回 `RtkkError::Crypto` 拒绝启动，杜绝弱密钥静默降级。

### 2.2 `SecretCipher`（`AES-256-GCM` 随机 Nonce 信封加密）

- **加密原语**：采用纯 Rust `aes-gcm` crate 的 `Aes256Gcm`：
  - 每次调用 `encrypt(plaintext: &[u8])` 时，通过 `rand::rngs::OsRng`（或 CSPRNG `thread_rng`）生成全新 12 字节 `nonce`；
  - 输出 `EncryptedPayload { ciphertext: Vec<u8>, nonce: [u8; 12], fingerprint: String }`，其中 `fingerprint` 为 `SHA256(plaintext)` 十六进制字符串前 12 位（非空凭据变更比对与前端「已托管」状态展示仅消费 `fingerprint`）；
  - **密钥校验哨兵**：首次初始化数据库时，在 `system_settings` 写入一条 `key = 'cipher_canary'` 的加密校验块；后续每次进程启动先用当前 `master.key` 解密该哨兵，若密钥错误则在接收任何业务请求前快速失败报错。
- **全量加密覆盖列**：
  1. `cluster_secrets.ciphertext`（SSH 私钥、SSH 私钥口令、SSH 登录密码、提权密码、私库密码、`auth_basic`、私库自签 `ca.crt`、上游源站凭据、单机覆盖密码）；
  2. `certificates.key_ciphertext`（所有 CA 与叶证书私钥；列表与详情查询 SQL 严禁 `SELECT key_ciphertext`）；
  3. `backups.ciphertext`（从受控节点回收的 `admin.conf`、节点 PKI、systemd 单元与核心配置原文）。

---

## 3. SQLite 连接拓扑、微批写队列与 12 表完整 Schema

### 3.1 异步读写隔离与连接级 `PRAGMA`

1. **数据库创建期一次性 `PRAGMA`**：
   ```sql
   PRAGMA auto_vacuum = INCREMENTAL;
   PRAGMA journal_mode = WAL;
   ```
2. **每条连接打开时强制执行**（含唯一写连接与只读连接池内的全部连接）：
   ```sql
   PRAGMA foreign_keys = ON;
   PRAGMA busy_timeout = 5000;
   PRAGMA synchronous = NORMAL;
   ```
   只读池连接额外启用 `OpenFlags::SQLITE_OPEN_READ_ONLY`（或 `PRAGMA query_only = ON;`），从驱动层禁止读线程意外写库。
3. **专用单写线程与 `job_events` 微批提交**：
   - `DbWriter` 独占唯一读写 `rusqlite::Connection`，运行在独立 `std::thread::Builder::new().name("rtkk-db-writer")` 线程中，通过 `tokio::sync::mpsc::Sender<WriteCmd>` 接收异步写指令并通过 `oneshot::Sender` 回传结果；
   - 高频任务事件流 `AppendJobEvents` 采用 **微批合并事务**：当队列存在待写事件时，单次事务最多聚合 `32` 条或等待上限 `50ms` 批量 `INSERT OR IGNORE INTO job_events ...`（调用方在入队前按任务原子递增分配 `seq: i64`，保障重试幂等与 SSE 严格保序）；
   - 配置变更、凭据更新、证书签发与任务状态切换等低频控制面写操作立即在独立 `IMMEDIATE` 事务内提交并唤醒调用方。
4. **有界存储生命周期裁剪**：
   - 每个任务进入终态（`succeeded` / `failed` / `cancelled`）或新增巡检报告落库后，写线程异步触发按集群裁剪：每集群默认保留最近 `100` 条 `jobs`（级联删除超额旧任务的 `job_events`）与最近 `500` 条 `cluster_inspections`（阈值可通过 `system_settings` 覆盖），随后按需执行 `PRAGMA incremental_vacuum(64);` 渐进释放空闲页，无需阻塞式全库 `VACUUM`。

### 3.2 12 张核心表迁移 DDL（`migration 0001_init_v1_platform`）

严格采用无 `as` 强转兼容的整数毫秒时间戳（`i64`）与强 `CHECK` 约束：

1. `schema_migrations(version PRIMARY KEY, name, applied_at_ms)`
2. `system_settings(key PRIMARY KEY, value_json, updated_at_ms)`
3. `clusters(id PRIMARY KEY, name UNIQUE, description, status CHECK IN ('draft','configured','running','healthy','degraded','error'), configured CHECK IN (0,1), current_revision, health_score CHECK NULL OR 0..100, last_inspected_ms, monitor_enabled CHECK IN (0,1), monitor_interval_s CHECK >= 300, created_at_ms, updated_at_ms)`
4. `cluster_config_revisions(id PRIMARY KEY AUTOINCREMENT, cluster_id REFERENCES clusters(id) ON DELETE CASCADE, revision, vars_json, hosts_json, roles_json, role_vars_json, change_note, source CHECK IN ('webui','api_put','api_patch','yaml_import','clone','rollback','scale'), created_at_ms, UNIQUE(cluster_id, revision))` + `idx_cluster_revisions_lookup(cluster_id, revision DESC)`
5. `cluster_secrets(cluster_id REFERENCES clusters(id) ON DELETE CASCADE, secret_key, ciphertext BLOB, nonce BLOB CHECK length(nonce)=12, enc_alg DEFAULT 'aes-256-gcm', fingerprint, updated_at_ms, PRIMARY KEY(cluster_id, secret_key))`
6. `builtin_assets(asset_path PRIMARY KEY, kind CHECK IN ('playbook','role_tasks','role_defaults','template','images_spec','skeleton'), logical_name, format CHECK IN ('yaml','gtmpl'), builtin_version, content, content_sha256, updated_at_ms, UNIQUE(kind, logical_name))`
7. `cluster_manifests(id PRIMARY KEY AUTOINCREMENT, cluster_id REFERENCES clusters(id) ON DELETE CASCADE, name, enabled CHECK IN (0,1), apply_order, is_template CHECK IN (0,1), content, content_sha256, updated_at_ms, UNIQUE(cluster_id, name))` + `idx_cluster_manifests_order(cluster_id, enabled, apply_order, name)`
8. `jobs(id PRIMARY KEY, scope CHECK IN ('cluster','global'), cluster_id REFERENCES clusters(id) ON DELETE CASCADE, kind, title, concurrency_class CHECK IN ('mutating','readonly'), status CHECK IN ('running','succeeded','failed','cancelled'), params_json, host_stats_json, error, created_at_ms, started_at_ms, finished_at_ms, CHECK ((scope='global' AND cluster_id IS NULL) OR (scope='cluster' AND cluster_id IS NOT NULL)))` + `idx_jobs_cluster_created` / `idx_jobs_global_created` / `idx_jobs_status`
9. `job_events(job_id REFERENCES jobs(id) ON DELETE CASCADE, seq, ts_ms, event_kind, host, failed CHECK IN (0,1), payload_json, PRIMARY KEY(job_id, seq))` + `idx_job_events_failed`
10. `certificates(id PRIMARY KEY AUTOINCREMENT, cluster_id REFERENCES clusters(id) ON DELETE CASCADE, logical_path, cn, issuer, is_ca CHECK IN (0,1), sans_json, not_before_ms, not_after_ms, cert_pem, cert_sha256, key_ciphertext BLOB, key_nonce BLOB CHECK (key_ciphertext IS NULL OR length(key_nonce)=12), key_sha256, created_at_ms, updated_at_ms)` + 双部分唯一索引 `idx_certificates_cluster_path`（`WHERE cluster_id IS NOT NULL`）与 `idx_certificates_global_path`（`WHERE cluster_id IS NULL`）
11. `backups(id PRIMARY KEY AUTOINCREMENT, cluster_id REFERENCES clusters(id) ON DELETE CASCADE, node_ip, category CHECK IN ('kubeconfig','pki','systemd','containerd','manifest'), rel_path, ciphertext BLOB, nonce BLOB CHECK length(nonce)=12, size_bytes, sha256, collected_at_ms, UNIQUE(cluster_id, rel_path))`
12. `cluster_inspections(id PRIMARY KEY AUTOINCREMENT, cluster_id REFERENCES clusters(id) ON DELETE CASCADE, trigger_source CHECK IN ('manual','scheduled','post_deploy','post_harden'), status CHECK IN ('healthy','warn','critical','unreachable'), score CHECK 0..100, summary_json, findings_json, duration_ms, created_at_ms)` + `idx_inspections_cluster_time(cluster_id, created_at_ms DESC)`

---

## 4. `AssetStore` 抽象接口与内置资产启动对账

### 4.1 规范化 `asset_path` 映射规则

将当前 [src/workspace.rs](../../../src/workspace.rs) 内嵌的 25 份资产（Stage 3.3 扩充至 28 份）统一映射至 `builtin_assets` 表，彻底消除不同目录下同名 `main.yaml` 冲突：

| 仓库源路径 | `asset_path`（主键） | `kind` | `logical_name` | `format` |
| :--- | :--- | :--- | :--- | :--- |
| `configs/deploy.yaml` | `playbooks/deploy.yaml` | `playbook` | `deploy` | `yaml` |
| `configs/cleanup.yaml` | `playbooks/cleanup.yaml` | `playbook` | `cleanup` | `yaml` |
| `configs/download.yaml` | `playbooks/download.yaml` | `playbook` | `download` | `yaml` |
| `configs/roles/<role>/defaults/main.yaml` | `roles/<role>/defaults/main.yaml` | `role_defaults` | `<role>` | `yaml` |
| `configs/roles/<role>/tasks/main.yaml` | `roles/<role>/tasks/main.yaml` | `role_tasks` | `<role>` | `yaml` |
| `configs/templates/<name>.gtmpl` | `templates/<name>.gtmpl` | `template` | `<name>.gtmpl` | `gtmpl` |
| `configs/images.yaml` | `specs/images.yaml` | `images_spec` | `images.yaml` | `gtmpl` |
| `configs/inventory.yaml` | `skeletons/inventory.yaml` | `skeleton` | `inventory.yaml` | `yaml` |

- **单事务对账与陈旧清理**：`SqliteStore::open()` 完成 Schema 迁移后，在单个写事务中：① 比对编译期资产列表与库内 `content_sha256` / `builtin_version`，不一致或缺失即 `INSERT ... ON CONFLICT(asset_path) DO UPDATE`；② 删除库内不存在于当前二进制编译清单中的废弃 `asset_path`；③ 将所有遗留的 `jobs.status = 'running'` 收敛为 `status = 'failed', error = 'daemon_restarted_during_execution', finished_at_ms = now`。

### 4.2 `AssetStore` 核心 Trait 契约

在 `src/db/mod.rs` 定义供 Stage 3.2 编排引擎与任务模块消费的异步接口（`Send + Sync`）：
- 只读编排资产：`get_builtin_asset(asset_path)`、`list_builtin_templates()`；
- 集群自定义清单与秘密读取：`get_cluster_manifest(cluster_id, name)`、`list_enabled_cluster_manifests(cluster_id)`、`decrypt_cluster_secret(cluster_id, secret_key)`；
- PKI 读写：`get_certificate_pair(cluster_id: Option<&str>, logical_path)`、`upsert_certificate_pair(...)`；
- 灾备快照读写：`get_backup_sha256(cluster_id, rel_path)`、`upsert_encrypted_backup(cluster_id, node_ip, category, rel_path, plaintext_bytes)`；
- 共享离线缓存路径锁定：`resolve_download_path(rel_path)`（规范化校验防止 `..` 路径逃逸出 `<data_dir>/downloads/`）。

---

## 5. 对抗审查要点与 Stage 3.1 合流门禁

1. **零明文落盘对抗断言**：`test/db_store_tests.rs` 写入含特征标记串（如 `"SECRET_MARKER_SSH_KEY_9912"`）的 `cluster_secrets`、`certificates` 私钥与 `backups` 记录，执行 `PRAGMA wal_checkpoint(FULL)` 后直接以原始字节流扫描 `rtkk.db` 文件，断言特征明文出现次数严格等于 `0`。
2. **外键级联完整性断言**：为集群 `cls_a` 创建修订、凭据、Manifest、证书、备份、任务、事件与巡检记录，同时为 `cls_b` 创建对照数据；删除 `cls_a` 后断言 8 张子表中 `cls_a` 关联行全部清零且 `cls_b` 与全局 `cluster_id IS NULL` 记录毫发无损。
3. **Rust 严格 Lint 零豁免**：所有 `usize` / `u64` 与 SQLite `i64` 转换均通过 `i64::try_from(...)` / `u64::try_from(...)` 显式映射为 `RtkkError::Storage`，零 `as` 强转、零 `unwrap()`、`cargo clippy` / `cargo doc` 与 `bash scripts/gate/all.sh`（`step00`～`step08`）100% 通过。
