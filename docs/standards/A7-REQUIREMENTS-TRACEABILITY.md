# A7 · 需求与能力追踪矩阵（`C01` ～ `C50`）

本文档建立 `rtkk` 从核心能力编号到源码模块、单元/集成测试及 `scripts/gate/stepNN.sh` 端到端断言的精确映射。[scripts/check_traceability.py](../../scripts/check_traceability.py) 在 G1 门禁阶段自动解析本表所有形如 ``stepNN `"assertion-name"` `` 的标记，并校验对应 `scripts/gate/stepNN.sh` 中存在同名 `run_assertion "assertion-name"` 调用。

---

## 1. Phase 0 与 Stage A 已交付基线能力（`C01` ～ `C14`）

| 编号 | 领域 | 能力规格描述 | 状态 | 核心实现模块 | 单测与端到端门禁断言 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `C01` | A 连接层 | 本机 `LocalConnector` 与远端 `SshConnector` 连接池、瞬断自动重连及 `HostKeyPolicy` 三档指纹校验 | 已交付 | `src/connector/` | step00 `"cli-local-playbook"`；`src/connector/` 单测 |
| `C02` | A 连接层 | 三种节点权限模型：Root SSH 直连、`sudo` 提权、普通用户 `su` PTY 帧隔离密码提权 | 已交付 | `src/connector/ssh.rs` | `connector::tests::su_frame_parser_*`；`connector::tests::become_method_*` |
| `C03` | A 拓扑层 | 扁平与层级双模确定性 Inventory 解析、有向图循环依赖拦截与 `localhost` 组隔离 | 已交付 | `src/inventory/` | `test/inventory_tests.rs` |
| `C04` | B 编排层 | 并发 Playbook 引擎（`serial` 分批、`forks` 限流、`when`/`failed_when`/`changed_when`、`loop`、`block/rescue/always`、`roles`） | 已交付 | `src/playbook/` | `test/playbook_engine_tests.rs` |
| `C05` | B 编排层 | 内置原子任务模块（`gen_cert`、`template`、`copy`、`fetch`、`http_get_file`、`command`/`shell`、`systemd`、`sysctl`、`modprobe`、`pull_images`、`push_images`、`ensure_harbor_projects`） | 已交付 | `src/tasks/` | `test/tasks_tests.rs`、`test/diskless_engine_tests.rs` |
| `C06` | B 模板层 | 严格 `gtmpl` 渲染引擎与 40 个内置基础设施辅助函数（缺失键安全求值与语法错误快速失败） | 已交付 | `src/template/` | `test/template_tests.rs` |
| `C07` | C 安全与 PKI | ECDSA P-256 根 CA 与叶证书签发/链校验、默认 99 年（`867240h`）RFC 5280 `GeneralizedTime` 及密文落库保护 | 已交付 | `src/cert.rs` | step00 `"cert-99y-and-verify"`；`test/cert_tests.rs` |
| `C08` | D 镜像同步 | 纯 Rust OCI Distribution v2 拉取、Manifest/Blob 全链路 SHA256 强校验与 `rtkk-media.json` 媒体类型保真 | 已交付 | `src/registry/pull.rs` | `test/registry_tests.rs` |
| `C09` | D 镜像同步 | OCI V2 Basic/Bearer 挑战应答推送、`scheme` 自动探测与 Harbor v2 项目自动创建 | 已交付 | `src/registry/client.rs` | `test/registry_tests.rs` |
| `C10` | E 集群交付 | 集群主机名采集与 `/etc/hosts` 同步及 `deploy.yaml` 幂等保留 OS 主机名 | 已交付 | `src/prep.rs`、`configs/deploy.yaml` | `test/prep_and_cli_tests.rs`；`test/configs_render_tests.rs` |
| `C11` | E 集群交付 | Debian 13 离线高可用 K8s `v1.37.2` 全栈编排（外部 etcd `v3.7.4`、containerd `2.4.2` v2/v3 自适应、kube-vip `v1.3.2`） | 已交付 | `configs/deploy.yaml`、`configs/templates/` | `test/configs_render_tests.rs` |
| `C12` | E 集群交付 | 可插拔 CNI 与扩展组件 Role（Cilium `v1.20.5` 离线 Chart、OpenEBS LocalPV、NodeLocalDNS、自定义模板） | 已交付 | `configs/roles/` | `test/configs_render_tests.rs` |
| `C13` | E 集群交付 | Debian 13 节点准入预检（`tags: ["check"]`）、离线 `.deb` + `apt-get` 分级依赖补齐与 `iptables-nft` 规范对齐 | 已交付 | `configs/roles/debian13-preflight/` | `test/configs_render_tests.rs` |
| `C14` | F 工程门禁 | G1 七项静态守卫 + G2 Rust 严格编译文档单测 + G3 `step00` 纯 Daemon 启动与快失败闭环 | 已交付 | `scripts/*.py`、`scripts/gate/` | step00 `"cli-version"`、step00 `"fail-fast-bad-inv"` |

---

## 2. Stage B 能力追踪矩阵（`C15` ～ `C29`）

| 编号 | 领域 | 能力规格描述 | 状态 / 步骤 | 核心实现模块 | 绑定门禁脚本断言 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `C15` | B 编排层 | 多任务并发作用域 `EventSink` 与实例级 `TemplateRegistry` 零串扰隔离 | 已交付（Step 01） | `src/logging/events.rs`、`src/template/mod.rs` | step01 `"concurrent-sink-isolated"` |
| `C16` | G 服务底座 | 编译期静态资产与 `SQLite` 内置资产幂等对账基线 | 已交付（Step 01） | `src/workspace.rs`、`src/db/assets.rs` | step01 `"workspace-bootstrap-idempotent"` |
| `C17` | G 服务底座 | 纯 Daemon（`:19912`）与 `--healthcheck` 探活生命周期、令牌 `0600` 自举及优雅停机 | 已交付（Step 02） | `src/args.rs`、`src/daemon/mod.rs` | step02 `"daemon-healthcheck-ok"` |
| `C18` | C 安全与鉴权 | 未授权请求 `/api/v1/*` 强制 `401` JSON 阻断、常量时间令牌登录与 `HttpOnly` 会话闭环 | 已交付（Step 02） | `src/daemon/auth.rs`、`src/daemon/routes/auth.rs` | step02 `"unauth-401-blocked"`、step02 `"login-session-ok"` |
| `C19` | G 服务底座 | 双层作用域互斥锁（`409 CONFLICT_ACTIVE_JOB`）与 SQLite SSE 历史回放+实时尾随 | 已交付（Step 02） | `src/daemon/jobs.rs`、`src/daemon/sse.rs` | step02 `"mutating-job-mutex"`、step02 `"sse-replay-complete"` |
| `C20` | H Park UI | Park UI Light/Dark 双色对比度、在线 Theme Editor 与纯离线单二进制内嵌 SPA（Gzip + ETag `304`） | 已交付（Step 03） | `build.rs`、`src/daemon/embed.rs`、`web/` | step03 `"spa-embedded-index"`、step03 `"spa-gzip-etag"` |
| `C21` | C 安全与配置 | 集群配置 API 敏感字段 `********` 脱敏与 12 位指纹标识、未改密文无损保留与加密入库 | 已交付（Step 04） | `src/daemon/mask.rs`、`src/daemon/routes/clusters.rs` | step04 `"inventory-secret-masked"`、step04 `"inventory-preserve-unmodified-secret"` |
| `C22` | E 集群交付 | 公网域名 DNS 劫持免证书开关（`public_registries_insecure`）双栈 `hosts.toml` 渲染 | 已交付（Step 04） | `configs/deploy.yaml`、`src/playbook/etcd.rs` | step04 `"public-registries-hijack-hosts-toml"` |
| `C23` | H 工作台 | 指定集群节点 8 份内置 `.gtmpl`、`specs/images.yaml` 与已启用自定义清单实时预览与语法核验 | 已交付（Step 04） | `src/daemon/routes/templates.rs`、`web/src/components/cluster/TemplatePreviewDrawer.tsx` | step04 `"template-preview-render-ok"` |
| `C24` | D 离线与私库 | 全局共享 `<data_dir>/downloads/` 状态盘点并与集群 `specs/images.yaml` 精确对齐 | 已交付（Step 05） | `src/daemon/routes/artifacts.rs`、`web/src/pages/ArtifactsPage.tsx` | step05 `"artifacts-status-inventory-aligned"` |
| `C25` | D 离线与私库 | 集群级私库连通性探测与进程内 OCI 拉取、建项与批量推送闭环 | 已交付（Step 05） | `src/daemon/routes/artifacts.rs`、`src/registry/` | step05 `"daemon-registry-ping-and-sync"` |
| `C26` | B 编排控制台 | 官方内置剧本大纲静态解析与通过多集群 API 触发带 `tags` 过滤的异步编排闭环 | 已交付（Step 06） | `src/daemon/routes/operations.rs`、`web/src/pages/OperationsPage.tsx` | step06 `"playbook-outline-and-tagged-run"` |
| `C27` | C PKI 与备份 | 内存签发 99y/1y X.509 证书加密入库、公开元数据读取（零私钥查询）、链核验与解密归档流式导出 | 已交付（Step 06） | `src/daemon/routes/pki.rs`、`web/src/pages/PkiPage.tsx` | step06 `"pki-api-gen-inspect-verify"`、step06 `"backup-archive-stream"` |
| `C28` | I 容器与发布 | `debian:13-slim` 非特权单卷 `/data` 容器镜像（`uid=10001`）、独立 `deploy/compose/`（`:19912`）一键启停 | 已交付（Step 07） | `deploy/`、`.github/workflows/release.yml` | step07 `"compose-lifecycle-19912"` |
| `C29` | H Park UI 终验 | 纯断网离线拦截下 Playwright 验证多集群切换、6 大工作区、Light/Dark `>= 4.5:1`、零 `<select>`、全键盘无障碍与 `<768px` 零溢出 | 已交付（Step 07） | `web/e2e/parkui-and-journey.spec.ts` | step07 `"playwright-parkui-offline-e2e"` |

---

## 3. Phase 2 集群加固、干净空态与 Agent 自动化能力矩阵（`C30` ～ `C34`）

| 编号 | 领域 | 能力规格描述 | 状态 / 步骤 | 核心实现模块 | 绑定门禁脚本断言 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `C30` | E 集群交付 | Debian 13 内网 NTP 授时互斥下发/有界同步预检与内核脏页/连接跟踪 `sysctl` 基线收敛 | 已交付（Step 08） | `configs/roles/debian13-preflight/`、`configs/deploy.yaml` | step08 `"preflight-ntp-and-sysctl-render"` |
| `C31` | E 集群交付 | `kube-vip` 统一模板与稳健租约、外部 `etcd` 配额压缩/`0600` 定时快照及 Kubelet `.conf` 异构角色分档覆盖 | 已交付（Step 08） | `src/inventory/resolver.rs`、`configs/templates/{kube-vip,etcd.service,kubeadm-config}*` | step08 `"control-plane-kubevip-etcd-kubelet"` |
| `C32` | E 集群交付 | Cilium KPR/L2 自动跳过并全节点清理 `kube-proxy`、`native` 直连路由、`nodelocaldns` LRP 无环路重定向与 CoreDNS 高可用 | 已交付（Step 08） | `configs/roles/cni-cilium/`、`configs/templates/{cilium-values,nodelocaldns}*` | step08 `"cilium-kpr-lrp-and-coredns-ha"` |
| `C33` | E/H 扩展与预览 | 全仓 `kubectl --kubeconfig` 自包含、OpenEBS 最小权限 RBAC、可选离线 `metrics-server` 及集群 9 模板在线预览联动 | 已交付（Step 08） | `configs/templates/{local-volume,metrics-server}*`、`src/daemon/routes/templates.rs` | step08 `"addons-rbac-metrics-and-preview"` |
| `C34` | G/H 空态与自动化 | 零预置测试配置与 Agent 纯 `curl` 全生命周期自动化接口（`clusters`/`PATCH`/YAML/`ssh-key`/`logs`/`kubeconfig`） | 已交付（Step 08） | `src/daemon/routes/{clusters,cluster_assets,jobs,pki}.rs` | step08 `"clean-slate-and-agent-curl-workflow"` |

---

## 4. Phase 3（`v1.0`）嵌入式 SQLite 多集群、滚动加固与基础设施巡检平台（`C35` ～ `C42`）

| 编号 | 领域 | 能力规格描述 | 状态 / 步骤 | 核心实现模块 | 绑定门禁脚本断言 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `C35` | G 存储与安全 | 12 表嵌入式 SQLite WAL 单写微批线程、`<data_dir>` `0700` / 敏感文件 `0600`、12B 随机 Nonce `AES-256-GCM` 信封加密与错密钥拒启 | 已交付（Step 09） | `src/db/`、`test/db_store_tests.rs` | step09 `"sqlite-wal-and-encrypted-at-rest"` |
| `C36` | G 资产治理 | 28 份编译期内置只读资产启动事务对账（篡改自愈与废弃清理）与崩溃任务重启自动回收 | 已交付（Step 09） | `src/db/assets.rs`、`src/db/schema.rs` | step09 `"builtin-assets-reconcile"` |
| `C37` | B 无盘引擎 | `compile_playbook_from_store`、6 类受控无盘 URI（`downloads://`/`cert://`/`secret://`/`manifest://`/`pki://`/`backup://`）、内存 SSH 私钥口令与进程内 OCI 同步 | 已交付（Step 09） | `src/playbook/`、`src/tasks/`、`src/registry/` | `test/diskless_engine_tests.rs` |
| `C38` | G 并发与上传 | `ClusterLock(cid)` + `GlobalArtifactsRwLock` 双层作用域锁多集群并行隔离与 `POST /api/v1/artifacts/upload` 流式 SHA256 原子落盘 | 已交付（Step 09） | `src/daemon/jobs.rs`、`src/daemon/routes/artifacts.rs` | step09 `"multicluster-lock-isolation"` |
| `C39` | E 滚动加固与扩缩容 | 官方只读 `harden.yaml`（Follower->Leader etcd 健康门、非 VIP->VIP 控制面、Kubelet `always` uncordon）、`scale-add.yaml`、`scale-remove.yaml`（控制面/etcd 硬拒）与保密回滚 | 已交付（Step 09） | `configs/{harden,scale-add,scale-remove}.yaml`、`src/inventory/loader.rs` | step09 `"harden-and-scale-playbooks"`；`test/harden_and_scale_tests.rs` |
| `C40` | J 基础设施巡检 | 12 项只读基础设施探针、0..100 健康评分、去重 `harden_tags`、`>= 300s` 定时周期校验与写锁避让调度器 | 已交付（Step 09） | `src/monitor/`、`src/daemon/routes/inspections.rs` | step09 `"cluster-inspect-and-lock-avoidance"`；`test/monitor_tests.rs` |
| `C41` | G 纯 Daemon 与迁移 | 彻底去 CLI 纯 Daemon 入口、`v0.0.7` `inventory.yaml` 一键 YAML 导入（自动拆分密文入库）、脱敏导出与纯 `curl` 多集群自动化闭环 | 已交付（Step 09） | `src/args.rs`、`src/daemon/routes/clusters.rs` | step09 `"v007-yaml-import-and-agent-curl"` |
| `C42` | H 多集群 Park UI | 顶栏 `ClusterSwitcher` + 6 大零文件托管工作区（总览巡检/Studio 角色分档与凭据清单托管/预览/流式上传与私库/加固扩缩容/证书备份） | 已交付（Step 09） | `web/src/components/ClusterSwitcher.tsx`、`web/src/pages/` | step07 `"playwright-parkui-offline-e2e"` |

---

## 5. Phase 4（`v1.2`）节点零残留彻底还原与通用全栈深度清理（`C43` ～ `C45`）

| 编号 | 领域 | 能力规格描述 | 状态 / 步骤 | 核心实现模块 | 绑定门禁脚本断言 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `C43` | G/C 契约、无盘桥接与状态收敛 | `k8s_cluster` 自动合成、`./pki/*` 无盘受控桥接与非 X.509 行过滤、`cleanup` 5 参数强类型白名单与标签约束、`force_reinstall` 组合校验、全量持锁状态复位（精确保留 `custom/*` 证书）与定时巡检防回写 | 已交付（Phase 4） | `src/inventory/resolver.rs`、`src/tasks/{fetch,copy,mod}.rs`、`src/db/{mod,writer}.rs`、`src/daemon/routes/{operations,pki}.rs` | step06 `"cleanup-extra-vars-guard-and-state-reset"`；`test/inventory_tests.rs`、`test/diskless_engine_tests.rs`、`test/db_store_tests.rs`、`test/daemon_core_tests.rs` |
| `C44` | E 节点零残留编排 | 角色隔离两段式六阶段 `cleanup.yaml`（`rtkk`/`universal` 双档案、`argv[0]` 精确进程查杀、`/proc/mounts` 编码态排序逆序卸载、Linux 6.12 零 `bpftool` 强依赖 Cilium eBPF 释放、保 SSH/Docker 防火墙原子剥离、`safe_rm_dir`、`b64enc` 变量注入、`CLEAN` 失败门控与 `systemd-run` 延迟重启）及 `deploy.yaml`、`cni-cilium`、`renew-certs.yaml`、`harden.yaml`、`scale-remove.yaml` 收敛 | 已交付（Phase 4） | `configs/{cleanup,deploy,scale-remove,renew-certs,harden}.yaml`、`configs/roles/cni-cilium/tasks/main.yaml` | `test/harden_and_scale_tests.rs`、`test/configs_render_tests.rs` |
| `C45` | H Park UI 深度清理工作台 | `ClusterDeployTab.tsx` 独立 `清理集群` 配置弹窗（`inventory.vars` 目录联动、`标准模式`/`通用模式`、4 项高危开关与五类托管备份提示、`下载归档`、`CLEANUP` 口令门禁、窄视口路径断行）及离线 E2E 验证 | 已交付（Phase 4） | `web/src/components/cluster/ClusterDeployTab.tsx`、`web/src/lib/api/operations.ts` | step07 `"playwright-parkui-offline-e2e"` |

---

## 6. Phase 5 · SQLite-first 集群配置中心、全局源、编排覆写与 `v2` 缓存隔离（`C46` ～ `C50`）

| 编号 | 领域 | 能力规格描述 | 状态 / 步骤 | 核心实现模块 | 绑定门禁脚本断言 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `C46` | D 空库制品盘点 | 彻底移除静态 `configs/inventory.yaml` 骨架；空库 `/api/v1/artifacts/status` 返回 `scope="empty"` 全零清单，缺版本集群返回 `scope="cluster_unconfigured"`，集群补齐 14 项版本后按 `cluster_id` 精确盘点与上传 | 已交付（Phase 5） | `src/daemon/routes/{artifacts,health}.rs`、`src/db/assets.rs` | step05 `"empty-artifacts-scope"` |
| `C47` | G/H 推荐版本预设与复制 | 集群配置作为 14 项组件版本单一事实源，支持创建集群时一键填充推荐版本或从已有集群复制版本、集群配置台一键填充推荐版本，以及全局下载源覆写与官方默认回退 | 已交付（Phase 5） | `src/daemon/routes/{clusters,settings}.rs`、`src/inventory/loader.rs`、`web/src/pages/SettingsPage.tsx` | step04 `"cluster-version-preset-and-copy"` |
| `C48` | D 版本化 `v2` 缓存 | 单一 `v2/<arch>/...` 路径契约（二进制/归档/离线 `.deb`/摘要优先镜像 `.tar`）、跨集群私库 `cache_ready` 共享就绪判据与确定性旧扁平目录兼容回读（`legacy_path: true`） | 已交付（Phase 5） | `src/db/artifact_paths.rs`、`src/registry/{legacy_write,tar,mod}.rs`、`src/daemon/routes/artifacts.rs` | step09 `"v2-versioned-artifact-upload"` |
| `C49` | B/C 编排覆写与安全校验 | 官方编排资产 `asset_overrides` 覆写、单事务内存 `SnapshotAssetStore` 防撕裂、7-Playbook Overlay 全量编译 + `hosts.toml 0600` + `specs/images.yaml` 沙盒校验（禁 `tpl`/`include`/PEM）与一键恢复默认 | 已交付（Phase 5） | `src/playbook/validate.rs`、`src/daemon/routes/assets.rs`、`web/src/components/settings/OrchestrationAssetsTab.tsx` | step04 `"asset-override-validate-and-reset"` |
| `C50` | G 数据库平滑升级 | 存量 `SQLite` 数据库（Schema `0001`/`0002`）无损升级至 Migration `0003`，自动将旧绑定版本栈内联至集群最新版本并保留全部集群配置、加密凭据与历史作业 | 已交付（Phase 5） | `src/db/schema.rs`、`src/db/assets.rs`、`test/db_store_tests.rs` | step09 `"v12-sqlite-migration-upgrade"` |
