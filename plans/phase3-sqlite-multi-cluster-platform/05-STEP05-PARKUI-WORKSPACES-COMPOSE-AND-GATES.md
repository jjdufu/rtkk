# 05 · Phase 3 · Step 05（Stage 3.4 Track B）：Park UI 多集群六大工作区、单卷容器交付与三级门禁原子收口

本步骤与 [04-STEP04](./04-STEP04-MULTICLUSTER-API-AND-PURE-DAEMON.md) 在 **Stage 3.4 合流波次**同步落盘并原子合入 `main`（对应需求 **R01、R03、R04**，能力 `C42`）：重构内嵌 Park UI 为「顶栏集群切换器 + 6 大零本地文件全托管工作区」，完成 Dockerfile / Compose / Debian 13 CI 构建脚本向单数据卷 `/data` 与纯 Daemon 参数的收敛，并同步更新 G1 静态守卫、全局记忆宪章与 `step00` ～ `step09` 全量端到端门禁。

---

## 1. 跨分队职责与文件变更矩阵（Stage 3.4 前端、容器与门禁部分）

| 负责角色 | 动作 | 文件路径 | 变更内容说明 |
| :--- | :---: | :--- | :--- |
| `orchestrator` | 修改 | [web/src/App.tsx](../../web/src/App.tsx) / [web/src/lib/api/enums.ts](../../web/src/lib/api/enums.ts) / [web/src/modules/registry.ts](../../web/src/modules/registry.ts) | 注入全局活跃集群上下文（`ActiveClusterProvider`），注册顶栏集群切换器与 6 大工作区导航路由，同步任务类型/巡检级别/修复类型强类型枚举 |
| `orchestrator` | 修改 | [scripts/lint-guard.py](../../scripts/lint-guard.py) / [scripts/check-write-scope.sh](../../scripts/check-write-scope.sh) | `PRINT_WHITELIST` 清理已删除的 `src/cli.rs` 与 `src/logging/progress.rs`（仅保留 `src/main.rs`、`src/args.rs`、`src/logging/mod.rs`）；`check-write-scope.sh` 将 `orchestrator` 入口由 `src/cli.rs` 切换为 `src/args.rs` |
| `orchestrator` | 修改 | [IRON_RULES.md](../../IRON_RULES.md) / [AGENTS.md](../../AGENTS.md) / [GEMINI.md](../../GEMINI.md) / [CLAUDE.md](../../CLAUDE.md) / [docs/QUALITY_GATES_AND_VERIFICATION.md](../../docs/QUALITY_GATES_AND_VERIFICATION.md) | 同步纯 Daemon 启动规范、分作用域读写锁规则、`<data_dir>` `0700`/`0600` 信封加密边界及 `step00`～`step09` 门禁矩阵（保持三份记忆文件第 4 行起字节级严格一致且 `< 24KB`） |
| `orchestrator` | 修改 | [ .github/scripts/release/debian13-build.sh](../../.github/scripts/release/debian13-build.sh) / [scripts/gate/lib.sh](../../scripts/gate/lib.sh) / [scripts/gate/all.sh](../../scripts/gate/all.sh) | 沙盒启动参数统一改为 `rtkk -l <log> --listen ... --data-dir ... --token-file ...`；`ACTIVE_GATES` 激活 `step00` ～ `step09` |
| `squad-web` | 新建 / 修改 | `web/src/components/ClusterSwitcher.tsx`、`web/src/lib/api/clusters.ts`、`web/src/hooks/useActiveCluster.ts` | 基于 `@ark-ui/react` `Select` / `Dialog` / `Menu` 实现顶栏多集群切换、新建集群、`.yaml` 导入创建、克隆集群与安全删除确认弹窗 |
| `squad-web` | 修改 / 新建 | [web/src/pages/OverviewPage.tsx](../../web/src/pages/OverviewPage.tsx)、`web/src/pages/ClusterStudioPage.tsx`（替代旧 `InventoryPage.tsx`）、[web/src/pages/TemplatesPage.tsx](../../web/src/pages/TemplatesPage.tsx)、[web/src/pages/ArtifactsPage.tsx](../../web/src/pages/ArtifactsPage.tsx)、[web/src/pages/OperationsPage.tsx](../../web/src/pages/OperationsPage.tsx)、[web/src/pages/PkiPage.tsx](../../web/src/pages/PkiPage.tsx) | 交付 6 大多集群工作区界面，全量覆盖加载、空态、错误重试与正常四态，Light/Dark 对比度 `>= 4.5:1`，`<768px` 视口零横向溢出 |
| `squad-ops-qa` | 修改 | [deploy/docker/Dockerfile](../../deploy/docker/Dockerfile) / [deploy/compose/config/compose.yml](../../deploy/compose/config/compose.yml) / [deploy/compose/lib/common.sh](../../deploy/compose/lib/common.sh) | 容器启动收敛为单数据卷 `/data`、`CMD ["--listen", "0.0.0.0:19912", "--data-dir", "/data"]`（可选挂载 `RTKK_MASTER_KEY_FILE`）与 `HEALTHCHECK CMD ["/usr/local/bin/rtkk", "--healthcheck", "http://127.0.0.1:19912/api/v1/health"]` |
| `squad-ops-qa` | 修改 / 新建 | [web/e2e/parkui-and-journey.spec.ts](../../web/e2e/parkui-and-journey.spec.ts)、`scripts/gate/step00.sh` ～ `scripts/gate/step08.sh`、新建 `scripts/gate/step09.sh`、[scripts/gate/vps-cluster-e2e.sh](../../scripts/gate/vps-cluster-e2e.sh) | 适配纯 Daemon 与多集群 API，新增 `step09.sh` 专项验收多集群隔离、SQLite 密文落盘、滚动加固/扩缩容、12 探针巡检与 `v0.0.7` YAML 一键导入 |

---

## 2. Park UI 多集群信息架构与微文案契约

严格遵守铁律三与 Clean Craft 规范：**零 `any`、零原生 `<select>` / `alert()` / `confirm()`、零外部字体/图标请求、全部数值/IP/端口/体积/耗时/倒计时列开启 `tabular-nums`、控件文案限定 2–4 字简练动词/领域名词、占位符仅展示字面格式示例**：

### 2.1 顶栏集群切换器（`ClusterSwitcher`）
- 基于 `@ark-ui/react` 原语展示当前集群名称、状态徽标与健康分（如 `96 分`）；
- 内置快捷动作：`新建集群`、`导入配置`（直接拖入或粘贴 `v0.0.7` / `v1.0` `inventory.yaml`）、`克隆集群`；
- 零集群初始态展示清晰单主动作空态（提示文本 `暂无集群`，主按钮 `新建集群`）。

### 2.2 六大工作区交互规格

| 侧栏导航名称 | 路由路径 | 核心视图与关键控件（全部 2–4 字简练标签） |
| :--- | :--- | :--- |
| **1. 集群总览** | `/overview` | **全局多集群态势卡片行**（各集群健康分、节点规模、运行中任务态）；**当前集群 12 项基础设施健康探针网格**（展示正常/告警/异常徽标、实测值 vs 基线值、耗时）；定时巡检开关（`定时巡检` + 周期秒数 `300`）；主操作按钮 `立即巡检` 与 `优化加固`（自动聚合巡检报告中 `fix_kind == "harden_tags"` 的去重标签带入执行面板） |
| **2. 集群配置** | `/studio` | **彻底消除「回退宿主机放文件或手改 YAML」的 4 类缺口**：① 拓扑预设与节点表 + **Master / Worker / etcd 角色组参数分档页签**（配置异构 16G Master 与 48G/64G Worker Kubelet 预留/驱逐）；② **SSH 私钥与私钥口令托管面板**（支持文本粘贴或本地文件读取直传 `secrets/ssh-key`，展示 12 位 SHA256 指纹徽标 `已托管`，只写不回显）；③ **私库 CA 证书托管面板**（直传 `secrets/registry-ca`）；④ **自定义清单编辑器**（在线增删、排序、开启 `gtmpl` 模板开关管理 `cluster_manifests`）；⑤ 顶部就绪缺项提示条、双栏修订历史 Diff 对比抽屉及 `保存配置`、`校验拓扑`、`探测主机`、`导出配置`、`回滚版本` |
| **3. 模板预览** | `/templates` | 目标节点切换（Ark UI `Select`），实时渲染并语法校验 8 份内置 `.gtmpl`、`images.yaml` 与当前集群已启用自定义清单，展示 `tabular-nums` SHA256 摘要 |
| **4. 制品与私库** | `/artifacts` | 顶部标识 `<data_dir>/downloads/` **多集群全局共享状态**与读写锁状态；提供浏览器大文件流式分块/直传 **`上传制品`**（离线二进制、`debian13-deps.tar.gz`、镜像 `.tar`）、`拉取制品`、`探测私库`、`推送私库` 与 Harbor 透明镜像映射管理 |
| **5. 部署与运维** | `/operations` | 五大生命周期动作卡片：`部署集群`（`deploy`）、`优化加固`（`harden`，支持勾选 `ntp`/`baseline`/`etcd`/`kube-vip`/`cni`/`nodelocaldns`/`coredns`/`kubelet`/`openebs`/`metrics-server` 标签）、`扩容节点`（`scale-add`，仅限新增 Worker）、`缩容节点`（`scale-remove`，Ark UI 模态框列出影响并确认 `取消` / `缩容`）、`清理集群`（`cleanup`，清理前提示 `下载归档`）；下方集成 SSE 实时事件流、节点统计矩阵与失败任务 `stderr` 定位器 |
| **6. 证书与备份** | `/pki` | 读取 SQLite `certificates` 呈现全集群 CA 与叶证书 `tabular-nums` 剩余有效天数倒计时、SAN 列表、`签发证书` 与 `校验链`（零私钥回显）；读取 `backups` 加密快照清单并提供 `下载归档`（`.tar.gz`）与 `导出凭据`（`kubeconfig`） |

---

## 3. G3 端到端门禁体系升级（`step00` ～ `step09` 全绿契约）

Stage 3.4 同步升级全部门禁脚本以对齐纯 Daemon 启动参数与多集群 REST API，确保 [scripts/check_traceability.py](../../scripts/check_traceability.py) 对 `C01` ～ `C42` 的断言校验 100% 闭合：

1. **存量门禁平滑升级（`step00.sh` ～ `step08.sh`）**：
   - `step00.sh`：验证纯 Daemon `rtkk --version`、`rtkk --healthcheck` 非运行态非零退出码、非法 `--listen` / 损坏 `--master-key-file` 快速失败，以及通过无盘 API + 本地 `localhost` 执行完成 99 年证书签发与双次幂等任务验证（保持 `C01`、`C07`、`C14` 断言名兼容）；
   - `step01.sh` ～ `step08.sh`：启动命令统一更新为 `rtkk --listen "127.0.0.1:${PORT}" --data-dir "${WORK_DIR}" --token-file "${TOKEN_FILE}"`，接口路径切换至 `/api/v1/clusters/${CID}/*`，并断言 `<data_dir>` 下**不存在** `configs/`、`pki/`、`rtkk_bak/`、`logs/jobs/` 磁盘残留目录；
   - `step07.sh`：Playwright 离线断网 E2E 完整覆盖顶栏集群切换器、新建/切换双集群、SSH 私钥+CA+自定义 Manifest 在线托管、6 大工作区键盘无障碍导航、Light/Dark `>= 4.5:1` 对比度、`<768px` 零横向溢出及单卷 `/data` Compose `:19912` 容器启停。
2. **新增 `scripts/gate/step09.sh`（Phase 3 `v1.0` 平台能力专项门禁，绑定 `C35` ～ `C42`）**：
   - `run_assertion "sqlite-wal-and-encrypted-at-rest"`：在沙盒启动 `rtkk`，通过 API 写入 SSH 私钥（含 passphrase）、登录密码、私库 CA、签发自定义 CA/叶证书并生成模拟加密备份；校验 `<data_dir>` 权限 `0700`、`rtkk.db` / `master.key` / `admin.token` 权限 `0600`，强制 WAL checkpoint 后直接扫描 `rtkk.db` 二进制字节，断言所有测试凭据与私钥特征明文零命中，同时验证更换错误 `master.key` 重启时进程拒绝启动；
   - `run_assertion "builtin-assets-reconcile"`：向 `rtkk.db` 的 `builtin_assets` 注入篡改 SHA256 与一条伪造废弃 `asset_path` 后重启 `rtkk`，断言启动对账事务自动修复官方资产内容并清除废弃条目；
   - `run_assertion "multicluster-lock-isolation"`：创建 `cls-a` 与 `cls-b` 两套集群，验证 `cls-a` 持有 `ClusterLock` 运行长任务期间：`DELETE /api/v1/clusters/{cls-a}` 与同集群写操作返回 `409 CONFLICT_ACTIVE_JOB`，而 `cls-b` 的配置修改、模板预览与并发只读制品任务 `200` 正常完成，且全局 `POST /api/v1/artifacts/upload` 在 `GlobalArtifactsRwLock` 保护下流式校验 SHA256 原子落盘；
   - `run_assertion "harden-and-scale-playbooks"`：通过 `GET /api/v1/playbooks/{name}/outline` 与沙盒执行验证 `harden`（按 `tags` 过滤）、`scale-add`、`scale-remove` 大纲解析，以及针对控制面/`etcd` 节点的非法扩缩容 `400` 拦截与配置修订 `rollback` 保密语义（回滚拓扑后原 `secret_fingerprints` 不丢失）；
   - `run_assertion "cluster-inspect-and-lock-avoidance"`：触发 `POST /api/v1/clusters/{cid}/inspections/run` 验证 12 项探针报告落库、`0..100` 评分与 `harden_tags` 输出，校验 `PATCH .../monitoring` 拒绝 `< 300s` 周期，并断言集群写锁占用期间手动巡检返回 `409`；
   - `run_assertion "v007-yaml-import-and-agent-curl"`：使用纯 `curl` 以 `Content-Type: application/x-yaml` 直接将 `test/fixtures/inventory-ha-sample.yaml` POST 至 `/api/v1/clusters`，断言一键生成已就绪集群（`configured == true`）、角色组变量完整保留、密码自动转入 `cluster_secrets` 加密且 `GET .../config/export` 输出纯净脱敏 YAML；脚本末尾输出 `GATE step09 PASS`。

---

## 4. Stage 3.4 原子封板检查清单（Release `v1.0` Gate）

合入 `main` 前必须在同一集成分支依次跑通并留存真实终端输出：
1. `python3 scripts/lint-guard.py && python3 scripts/web-guard.py && python3 scripts/configs-guard.py && python3 scripts/docs-and-plans-guard.py && python3 scripts/check_routes.py && python3 scripts/check_traceability.py` 全绿；
2. `bash scripts/check-write-scope.sh --self-test` 全绿；
3. `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps --locked`、`cargo test --workspace --locked` 零告警全通过；
4. `cd web && npm run typecheck && npm run build` 零错误完成静态离线打包；
5. `bash scripts/gate/all.sh` 串联 G1 + G2 + G3（`step00` ～ `step09`）末行输出 `ALL GATES PASS`。
