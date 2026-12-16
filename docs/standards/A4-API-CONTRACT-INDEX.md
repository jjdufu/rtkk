# A4 · Daemon HTTP / SSE 路由契约索引表

本文档维护 `rtkk` 纯 Daemon 全部 `/api/v1/*` 路由的权威注册表。[scripts/check_routes.py](../../scripts/check_routes.py) 在 G1 门禁阶段对「第 1 节 · 已挂载路由表」与 `src/daemon/routes/**/*.rs` 源码实际注册路由执行**双向集合等价校验**：任何源码已挂载但未登记、或已登记但源码缺失的路由均直接阻断门禁。

---

## 1. 已挂载路由表（Mounted Routes · 共 72 条 · `check_routes.py` 双向强校验）

<!-- MOUNTED_ROUTES_START -->
| 方法 | 路由路径 | 鉴权级别 | 并发锁策略 | 处理模块 | 接口摘要 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `GET` | `/api/v1/health` | `public` | 无锁 | `routes/health.rs` | 探活端点，返回 `{status: "ok", version, uptime_secs}` |
| `POST` | `/api/v1/auth/login` | `public` | 无锁 | `routes/auth.rs` | 校验管理令牌并签发 `HttpOnly; SameSite=Strict` 会话 Cookie |
| `POST` | `/api/v1/auth/logout` | `authenticated` | 无锁 | `routes/auth.rs` | 销毁当前内存会话并清除客户端 Cookie |
| `GET` | `/api/v1/auth/me` | `authenticated` | 无锁 | `routes/auth.rs` | 返回认证状态、`<data_dir>` 绝对路径、监听地址与服务端版本 |
| `GET` | `/api/v1/system/overview` | `authenticated` | 无锁 | `routes/health.rs` | 返回多集群总数、各健康态计数、活跃集群/全局任务数与共享 `downloads/` 缓存摘要 |
| `GET` | `/api/v1/playbooks` | `authenticated` | 无锁 | `routes/operations.rs` | 列出 7 份官方剧本及适用作用域、官方基线 `sha256`、生效 `effective_sha256` 与 `is_overridden` |
| `GET` | `/api/v1/playbooks/{name}/outline` | `authenticated` | 无锁 | `routes/operations.rs` | 基于单事务生效资产快照静态编译指定剧本，返回 Play 列表、Task 树与可用 `tags` |
| `GET` | `/api/v1/artifacts/status` | `authenticated` | 无锁 | `routes/artifacts.rs` | 按目标集群盘点 `<data_dir>/downloads/v2/<arch>/` 缓存文件、体积、共享镜像就绪态与旧路径回读状态 |
| `POST` | `/api/v1/artifacts/download` | `authenticated` | `GlobalArtifacts::Write` | `routes/artifacts.rs` | 按 `cluster_id` 异步执行 `download` 剧本预拉取离线二进制/Chart/镜像，返回 `{job_id}` |
| `POST` | `/api/v1/artifacts/upload` | `authenticated` | `GlobalArtifacts::Write` | `routes/artifacts.rs` | 流式接收二进制/归档/离线 `.deb`/镜像 `.tar`（上限 `4 GiB`），实时计算 SHA256 与镜像 tar 校验后原子落盘 `downloads/v2/` |
| `GET` | `/api/v1/settings/artifact-sources` | `authenticated` | 无锁 | `routes/settings.rs` | 读取全局下载源、架构、`source_mirrors`、`configured` 状态与只读 `official_defaults` / `recommended_versions` 预设 |
| `PUT` | `/api/v1/settings/artifact-sources` | `authenticated` | `GlobalArtifacts::Write` | `routes/settings.rs` | 校验并保存全局下载源与拉取加速覆写配置 |
| `DELETE` | `/api/v1/settings/artifact-sources` | `authenticated` | `GlobalArtifacts::Write` | `routes/settings.rs` | 清除全局下载源覆写并恢复官方上游默认地址 |
| `GET` | `/api/v1/assets` | `authenticated` | 无锁 | `routes/assets.rs` | 列出 32 份官方编排资产及 `is_overridden`、`base_drifted`、基线与生效 SHA256 元数据 |
| `POST` | `/api/v1/assets/import` | `authenticated` | `GlobalArtifacts::Write` | `routes/assets.rs` | 批量导入定制编排资产包（JSON/YAML），全量 Overlay 校验通过后单事务提交 |
| `GET` | `/api/v1/assets/export` | `authenticated` | 无锁 | `routes/assets.rs` | 导出当前生效的全部 32 份编排资产或仅已覆写资产（`?only_overridden=true`） |
| `POST` | `/api/v1/assets/reset-all` | `authenticated` | `GlobalArtifacts::Write` | `routes/assets.rs` | 清空全部 `asset_overrides`，一键恢复官方默认编排 |
| `GET` | `/api/v1/assets/{*asset_path}` | `authenticated` | 无锁 | `routes/assets.rs` | 读取单份官方编排资产的生效内容与内置官方基线原文 |
| `PUT` | `/api/v1/assets/{*asset_path}` | `authenticated` | `GlobalArtifacts::Write` | `routes/assets.rs` | 经白名单、7-Playbook Overlay 编译/AST、沙盒渲染与零凭据四道静态校验后保存单条用户覆写 |
| `DELETE` | `/api/v1/assets/{*asset_path}` | `authenticated` | `GlobalArtifacts::Write` | `routes/assets.rs` | 删除单条用户覆写，恢复该编排资产为官方内置基线 |
| `GET` | `/api/v1/jobs` | `authenticated` | 无锁 | `routes/jobs.rs` | 支持 `?scope=&cluster_id=&status=&cursor=` 分页检索 SQLite `jobs` |
| `GET` | `/api/v1/jobs/{id}` | `authenticated` | 无锁 | `routes/jobs.rs` | 返回单个任务元数据与 `host_stats` |
| `GET` | `/api/v1/jobs/{id}/events` | `authenticated` | 无锁 | `routes/jobs.rs` | SSE 事件流：先按 `seq ASC` 回放 SQLite `job_events`，再无缝衔接实时广播 |
| `GET` | `/api/v1/jobs/{id}/logs` | `authenticated` | 无锁 | `routes/jobs.rs` | 非流式 JSON 增量日志与失败任务提取（`after_seq`/`limit`/`tail`/`failed_only`） |
| `POST` | `/api/v1/jobs/{id}/cancel` | `authenticated` | 无锁 | `routes/jobs.rs` | 触发协作式 `JobCancelHandle` 取消运行中任务 |
| `GET` | `/api/v1/clusters` | `authenticated` | 无锁 | `routes/clusters.rs` | 列出全部托管集群元数据与最新巡检健康分 |
| `POST` | `/api/v1/clusters` | `authenticated` | 无锁 | `routes/clusters.rs` | 创建空白/预设集群或以 `application/x-yaml` 一键导入 `v0.0.7` `inventory.yaml` |
| `GET` | `/api/v1/clusters/{cid}` | `authenticated` | 无锁 | `routes/clusters.rs` | 获取单个集群元数据与健康状态 |
| `PATCH` | `/api/v1/clusters/{cid}` | `authenticated` | `ClusterLock(cid)` | `routes/clusters.rs` | 更新集群名称与描述 |
| `DELETE` | `/api/v1/clusters/{cid}` | `authenticated` | `ClusterLock(cid)` | `routes/clusters.rs` | 抢占空闲集群锁后级联删除集群及其 12 表关联数据（有活跃任务返回 `409`） |
| `POST` | `/api/v1/clusters/{cid}/clone` | `authenticated` | 无锁 | `routes/clusters.rs` | 克隆集群最新配置与清单（默认 `copy_secrets: false`，绝不复制证书与备份） |
| `GET` | `/api/v1/clusters/{cid}/config` | `authenticated` | 无锁 | `routes/clusters.rs` | 返回脱敏结构化配置、派生变量与 12 位 SHA256 `secret_fingerprints` |
| `PUT` | `/api/v1/clusters/{cid}/config` | `authenticated` | `ClusterLock(cid)` | `routes/clusters.rs` | 全量替换集群配置并递增修订号，自动拆分敏感凭据加密入 `cluster_secrets` |
| `PATCH` | `/api/v1/clusters/{cid}/config` | `authenticated` | `ClusterLock(cid)` | `routes/clusters.rs` | 按 RFC 7396 Merge Patch 增量合并配置并递增修订号 |
| `DELETE` | `/api/v1/clusters/{cid}/config` | `authenticated` | `ClusterLock(cid)` | `routes/clusters.rs` | 将集群配置重置为干净空态骨架（生成新修订） |
| `GET` | `/api/v1/clusters/{cid}/config/export` | `authenticated` | 无锁 | `routes/clusters.rs` | 导出可直接一键重导的全量 `.yaml` / `.json`（含凭据、私钥/CA、自定义清单与巡检策略） |
| `GET` | `/api/v1/clusters/{cid}/config/revisions` | `authenticated` | 无锁 | `routes/clusters.rs` | 分页列出集群历史配置修订快照 |
| `POST` | `/api/v1/clusters/{cid}/config/rollback` | `authenticated` | `ClusterLock(cid)` | `routes/clusters.rs` | 生成 `source = 'rollback'` 新修订恢复历史拓扑，保留当前有效 `cluster_secrets` |
| `POST` | `/api/v1/clusters/{cid}/config/validate` | `authenticated` | 无锁 | `routes/clusters.rs` | 只读校验候选集群配置并返回派生变量与告警 |
| `POST` | `/api/v1/clusters/{cid}/config/probe` | `authenticated` | 无锁 | `routes/clusters.rs` | 并发只读探测集群主机 SSH/`sudo`/`su`、Debian 13 版本、架构与网卡 |
| `PUT` | `/api/v1/clusters/{cid}/secrets/ssh-key` | `authenticated` | `ClusterLock(cid)` | `routes/cluster_assets.rs` | 加密托管集群 SSH 私钥 PEM 与可选 `passphrase` 入 SQLite |
| `DELETE` | `/api/v1/clusters/{cid}/secrets/ssh-key` | `authenticated` | `ClusterLock(cid)` | `routes/cluster_assets.rs` | 清除集群托管的 SSH 私钥与口令 |
| `PUT` | `/api/v1/clusters/{cid}/secrets/registry-ca` | `authenticated` | `ClusterLock(cid)` | `routes/cluster_assets.rs` | 加密托管集群私有镜像仓库自签 CA 证书 PEM |
| `DELETE` | `/api/v1/clusters/{cid}/secrets/registry-ca` | `authenticated` | `ClusterLock(cid)` | `routes/cluster_assets.rs` | 清除集群托管的私库 CA 证书 |
| `GET` | `/api/v1/clusters/{cid}/manifests` | `authenticated` | 无锁 | `routes/cluster_assets.rs` | 按 `apply_order ASC` 列出集群自定义 K8s 清单 |
| `PUT` | `/api/v1/clusters/{cid}/manifests/{name}` | `authenticated` | `ClusterLock(cid)` | `routes/cluster_assets.rs` | 在线创建或更新集群自定义清单（含 `enabled`/`apply_order`/`is_template`） |
| `DELETE` | `/api/v1/clusters/{cid}/manifests/{name}` | `authenticated` | `ClusterLock(cid)` | `routes/cluster_assets.rs` | 删除集群指定自定义清单 |
| `POST` | `/api/v1/clusters/{cid}/templates/render` | `authenticated` | 无锁 | `routes/templates.rs` | 针对集群节点实时渲染 8 份内置 `.gtmpl`、`specs/images.yaml` 与已启用自定义清单 |
| `POST` | `/api/v1/clusters/{cid}/registry/ping` | `authenticated` | 无锁 | `routes/artifacts.rs` | 注入集群内存 CA 与凭据在线探测私库 `/v2/` 与 Harbor 可达性 |
| `POST` | `/api/v1/clusters/{cid}/registry/pull` | `authenticated` | `GlobalArtifacts::Write` | `routes/artifacts.rs` | 异步按集群镜像清单拉取上游 OCI 镜像至共享 `downloads/images/` |
| `POST` | `/api/v1/clusters/{cid}/registry/push` | `authenticated` | `ClusterLock` + `GlobalArtifacts::Read` | `routes/artifacts.rs` | 异步校验本地 `.tar`、建项并推送至集群私有镜像仓库 |
| `GET` | `/api/v1/clusters/{cid}/harbor/projects` | `authenticated` | 无锁 | `routes/harbor.rs` | 列出集群私库 Harbor 项目并与透明映射规则对账 |
| `POST` | `/api/v1/clusters/{cid}/harbor/projects/sync` | `authenticated` | 无锁 | `routes/harbor.rs` | 幂等创建缺失的 Harbor 透明映射源站项目与兜底项目 |
| `GET` | `/api/v1/clusters/{cid}/harbor/projects/{project}/repositories` | `authenticated` | 无锁 | `routes/harbor.rs` | 查询指定 Harbor 项目下的仓库列表 |
| `GET` | `/api/v1/clusters/{cid}/harbor/projects/{project}/artifacts` | `authenticated` | 无锁 | `routes/harbor.rs` | 查询指定 Harbor 仓库下的 Artifact / Tag 列表 |
| `DELETE` | `/api/v1/clusters/{cid}/harbor/projects/{project}/artifacts` | `authenticated` | 无锁 | `routes/harbor.rs` | 删除指定 Harbor 仓库下的目标 Artifact / Tag |
| `POST` | `/api/v1/clusters/{cid}/harbor/mirror/plan` | `authenticated` | 无锁 | `routes/harbor.rs` | 批量解析原始镜像地址并预览 Harbor 透明目标路径 |
| `POST` | `/api/v1/clusters/{cid}/harbor/mirror/import` | `authenticated` | `GlobalArtifacts::Write` | `routes/harbor.rs` | 异步拉取上游镜像并导入集群 Harbor 透明映射目录 |
| `POST` | `/api/v1/clusters/{cid}/operations/run` | `authenticated` | 动态分作用域锁 | `routes/operations.rs` | 异步执行集群官方剧本（`deploy`/`harden`/`scale-add`/`scale-remove`/`renew-certs`/`cleanup`） |
| `POST` | `/api/v1/clusters/{cid}/operations/prep-hosts` | `authenticated` | `ClusterLock(cid)` | `routes/operations.rs` | 异步执行集群主机名采集与 `/etc/hosts` 同步 |
| `GET` | `/api/v1/clusters/{cid}/jobs` | `authenticated` | 无锁 | `routes/jobs.rs` | 分页检索指定集群的历史与运行中任务 |
| `POST` | `/api/v1/clusters/{cid}/inspections/run` | `authenticated` | 避让 `ClusterLock(cid)` | `routes/inspections.rs` | 立即执行 12 项只读健康探针并落库评分与去重 `harden_tags`（写锁忙返 `409`） |
| `GET` | `/api/v1/clusters/{cid}/inspections/latest` | `authenticated` | 无锁 | `routes/inspections.rs` | 查询集群最新一次 12 项巡检报告 |
| `GET` | `/api/v1/clusters/{cid}/inspections` | `authenticated` | 无锁 | `routes/inspections.rs` | 分页查询集群历史巡检报告 |
| `PATCH` | `/api/v1/clusters/{cid}/monitoring` | `authenticated` | 无锁 | `routes/inspections.rs` | 开关定时巡检与调整周期（强制 `monitor_interval_s >= 300`） |
| `GET` | `/api/v1/clusters/{cid}/pki/certificates` | `authenticated` | 无锁 | `routes/pki.rs` | 读取 SQLite `certificates` 公开元数据（严禁查询私钥密文列） |
| `GET` | `/api/v1/clusters/{cid}/pki/live` | `authenticated` | 无锁 | `routes/pki.rs` | 只读 SSH 实时采集控制面、External etcd 与 Cilium 节点生效证书到期态 |
| `POST` | `/api/v1/clusters/{cid}/pki/generate` | `authenticated` | `ClusterLock(cid)` | `routes/pki.rs` | 内存签发 ECDSA P-256 CA 或叶证书并加密私钥存入 SQLite |
| `POST` | `/api/v1/clusters/{cid}/pki/verify` | `authenticated` | 无锁 | `routes/pki.rs` | 内存校验 SQLite 中证书、私钥匹配与 CA 签名链 |
| `GET` | `/api/v1/clusters/{cid}/backups` | `authenticated` | 无锁 | `routes/pki.rs` | 列出集群加密灾备快照清单（仅元数据） |
| `GET` | `/api/v1/clusters/{cid}/backups/archive` | `authenticated` | 无锁 | `routes/pki.rs` | 审计日志落盘后在内存中解密并流式打包导出集群 `.tar.gz` 备份归档 |
| `GET` | `/api/v1/clusters/{cid}/backups/kubeconfig` | `authenticated` | 无锁 | `routes/pki.rs` | 审计日志落盘后在内存中解密并导出首控节点 `admin.conf` |
<!-- MOUNTED_ROUTES_END -->

---

## 2. 待挂载路由预登记全表（Planned Routes · 剩余 0 条）

<!-- PLANNED_ROUTES_START -->
| 方法 | 路由路径 | 鉴权级别 | 并发锁策略 | 目标处理模块 | 交付步骤 | 接口摘要 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
<!-- PLANNED_ROUTES_END -->
