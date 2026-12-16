# Daemon HTTP REST 与 SSE 实时事件流接口总契约

本文档定义 `rtkk` 纯 Daemon（默认监听 `127.0.0.1:19912`）的传输约定、高熵令牌会话鉴权、嵌入式 SQLite 加密凭据托管、双层作用域锁、统一错误响应体、SQLite SSE 断点回放及 Agent 纯 `curl` 多集群自动化规范。完整 72 条路由清单以 [A4-API-CONTRACT-INDEX.md](./standards/A4-API-CONTRACT-INDEX.md) 为准。

---

## 1. 监听端点、路由命名空间与静态回退边界

| 请求路径前缀 | 响应行为 |
| :--- | :--- |
| `/api/v1/*` | 结构化 JSON API、二进制流或 `text/event-stream` SSE 端点；所有响应携带 `X-Request-Id: req_<hex>` 追踪头 |
| `POST /api/v1/artifacts/upload` | 流式大文件上传端点（请求体上限 `4 GiB`，支持 `category=bin\|tar\|debs\|images` 与 `arch`/`component`/`version`/`tag` 落盘至 `downloads/v2/<arch>/...`，边写入 `.upload-*.part` 边计算 SHA256 且对 `images` 校验 tar 完整性后原子 `rename`） |
| 其余 `/api/v1/*` | 请求体上限 `16 MiB` |
| `/api/*`（未匹配路由） | 强制返回 HTTP `404 Not Found` 结构化 JSON 错误体，严禁回退为 HTML 页面 |
| `/assets/*`、`/favicon.svg` | 内嵌前端编译静态产物，协商 `Accept-Encoding: gzip` 并返回强校验 `ETag: "<sha256>"` 与 `Cache-Control: public, max-age=31536000, immutable`（命中 `If-None-Match` 返回 `304 Not Modified`） |
| 其余非 `/api/*` 的 `GET` / `HEAD` 请求 | 回退返回内嵌 SPA 入口 `index.html`（`Cache-Control: no-cache`），支撑前端路由（`/overview`、`/studio`、`/templates`、`/artifacts`、`/operations`、`/pki`、`/login`）直接刷新 |

---

## 2. 访问令牌初始化与双通道会话鉴权

### 2.1 高熵管理令牌与主密钥引导

`rtkk` 启动时自动收敛 `<data_dir>` 目录权限为 `0700`，并按以下优先级初始化安全凭据（文件权限均强制 `0600`）：
1. **管理令牌**：`RTKK_AUTH_TOKEN`（长度 `>= 16` 字节） → `--token-file` / `RTKK_TOKEN_FILE` / `<data_dir>/admin.token` 已有内容 → 自动生成 32 字节 CSPRNG 随机熵（43 字符 Base64URL）并原子落盘；
2. **主加密密钥**：`--master-key-file` / `RTKK_MASTER_KEY_FILE` / `<data_dir>/master.key`（32 字节 `AES-256-GCM` 密钥；首次启动自动生成，重启通过 `system_settings.cipher_canary` 验签，错密钥立即拒绝启动）。

### 2.2 鉴权通道与常量时间校验

除公开探活端点 `GET /api/v1/health` 与登录端点 `POST /api/v1/auth/login` 外，其余全部 `/api/v1/*` 接口强制要求已认证身份：
1. **浏览器会话 Cookie**：`POST /api/v1/auth/login` 经 `subtle::ConstantTimeEq` 常量时间比对后签发 `rtkk_session=<sid>; HttpOnly; SameSite=Strict; Path=/; Max-Age=43200`（`X-Forwarded-Proto: https` 时追加 `Secure`）；
2. **自动化 Bearer 头**：`Authorization: Bearer <admin_token>` 常量时间比对。

---

## 3. 统一错误响应体规范

所有非 `2xx` 的 `/api/*` 响应固定使用 `Content-Type: application/json; charset=utf-8`，精确包含三字段：

```json
{
  "code": "CONFLICT_ACTIVE_JOB",
  "message": "Another mutating cluster job (job_0193a8f2c1) is currently running",
  "request_id": "req_9b41e702a3c8"
}
```

| HTTP 状态码 | `code` 枚举值 | 触发条件 |
| :--- | :--- | :--- |
| `400` | `INVALID_ARGUMENT` | 参数缺失/非法、拓扑环路、非法 `scale-add`/`scale-remove` 控制面变更、`< 300s` 巡检周期或 SHA256 不匹配 |
| `401` | `UNAUTHORIZED` | 未提供有效会话 Cookie / Bearer 令牌，或登录令牌错误 |
| `404` | `NOT_FOUND` | 未知 `/api/*` 路径，或指定的 `cid` / `job_id` / Playbook / 证书 / 备份不存在 |
| `409` | `CONFLICT` / `CONFLICT_ACTIVE_JOB` | 集群重名，或 `ClusterLock(cid)` / `GlobalArtifactsRwLock` 写锁冲突 |
| `422` | `TEMPLATE_RENDER_ERROR` | `.gtmpl` 模板语法错误或渲染结果语法校验失败 |
| `429` | `AUTH_RATE_LIMITED` | 连续登录失败触发源地址限流 |
| `500` | `INTERNAL_ERROR` | 存储 I/O 或内部执行异常 |
| `502` | `UPSTREAM_UNREACHABLE` | 目标 SSH 节点或远端 OCI / Harbor 不可达 |

---

## 4. 敏感凭据加密托管、指纹脱敏与保密回滚

1. **零明文落库**：集群配置保存（`POST /clusters` YAML 导入、`PUT`/`PATCH .../config`）自动提取 `ansible_ssh_pass`、`ansible_become_pass`、`ssh_private_key_pem`、`ssh_private_key_passphrase`、`registry.password`、`registry.auth_basic`、`registry.ca_cert_pem`、`source_auths.*.password` 及主机级密码，以 12B 随机 Nonce `AES-256-GCM` 密文写入 `cluster_secrets`；同时支持一并还原 `manifests` 与 `monitoring` 策略。
2. **表单掩码与全量迁移导出**：`GET .../config` 通过 `"********"` 与 12 位 `SHA-256` `secret_fingerprints` 支撑 WebUI 增量编辑且保留未改动凭据；`GET .../pki/certificates` 严禁查询私钥密文列；`GET .../config/export` 输出可直接一键完整导入还原的全量 YAML/JSON（含解密后的集群凭据、SSH 私钥/口令、私库 CA、自定义清单与巡检策略，不含掩码占位符）。
3. **保密回滚与安全克隆**：`POST .../config/rollback` 恢复历史拓扑与参数但**保留当前有效 `cluster_secrets`**；`POST .../clone` 默认 `copy_secrets: false` 且绝不复制源集群 `certificates` 与 `backups`。

---

## 5. 双层作用域并发锁与 SQLite SSE 事件回放

| 锁层级 | 互斥规则 |
| :--- | :--- |
| **`ClusterLock(cid)`** | 单集群变更操作（`deploy`/`harden`/`scale-add`/`scale-remove`/`cleanup`/`prep-hosts`/配置写/凭据写/删集群）互斥，冲突返 `409 CONFLICT_ACTIVE_JOB`；不同集群并发互不阻塞 |
| **`GlobalArtifactsRwLock`** | `artifacts/download`、`artifacts/upload`、`registry/pull`、`harbor/mirror/import`、`stacks` 写操作、`settings/artifact-sources` 写操作、`assets` 覆写/导入/重置持写锁；`deploy`/`harden`/`scale-add`/`registry/push`/巡检持读锁允许跨集群并发 |
| **`InspectRunning(cid)`** | 12 项巡检自动避让 `ClusterLock(cid)`（定时静默跳过，手动 `inspections/run` 返回 `409`） |

> **单实例部署约束**：并发锁为进程内内存锁，同一 `<data_dir>` 仅允许运行单个 `rtkk` Daemon 实例。

所有异步任务事件经单写微批线程落入 SQLite `job_events`：`GET /api/v1/jobs/{id}/events` 先按 `seq ASC` 回放历史再无缝衔接实时广播；`GET /api/v1/jobs/{id}/logs` 支持 `after_seq`/`limit`/`tail`/`failed_only` 毫秒级检索。

---

## 5.1 参数化清理与强制重装接口约束（`POST /api/v1/clusters/{cid}/operations/run`）

1. **`playbook: "cleanup"` 五参数白名单与标签约束**：
   - `extra_vars` 仅接受 5 个强类型键，出现任何未知键或类型不匹配一律返回 `400 INVALID_ARGUMENT`：
     - `cleanup_profile`：`String`（`"rtkk"` \| `"universal"`，默认 `"rtkk"`）
     - `wipe_backups`：`Bool`（默认 `false`）
     - `wipe_storage_data`：`Bool`（默认 `false`）
     - `purge_docker`：`Bool`（默认 `false`；仅当 `cleanup_profile == "universal"` 时允许为 `true`，否则返回 `400 INVALID_ARGUMENT`）
     - `reboot_after_cleanup`：`Bool`（默认 `false`）
   - 5 个开关始终以规范化值覆盖写入执行变量，并记录于 `jobs.params_json.cleanup_options`；`inventory.vars` 中的同名键不参与清理决策。
   - `tags` 仅允许为空（全量清理）或精确等于 `["stage5"]`（只读洁净度验收），其余标签组合返回 `400 INVALID_ARGUMENT`。
   - **全量持锁状态收敛**：仅当 `tags` 为空且 `cleanup` 剧本成功（全部受控主机洁净度验收输出 `CLEAN`）时，于 `ClusterLock(cid)` 持有期内执行单事务收敛：按 `logical_path NOT GLOB 'custom/*'` 精准清理集群编排证书（保留用户通过 PKI 工作台签发的 `custom/*` 证书）、在 `wipe_backups == true` 时清空该集群 SQLite `backups`、将集群复位为 `configured`（或 `draft`）并清空 `health_score`/`last_inspected_ms` 且关闭 `monitor_enabled`。`tags: ["stage5"]` 或执行失败绝不触碰库内证书与备份。
2. **`playbook: "deploy"` 的 `force_reinstall` 组合约束**：
   - `extra_vars.force_reinstall` 仅接受 JSON `Bool`，其他类型返回 `400 INVALID_ARGUMENT`。
   - 当请求携带非空 `tags` 时，若 `extra_vars.force_reinstall == true` 或合并后集群配置变量中任一主机的 `force_reinstall` 渲染为 `"true"`，一律返回 `400 INVALID_ARGUMENT`。

---

## 6. Agent 纯 `curl` 多集群全链路操作范式

```bash
BASE="http://127.0.0.1:19912/api/v1"
AUTH="Authorization: Bearer $(tr -d '\r\n' < ./data/admin.token)"

# 1. 创建生产集群（或以 Content-Type: application/x-yaml 直接导入 v0.0.7 inventory.yaml）
CID="$(curl -fsS -X POST -H "$AUTH" -H "Content-Type: application/json" \
  -d '{"name":"prod-k8s","description":"Debian 13 HA Cluster"}' "$BASE/clusters" | jq -r '.id')"

# 2. 零落盘托管加密 SSH 私钥（含可选口令）、私库自签 CA 与自定义清单
curl -fsS -X PUT -H "$AUTH" -H "Content-Type: application/json" "$BASE/clusters/${CID}/secrets/ssh-key" \
  -d "{\"private_key_pem\":$(jq -Rs . < ~/.ssh/id_ed25519),\"passphrase\":\"\"}"
curl -fsS -X PUT -H "$AUTH" -H "Content-Type: text/plain" \
  --data-binary @./harbor-ca.crt "$BASE/clusters/${CID}/secrets/registry-ca"
curl -fsS -X PUT -H "$AUTH" -H "Content-Type: application/json" \
  "$BASE/clusters/${CID}/manifests/01-l2-pool.yaml" \
  -d '{"enabled":true,"apply_order":10,"is_template":false,"content":"apiVersion: cilium.io/v2alpha1\nkind: CiliumLoadBalancerIPPool\nmetadata:\n  name: default-pool\n"}'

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

# 5. 参数化深度清理与只读洁净度验收
# 5a. 标准模式全量清理（保留宿主机自有 Docker、快照、持久卷、custom/* 证书与 SQLite backups）
JOB_ID="$(curl -fsS -X POST -H "$AUTH" -H "Content-Type: application/json" \
  -d '{"playbook":"cleanup","extra_vars":{"cleanup_profile":"rtkk"}}' \
  "$BASE/clusters/${CID}/operations/run" | jq -r '.job_id')"

# 5b. 通用深度清理模式（叠加卸载外部 K3s/RKE2/dpkg/Calico/Flannel 遗留，清理快照与持久卷并延迟重启）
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

# 5c. 只读洁净度验收（不改动节点与 SQLite）
JOB_ID="$(curl -fsS -X POST -H "$AUTH" -H "Content-Type: application/json" \
  -d '{"playbook":"cleanup","tags":["stage5"]}' \
  "$BASE/clusters/${CID}/operations/run" | jq -r '.job_id')"
```
