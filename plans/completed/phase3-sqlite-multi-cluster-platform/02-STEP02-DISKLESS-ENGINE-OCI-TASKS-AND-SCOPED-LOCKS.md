# 02 · Phase 3 · Step 02（Stage 3.2）：编排引擎去文件化、进程内原生 OCI 任务、内存私钥口令与双层并发锁

本步骤解除编排引擎、SSH 连接器与 Daemon 任务管理器对宿主机磁盘目录（`configs/`、`pki/`、`rtkk_bak/`、`logs/jobs/`）的路径耦合（对应需求 **R03、R06**，能力 `C37`、`C38`）：将共享 Inventory 构建逻辑从 `src/cli.rs` 下沉至 `src/inventory/`，实现基于 `AssetStore` 的无盘 Playbook 编译器与受控 URI 任务模块、进程内原生 `pull_images` / `push_images` 任务、支持内存私钥口令的 `SshConnector`，以及「每集群排他写锁 `ClusterLock(cid)` + 全局共享离线缓存读写锁 `GlobalArtifactsRwLock`」双层并发协调器。本阶段通过默认集群薄适配层兼容既有单集群路由与 CLI，合入 `main` 时 `step00` ～ `step08` 持续全绿。

---

## 1. 跨分队职责与文件变更矩阵

| 负责角色 | 动作 | 文件路径 | 变更内容说明 |
| :--- | :---: | :--- | :--- |
| `orchestrator` | 修改 | `src/cli.rs` | 移除内聚在 CLI 模块的 `load_inventory`、`load_inventory_with_overrides`、`build_target_configs_for_flat`，改为委托 `crate::inventory` 公开函数 |
| `orchestrator` | 修改 | [src/daemon/state.rs](../../../src/daemon/state.rs) / [src/daemon/mod.rs](../../../src/daemon/mod.rs) | `DaemonState` 挂载 `Arc<SqliteStore>`，启动时执行 SQLite 迁移、内置资产对账与 `known_hosts` 路径绑定 |
| `orchestrator` | 修改 | [Cargo.toml](../../../Cargo.toml) | 注册集成测试 `[[test]] name = "diskless_engine_tests"` |
| `squad-engine` | 修改 | `src/inventory/mod.rs`（及新建 `src/inventory/loader.rs`） | 承接 YAML 字符串/结构体双源 Inventory 解析、变量合并、内存 `cluster_secrets` 解密注入 `TargetConfig` 及 `.cluster_manifests` 运行时列表合成 |
| `squad-engine` | 修改 | `src/connector/mod.rs` / [src/connector/ssh.rs](../../../src/connector/ssh.rs) | `SshConfig` 新增 `private_key_passphrase: Option<String>`，透传至 `userauth_pubkey_memory` 第 4 参数；支持显式传入 `<data_dir>/known_hosts`（自动 `0600` 落盘） |
| `squad-engine` | 修改 | [src/playbook/parser.rs](../../../src/playbook/parser.rs) / [src/playbook/engine.rs](../../../src/playbook/engine.rs) | 新增 `compile_playbook_from_store(&dyn AssetStore, playbook_name)`（返回 `(Playbook, TemplateRegistry)`）；`ExecutionEngine` 新增 `asset_store` 与 `cluster_id` 上下文 |
| `squad-engine` | 修改 | [src/tasks/mod.rs](../../../src/tasks/mod.rs) / `src/tasks/{template,copy,fetch,gen_cert}.rs` | 四大文件类任务全面接入 `AssetStore` 与受控 URI 协议（`downloads://`、`cert://`、`secret://`、`manifest://`、`pki://`、`backup://`）；`gen_cert` 升级为 `(cluster_id, logical_path)` 作用域异步锁 |
| `squad-engine` | 新建 | `src/tasks/registry_sync.rs` | 新增进程内原生任务 `pull_images` 与 `push_images`，直接调用 `crate::registry` 并向当前任务 `EventSink` 实时发射 `ArtifactProgress` |
| `squad-daemon` | 修改 | [src/daemon/jobs.rs](../../../src/daemon/jobs.rs) / `src/daemon/sse.rs` | 升级为 `ClusterLock(cid)` + `GlobalArtifactsRwLock` 双层作用域锁协调器；任务元数据与事件流改写至 SQLite `jobs` + `job_events` 并集成保留期裁剪与 SSE 历史回放 |
| `squad-ops-qa` | 修改 | [configs/download.yaml](../../../configs/download.yaml) / [configs/roles/custom-manifests/tasks/main.yaml](../../../configs/roles/custom-manifests/tasks/main.yaml) | `download.yaml` 改用原生 `pull_images` 任务替代反向回调自身 CLI、`helm` 等归档解压先入同目录隐藏暂存文件再原子 `mv`、非 root 环境适配用户态 `apt` 状态目录；`custom-manifests` 支持消费 `.cluster_manifests`（`manifest://`） |
| `squad-ops-qa` | 新建 | `test/diskless_engine_tests.rs` | 验证无磁盘 `configs/`、`pki/`、`rtkk_bak/` 条件下完整编译并运行本地 Playbook、签发/复用加密证书、回收加密备份、拦截 `downloads://..` 路径逃逸及双层锁并发隔离 |

---

## 2. 无盘编排引擎与受控 URI 契约

### 2.1 `compile_playbook_from_store` 编译流程

1. 按规范化主键 `playbooks/<name>.yaml` 从 `AssetStore::get_builtin_asset` 读取剧本原文并反序列化 `Playbook`。
2. 创建当前任务专属的 `TemplateRegistry`，将 `AssetStore::list_builtin_templates()` 中全部内置 `.gtmpl` 模板一次性注册至该实例（零全局静态注册表串扰）。
3. 展开各 `Play.roles` 时，按 `roles/<role>/defaults/main.yaml` 与 `roles/<role>/tasks/main.yaml` 从 `AssetStore` 读取并传播 `role_defaults`、`role_params` 与 `role_tags`。

### 2.2 四大核心任务模块去文件化映射表

当 `ExecutionEngine` 绑定 `Some(store)` 时，任务模块严禁任意访问宿主机非受控文件系统路径：

| 任务模块 | 受控参数与 URI 语法 | 执行与安全校验语义 |
| :--- | :--- | :--- |
| **`template`** | `src: "templates/<name>.gtmpl"` 或 `src: "manifest://<name>"` | 内置模板从 `TemplateRegistry` / `builtin_assets` 读取；`manifest://<name>` 从当前集群 `cluster_manifests`（要求 `is_template == 1`）读取源码；在内存完成 `gtmpl` 求值后经 `atomic_put_bytes` 直传目标节点 |
| **`copy`** | ① 内联 `content`；② `src: "downloads://<rel>"`；③ `src: "cert://<logical_path>#cert\|key"`；④ `src: "secret://<secret_key>"`；⑤ `src: "manifest://<name>"` | `downloads://` 强制词法与规范化双重校验锁定在 `<data_dir>/downloads/` 子树内（含 `..` 或越界软链立即报错阻断）；`cert://` 与 `secret://`（如 `registry_ca_crt`）在内存中实时解密 `AES-256-GCM` 密文经 SFTP 写入目标节点（密钥强制 `0600`），宿主机磁盘零临时文件；`manifest://` 读取 `is_template == 0` 的静态清单文本下发 |
| **`fetch`** | `dest: "pki://<logical_path>#cert\|key"` 或 `dest: "backup://<category>/<rel_path>"` | `backup://` 先计算远端文件 SHA256 与 SQLite `backups.sha256` 比对，未变化直接返回 `changed: false`；有变化则经内存缓冲拉取（设置单文件上限 `16 MiB` 防大文件撑爆内存），计算 SHA256 后由 `SecretCipher` 加密写入 `backups` 表；`pki://` 解析 X.509 `cn`/`issuer`/`sans`/`not_before`/`not_after` 并加密私钥更新 `certificates` 表 |
| **`gen_cert`** | `logical_path: "etcd/ca"`（及可选 `root_logical_path: "etcd/ca"`） | 以 `(cluster_id, logical_path)` 作用域异步 `TokioMutex` 加锁；查询 `certificates` 表比对现存证书有效性与远端文件 SHA256/权限，缺失或需重签时在内存中完成 `rcgen` ECDSA P-256 签发，私钥经 `SecretCipher` 加密入库后直传远端 `out_cert`（`0644`）与 `out_key`（`0600`） |

### 2.3 进程内原生 OCI 同步任务（`pull_images` / `push_images`）与非特权离线构建

- 在 [src/tasks/mod.rs](../../../src/tasks/mod.rs) 的 `Task` 结构体新增 `pub pull_images: Option<Value>` 与 `pub push_images: Option<Value>`：
  - `pull_images`：在进程内直接渲染 `specs/images.yaml`，复用 `crate::registry::pull` 并发拉取缺失镜像至 `<data_dir>/downloads/images/`，每完成一个 Blob 分块或镜像层即向当前 `EventSink` 发送 `ExecutionEvent::ArtifactProgress`（实时写入 `job_events` 并推送到前端 SSE）；
  - `push_images`：在进程内校验本地镜像 `.tar`、幂等创建 Harbor 项目并推送至当前集群配置的私库（支持内存注入 `registry_ca_crt` 自定义根证书与凭据）。
- [configs/download.yaml](../../../configs/download.yaml) 改造：
  - 移除反向调用 `{{ .rtkk_exe }} pull-images` 的外部子进程任务，切换为原生 `pull_images` 模块；
  - 所有二进制/Chart 归档解压（如 `helm`、`cni-plugins`、`etcd`）统一解压至 `<downloads_dir>/.staging-<item>-$$` 临时目录，校验目标可执行文件非空后再 `mv -f` 原子就位；
  - Debian 13 `.deb` 离线包拉取任务检测当前 `id -u`：非 root（如容器 `uid=10001`）且宿主机无 `/var/lib/apt/lists` 缓存时，自动使用 `<downloads_dir>/.apt-state/` 用户态独立 `Dir::State::lists` 与 `Dir::Cache::archives` 参数，若容器基础镜像未带 `apt` 或处于纯断网环境且 `debian13-deps.tar.gz` 已由上传接口就位，则直接幂等跳过。

---

## 3. 内存私钥解密口令与托管 `known_hosts`

1. **`SshConfig` 扩展**：
   ```rust
   pub struct SshConfig {
       // ... 既有字段 ...
       /// Optional passphrase used to decrypt an encrypted in-memory PEM/OpenSSH private key.
       pub private_key_passphrase: Option<String>,
   }
   ```
2. **零落盘认证调用**（[src/connector/ssh.rs](../../../src/connector/ssh.rs)）：
   ```rust
   let pass = self
       .config
       .private_key_passphrase
       .as_deref()
       .filter(|s| !s.is_empty());
   session
       .userauth_pubkey_memory(username, None, pkey_content, pass)
       .await
   ```
3. **托管 `known_hosts` 隔离**：当从 Daemon / `SqliteStore` 构建 `TargetConfig` 且集群未显式覆盖 `known_hosts_path` 时，统一指向 `<data_dir>/known_hosts`（首次写入后强制 `chmod 0600`），彻底脱离容器或宿主机 `$HOME/.ssh/known_hosts`。

---

## 4. 双层作用域并发锁模型（`ClusterLock` + `GlobalArtifactsRwLock`）

重构 [src/daemon/jobs.rs](../../../src/daemon/jobs.rs)，以立即失败（HTTP `409 CONFLICT_ACTIVE_JOB`，零隐式排队阻塞）语义实现精细化并发隔离：

| 操作类型 | `ClusterLock(cid)` | `GlobalArtifactsRwLock` | 并发隔离效果 |
| :--- | :---: | :---: | :--- |
| 集群配置/凭据/Manifest 保存、回滚、`DELETE /clusters/{cid}` | **排他写锁（TryLock）** | 无 | 集群 A 保存配置或删除时，完全不阻塞集群 B 的任何操作；集群 A 有运行中任务时禁止删除集群 A |
| `prep_hosts`、`cleanup`、`scale-remove`、PKI 签发 | **排他写锁（TryLock）** | 无 | 同集群互斥，跨集群完全并行 |
| `deploy`、`harden`、`scale-add`、`registry/push` | **排他写锁（TryLock）** | **共享读锁（TryRead）** | **允许多套集群同时读取 `downloads/` 并行部署**；同时阻断部署期间对 `downloads/` 的覆写 |
| `artifacts/download`、`artifacts/upload`、`registry/pull`、`harbor/mirror/import` | 无（`scope = 'global'`） | **排他写锁（TryWrite）** | 全局制品写入/解压期间排他保护 `downloads/`；任一集群正在读取制品部署时返回 `409` 提示稍后更新缓存 |
| `inspect`（健康巡检） | **检测未占用** + `InspectRunning(cid)` 单飞 | **共享读锁（TryRead）** | 集群处于变更写锁期间：定时巡检静默跳过、手动巡检返回 `409`，杜绝将滚动重启瞬态误判为告警 |
| `templates/render`、`config/probe`、日志/证书列表、`backups/kubeconfig` | 无 | 无 | 全时刻无锁高并发只读放行 |

---

## 5. 对抗审查要点与 Stage 3.2 合流门禁

1. **路径穿越红队测试**：在 `test/diskless_engine_tests.rs` 构造 `copy: { src: "downloads://../../master.key" }`、`downloads:///etc/passwd` 及指向目录外的符号链接，断言 `AssetStore::resolve_download_path` 100% 拒绝且不泄露目标文件字节。
2. **并发锁正交矩阵单测**：在 `test/daemon_core_tests.rs` 模拟：① 集群 A 与集群 B 同时持 `ClusterLock` + `GlobalArtifactsRwLock::Read` 并行执行编排均成功；② 集群 A 部署期间触发全局 `artifacts/download`（请求 `GlobalArtifactsRwLock::Write`）立即收到 `409 CONFLICT_ACTIVE_JOB`；③ 集群 A 运行任务期间调用集群删除守卫立即收到 `409`；④ 任务完成后锁立即释放。
3. **加密私钥内存直连测试**：生成带密码保护的 OpenSSH Ed25519 私钥存入 `cluster_secrets`，断言 `build_target_configs` 解密注入 `SshConfig` 后宿主机磁盘零 `id_ssh` 文件生成。
