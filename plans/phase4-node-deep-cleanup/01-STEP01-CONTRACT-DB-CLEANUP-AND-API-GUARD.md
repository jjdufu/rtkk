# 01 · Phase 4 · Step 01：参数化清理契约、无盘拓扑/PKI 底座与锁内状态收敛

本步骤夯实深度清理与清理后重装的控制面底座（对应能力 `C43`）：在不新增 REST 路由条目的前提下（保持 62 条路由与 `check_routes.py` 双向对齐），补齐 `k8s_cluster` 拓扑组底层合成与 `./pki/*` 无盘受控桥接，实现 SQLite 精确保留 `custom/*` 证书的状态收敛事务、定时巡检防回写守卫，以及 `POST /api/v1/clusters/{cid}/operations/run` 参数白名单与标签约束。

---

## 1. 跨分队职责与文件变更矩阵

| 负责角色 | 动作 | 文件路径 | 变更内容说明 |
| :--- | :---: | :--- | :--- |
| `orchestrator` | 修改 | [docs/API_CONTRACT.md](../../docs/API_CONTRACT.md) | 增补 `POST /api/v1/clusters/{cid}/operations/run` 在 `playbook: "cleanup"` 与 `deploy(force_reinstall)` 下的 `extra_vars` 白名单字段、类型约束、`tags` 约束、`400 INVALID_ARGUMENT` 拒绝规则、全量收敛前置条件及 Agent `curl` 范式 |
| `orchestrator` | 修改 | [docs/standards/A1-CONVENTIONS-ENUMS-ROUTES.md](../../docs/standards/A1-CONVENTIONS-ENUMS-ROUTES.md) | 在前后端共享枚举字面量契约中登记 `CleanupProfile`（`"rtkk"` \| `"universal"`） |
| `orchestrator` | 修改 | [web/src/lib/api/enums.ts](../../web/src/lib/api/enums.ts) | 新增 `export type CleanupProfile = "rtkk" \| "universal";` 强类型联合枚举 |
| `squad-engine` | 修改 | [src/inventory/resolver.rs](../../src/inventory/resolver.rs) | 扁平模式在 `build_simple_role_parent_to_child_order` / `build_simple_host_vars` 之前、层级模式在 `group_hosts` 产出阶段合成 `k8s_cluster = kube_control_plane ∪ kube_node` 有序去重并集，并无条件保底空组 |
| `squad-engine` | 修改 | [src/tasks/fetch.rs](../../src/tasks/fetch.rs) / [src/tasks/copy.rs](../../src/tasks/copy.rs) / [src/tasks/mod.rs](../../src/tasks/mod.rs) | 无盘模式下将 `./pki/<ns>/<file>`（及 `pki_dir` 前缀）受控映射至 `pki://<ns>/<stem>#cert\|key` 与 `cert://<ns>/<stem>#cert\|key`（含 `kubernetes/sa.pub` 非 X.509 公钥 PEM 兜底），拒绝任何含 `..` 的越界路径；`execute_copy` 经 `src/tasks/mod.rs` 分发链获得 `host_vars` 以读取 `pki_dir` |
| `squad-engine` | 修改 | [src/db/mod.rs](../../src/db/mod.rs) / [src/db/writer.rs](../../src/db/writer.rs) | 新增 `WriteCmd::FinalizeClusterCleanup` 与 `SqliteStore::finalize_cluster_cleanup`；`exec_create_inspection` 对已停用监控集群的定时巡检不回写集群健康摘要 |
| `squad-daemon` | 修改 | [src/daemon/routes/operations.rs](../../src/daemon/routes/operations.rs) | `validate_playbook_extra_vars` 实施 `cleanup` 5 参数强类型白名单、标签约束与 `deploy(force_reinstall)` 组合校验；`execute_cluster_playbook_job` 仅在全量无 `tags` 的 `cleanup` 成功后于 `ClusterLock(cid)` 锁内调用 `finalize_cluster_cleanup` |
| `squad-daemon` | 修改 | [src/daemon/routes/pki.rs](../../src/daemon/routes/pki.rs) | `list_certificates` 仅返回 `not_after_ms > 0` 且 `cert_pem` 含 `-----BEGIN CERTIFICATE-----` 的 X.509 行，非 X.509 公钥与仅含私钥的暂存行不进入证书列表与校验入口 |

`src/daemon/jobs.rs` 锁模型保持不变：`ClusterLock(cid)` 互斥写任务，巡检单向避让写锁（`try_begin_inspect` 检查 `cluster_locks`），与 `IRON_RULES.md`、`API_CONTRACT.md` §5 及 `A4` 定义一致。

---

## 2. 无盘拓扑与 PKI 暂存路径底座（`src/inventory/` & `src/tasks/`）

### 2.1 `k8s_cluster` 组合一派生规则（`src/inventory/resolver.rs`）

无论是通过 `POST /api/v1/clusters`（`preset: "single" | "ha3"`）、WebUI 节点表单 `PUT .../config` 还是外部 YAML 导入：
- **合成时机**：扁平模式在 `resolve_simple_inventory` 解析 `roles_map` 后、计算角色父子序与合并 `role_vars` 前，将 `kube_control_plane` 与 `kube_node` 全部成员并入 `resolved_groups["k8s_cluster"]`，同时在父子序中补齐 `k8s_cluster → kube_control_plane / kube_node` 边；层级模式在 `group_hosts` 进入 `merge_host_vars` 与 `finalize_groups_map` 之前完成同等合成。由此 `role_vars.k8s_cluster` 与层级 `k8s_cluster.vars` 正常继承。
- **合成语义**：`BTreeSet` 确定性字典序去重，保留用户显式挂入 `k8s_cluster` 的额外成员；拓扑不含两个角色键时（如仅定义 `etcd`）与 `all` / `ungrouped` 一致无条件写入空列表，`hosts: k8s_cluster` 走引擎空组跳过逻辑。
- **变量注入**：`src/inventory/loader.rs` 调用的 `crate::playbook::inject_dynamic_inventory_vars`（[src/playbook/etcd.rs](../../src/playbook/etcd.rs)）将 `.groups.k8s_cluster` 注入每台节点 `host_vars`，使 `hosts: k8s_cluster` 与独立外部 `etcd` 判定表达式 `not (has .inventory_hostname .groups.k8s_cluster)` 在全产品路径一致。

### 2.2 `./pki/*` 无盘受控桥接规则（`src/tasks/fetch.rs` & `src/tasks/copy.rs`）

与既有的 `./rtkk_bak/*` → `backup://` 及 `./downloads/*` → `downloads://` 桥接对齐，当 `task_ctx.asset_store.is_some()` 时：
1. **路径识别与防逃逸**：剥离 `./pki/`、`pki/` 或当前 `host_vars.pki_dir` 前缀后，校验相对路径恰为 `<ns>/<file>` 两段，不含 `..`、空段或前导 `/`；
2. **逻辑路径与片段映射**：
   - `*-key.pem` 或 `*.key` → 去掉 `-key` / 扩展名映射为 `<ns>/<stem>#key`（例如 `etcd/apiserver-etcd-client-key.pem` → `etcd/apiserver-etcd-client#key`、`kubernetes/sa.key` → `kubernetes/sa#key`）；
   - `*.pem`、`*.crt`、`*.pub` → 去掉扩展名映射为 `<ns>/<stem>#cert`（例如 `etcd/ca.pem` → `etcd/ca#cert`、`kubernetes/sa.pub` → `kubernetes/sa#cert`）；
3. **非 X.509 公钥兼容**：`execute_fetch_to_pki_store` 处理 `#cert` 时，若 `parse_x509_metadata_pem` 失败且文本为合法 `-----BEGIN PUBLIC KEY-----` / `-----BEGIN RSA PUBLIC KEY-----` / `-----BEGIN EC PUBLIC KEY-----` PEM（如 `kubeadm` 生成的 `sa.pub`），以 `cn = lpath, issuer = "", is_ca = false, not_before_ms = 0, not_after_ms = 0` 写入 `certificates` 表；监控探针 `probe_pki_cert_expiry` 既有 `not_after_ms > 0` 守卫，PKI 列表接口按 §1 过滤。

该桥接消除 `deploy.yaml` Play 3 `fetch ./pki/etcd/*` 在无盘模式下的硬拒，作为独立提交先于本步骤其余内容合入。

---

## 3. 参数白名单与强类型校验契约（`operations.rs`）

复用 `POST /api/v1/clusters/{cid}/operations/run`，在 `validate_playbook_extra_vars` 中按剧本实施严格校验：

### 3.1 `playbook == "cleanup"` 五参数白名单与标签约束

| 参数键名 | 允许 JSON 类型 | 默认值 | 校验规则与业务语义 |
| :--- | :--- | :--- | :--- |
| `cleanup_profile` | `String`（`"rtkk"` 或 `"universal"`） | `"rtkk"` | 非字符串或非枚举值返回 `400 INVALID_ARGUMENT` |
| `wipe_backups` | `Bool` | `false` | 非布尔类型（如 `"true"`、`1`）返回 `400 INVALID_ARGUMENT`；`true` 时清理节点 `etcd_snapshot_dir` 并在全量清理成功后清空 SQLite `backups` 表该集群全部 5 类托管备份 |
| `wipe_storage_data` | `Bool` | `false` | 非布尔类型返回 `400 INVALID_ARGUMENT`；`true` 时经 `safe_rm_dir` 清理节点 `openebs_base_path`（`universal` 叠加 Longhorn / local-path / Rook 固定目录） |
| `purge_docker` | `Bool` | `false` | 非布尔类型返回 `400 INVALID_ARGUMENT`；**跨字段约束**：最终 `cleanup_profile != "universal"` 且 `purge_docker == true` 时返回 `400 INVALID_ARGUMENT` |
| `reboot_after_cleanup` | `Bool` | `false` | 非布尔类型返回 `400 INVALID_ARGUMENT`；`true` 时在 Stage 5 验收通过后通过 `systemd-run` 调度 5 秒延迟异步重启 |

- **未知字段零容忍拦截**：`extra_vars` 出现上述 5 键以外的任何键（如 `pki_dir`、`etcd_snapshot_dir`、`openebs_base_path`、`vip_interface`）时返回 `400 INVALID_ARGUMENT`。
- **规范化覆盖**：5 个键始终以规范化字符串（`"rtkk"` / `"universal"`、`"true"` / `"false"`）全部写入 `overrides`，`inventory.vars` 中同名键不参与清理决策；规范化结果同时写入 `jobs.params_json.cleanup_options` 供审计追溯。
- **标签约束**：`tags` 仅允许为空（全量清理）或精确等于 `["stage5"]`（只读洁净度验收），其余组合返回 `400 INVALID_ARGUMENT`，杜绝「节点已被局部销毁但 SQLite 未收敛」的中间态。

### 3.2 `playbook == "deploy"`（`force_reinstall`）组合约束

- `extra_vars.force_reinstall` 仅接受 JSON `Bool`，其他类型返回 `400 INVALID_ARGUMENT`；
- 请求携带非空 `tags`（如 `["check"]`、`["registry"]`、`["cni", "addons"]`）时，若 `extra_vars.force_reinstall == true`，或 `precheck_loaded.flat.host_vars` 中任一主机的 `force_reinstall` 经 `printf "%v"` 渲染为 `"true"`（来自 `inventory.vars`），直接返回 `400 INVALID_ARGUMENT`，杜绝在无锁只读预检或局部任务中混入强制重装。

---

## 4. SQLite 状态收敛事务与锁内收尾（`src/db/` & `src/daemon/`）

### 4.1 单写线程事务语义（`src/db/writer.rs`）

1. **`WriteCmd::FinalizeClusterCleanup { cluster_id, wipe_backups, reply }`**
   - 在单个 `TransactionBehavior::Immediate` 写事务内原子执行：
     1. 使用大小写敏感的 `GLOB` 精准保留用户通过 PKI 工作台签发的 `custom/*` 私库 CA 与 TLS 证书，删除 `etcd/*`、`kubernetes/*`、`cilium/*`、`pki/*` 等全部编排证书：
        ```sql
        DELETE FROM certificates
        WHERE cluster_id = ?1
          AND logical_path NOT GLOB 'custom/*';
        ```
     2. 当 `wipe_backups == true` 时执行 `DELETE FROM backups WHERE cluster_id = ?1;`
     3. 重置集群运行态与定时监控开关（保留 `configured`、`current_revision`、`cluster_secrets` 与 `cluster_manifests`）：
        ```sql
        UPDATE clusters
        SET status = CASE WHEN configured = 1 THEN 'configured' ELSE 'draft' END,
            health_score = NULL,
            last_inspected_ms = NULL,
            monitor_enabled = 0,
            updated_at_ms = ?2
        WHERE id = ?1;
        ```
   - 提交事务后，若删除行数 `> 0`，以 `let _ = conn.execute_batch("PRAGMA incremental_vacuum(64);");` 执行非致命增量真空（数据库已启用 `auto_vacuum = INCREMENTAL`），真空失败不影响收敛结果。
2. **定时巡检防回写守卫（`exec_create_inspection`）**：
   - 巡检记录照常写入 `cluster_inspections`；集群健康摘要更新语句增加条件，使停用监控后的在途定时巡检不覆盖清理复位状态：
     ```sql
     UPDATE clusters
     SET health_score = ?1,
         last_inspected_ms = ?2,
         status = CASE WHEN status = 'running' THEN status ELSE ?3 END,
         updated_at_ms = ?2
     WHERE id = ?4
       AND (?5 <> 'scheduled' OR monitor_enabled = 1);
     ```
   - `?5` 绑定 `input.trigger_source.as_str()`；`CreateInspectionInput` 结构与 `MonitorEngine::inspect_cluster` 调用点保持不变。手动巡检（`manual`）与操作后基线巡检照常回写。

### 4.2 `execute_cluster_playbook_job` 持锁时序与错误传播

`spawn_scoped_job` 在后台任务启动前获取 `ClusterLock(cid)`，`complete_job_async` 在任务闭包返回且 `finish_job` 落库后释放，闭包末尾的收敛调用全程处于锁保护期内：
- 运行 `Arc::new(engine).run_playbook(&compiled_pb).await?`；剧本任一任务失败（含主机失联、提权失败、Stage 5 / Play 2 验收输出非 `CLEAN`）直接返回 `Err(...)`，不触碰库内证书与备份；
- **仅当 `pb_name == "cleanup" && clean_tags.is_empty()`** 且 `run_playbook` 返回 `Ok(())` 时执行：
  ```rust
  store
      .finalize_cluster_cleanup(&cid, cleanup_opts.wipe_backups)
      .await
      .map_err(|e| format!("node cleanup succeeded, but SQLite state convergence failed: {e}"))?;
  ```
- `tags: ["stage5"]` 只读验收绝不调用 `finalize_cluster_cleanup`；写库异常通过 `?` 将任务置为 `JobStatus::Failed` 并写入 `jobs.error`；
- `cleanup` 不触发 `spawn_post_op_baseline_watcher` 操作后基线巡检。

---

## 5. Agent 纯 `curl` 参数化清理范式（增补至 `docs/API_CONTRACT.md`）

```bash
# 1. 标准模式全量清理（保留宿主机自有 Docker、节点快照、持久卷、用户 custom/* 证书与 SQLite backups）
JOB_ID="$(curl -fsS -X POST -H "$AUTH" -H "Content-Type: application/json" \
  -d '{"playbook":"cleanup","extra_vars":{"cleanup_profile":"rtkk"}}' \
  "$BASE/clusters/${CID}/operations/run" | jq -r '.job_id')"

# 2. 通用深度清理模式（叠加卸载外部 K3s/RKE2/dpkg/Calico/Flannel 遗留，清理快照与持久卷并延迟重启）
JOB_ID="$(curl -fsS -X POST -H "$AUTH" -H "Content-Type: application/json" \
  -d '{
    "playbook":"cleanup",
    "extra_vars":{
      "cleanup_profile":"universal",
      "wipe_backups":true,
      "wipe_storage_data":true,
      "purge_docker":false,
      "reboot_after_cleanup":true
    }
  }' "$BASE/clusters/${CID}/operations/run" | jq -r '.job_id')"

# 3. 只读洁净度验收（不改动节点与 SQLite）
JOB_ID="$(curl -fsS -X POST -H "$AUTH" -H "Content-Type: application/json" \
  -d '{"playbook":"cleanup","tags":["stage5"]}' \
  "$BASE/clusters/${CID}/operations/run" | jq -r '.job_id')"
```
