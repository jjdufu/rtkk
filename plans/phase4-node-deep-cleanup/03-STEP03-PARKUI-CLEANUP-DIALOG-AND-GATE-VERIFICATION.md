# 03 · Phase 4 · Step 03：Park UI 独立深度清理配置弹窗、三级门禁与实机验收矩阵

本步骤完成前端参数化深度清理交互闭环与全链路自动化门禁收口（对应能力 `C45` 及 `C43`～`C45` 验收）：在 [web/src/components/cluster/ClusterDeployTab.tsx](../../web/src/components/cluster/ClusterDeployTab.tsx) 落地符合 Park UI 与 Clean Craft 极简微文案标准的独立 `清理集群` 配置弹窗，并补齐无盘拓扑/PKI 单测、用户态 `/bin/sh` 夹具测试、沙盒桩剧本收敛测试、`step06.sh` 正负例门禁、Playwright 离线 E2E 与 `A7` 需求追踪矩阵。

---

## 1. 跨分队职责与文件变更矩阵

| 负责角色 | 动作 | 文件路径 | 变更内容说明 |
| :--- | :---: | :--- | :--- |
| `squad-web` | 修改 | [web/src/lib/api/operations.ts](../../web/src/lib/api/operations.ts) | 新增强类型 `CleanupExtraVars` 接口（绑定 `CleanupProfile` 与 4 项布尔开关），为 `ClusterDeployTab` 提供零 `any` 参数构造支持 |
| `squad-web` | 修改 | [web/src/components/cluster/ClusterDeployTab.tsx](../../web/src/components/cluster/ClusterDeployTab.tsx) | 在 `loadContext` 中从 `cfgRes.inventory["vars"]` 提取 `etcd_snapshot_dir` 与 `openebs_base_path`；将 `清理集群` 拆出为独立参数化 `Dialog`（`强制重装` 与 `缩容节点` 继续使用 `ConfirmModal`），支持双模式切换、4 项高危开关、`下载归档` 与 `CLEANUP` 口令门禁 |
| `squad-ops-qa` | 修改 | [test/inventory_tests.rs](../../test/inventory_tests.rs) / [test/diskless_engine_tests.rs](../../test/diskless_engine_tests.rs) | 覆盖 `k8s_cluster` 自动并集合成、`role_vars.k8s_cluster` 继承与仅含 `etcd` 拓扑的空组保底；无盘模式下 `./pki/*`（含 `etcd/ca.pem` 与非 X.509 `kubernetes/sa.pub`）的 `fetch` / `copy` 往返与 `..` 路径逃逸拦截 |
| `squad-ops-qa` | 修改 | [test/db_store_tests.rs](../../test/db_store_tests.rs) / [test/daemon_core_tests.rs](../../test/daemon_core_tests.rs) | 覆盖 `finalize_cluster_cleanup`（`NOT GLOB 'custom/*'`、`wipe_backups` 双分支、状态复位）、定时巡检防回写、PKI 列表非 X.509 行过滤、参数白名单与标签约束，以及沙盒桩剧本下全量 `cleanup` 与 `["stage5"]` 的状态收敛对比 |
| `squad-ops-qa` | 修改 | [test/harden_and_scale_tests.rs](../../test/harden_and_scale_tests.rs) / [test/configs_render_tests.rs](../../test/configs_render_tests.rs) | 覆盖 `cleanup.yaml`、`deploy.yaml` Play 0/0b、`scale-remove.yaml` Stage 2、`harden.yaml` 与 `renew-certs.yaml` 双渲染态全量 shell 脚本 `/bin/sh -n` 语法校验、§3.3 公共片段用户态夹具实跑及安全红线静态不变量断言 |
| `squad-ops-qa` | 修改 | [scripts/gate/step06.sh](../../scripts/gate/step06.sh) | 新增 `run_assertion "cleanup-extra-vars-guard-and-state-reset"` 端到端门禁断言 |
| `squad-ops-qa` | 修改 | [web/e2e/parkui-and-journey.spec.ts](../../web/e2e/parkui-and-journey.spec.ts) | 增补 `清理集群` 配置弹窗的键盘交互、模式联动（`标准模式` 隐藏 `宿主容器` 开关）、`CLEANUP` 口令激活态及 `<768px` 无溢出断言 |
| `orchestrator` | 修改 | [docs/standards/A7-REQUIREMENTS-TRACEABILITY.md](../../docs/standards/A7-REQUIREMENTS-TRACEABILITY.md) | 增设第 5 节登记 `C43` ～ `C45` 能力追踪条目，运行 `check_traceability.py` 完成双向闭合 |
| `orchestrator` | 修改 | [AGENTS.md](../../AGENTS.md) / [GEMINI.md](../../GEMINI.md) / [CLAUDE.md](../../CLAUDE.md) | 文档导航中 Daemon 路由条数与 `A4`（62 条）对齐，三文件第 4 行起逐字节同步 |

---

## 2. Park UI `清理集群` 独立弹窗与数据源闭环规格

严格遵循铁律三、[scripts/web-guard.py](../../scripts/web-guard.py) 与 Clean Craft 约束（零原生 `<select>` / `confirm()`，控件文案 2–4 字动词/名词，禁用 `点击`/`选择`/`按` 等操作词，占位符仅展示字面量）：

### 2.1 配置目录提取与状态初始化

在 `ClusterDeployTab.tsx` 的 `loadContext()` 中读取已请求的 `cfgRes`（`ClusterConfigResponse`）：
- 从 `cfgRes.inventory["vars"]` 安全提取非空字符串 `etcd_snapshot_dir`（未配置或为空时回退 `"/var/backups/etcd"`）与 `openebs_base_path`（未配置或为空时回退 `"/var/openebs/local"`）存入组件 state；
- 每次打开 `清理集群` `Dialog` 时重置表单状态为：`cleanupProfile = "rtkk"`、`wipeBackups = false`、`wipeStorageData = false`、`purgeDocker = false`、`rebootAfterCleanup = false`、`cleanupPhrase = ""`。

### 2.2 控件布局与微文案契约表

| 区域 | 组件原语 | 精确标签 / 文案 | 交互与状态联动规则 |
| :--- | :--- | :--- | :--- |
| **弹窗标题** | `Dialog` (`title`) | `清理集群` | 从 `更多运维操作` 下拉菜单触发打开 |
| **清理档案** | 双态 `rtkk-chip` 按钮组 | 标签：`清理模式`；选项：`标准模式`（`rtkk`）/ `通用模式`（`universal`） | 切换至 `标准模式` 时强制设置 `purgeDocker = false` |
| **灾备快捷入口** | `Button` (`secondary`, `sm`) | `下载归档` | 调用 `triggerBackupsArchiveDownload(clusterId)` 流式下载当前集群 SQLite 托管的全量加密备份包 |
| **高危开关 1** | `Switch` | 标签：`快照备份` | 描述列出节点快照目录（动态展示 `etcdSnapshotDir`）及平台托管的全部 5 类加密备份（含 `kubeconfig`、节点 PKI 与配置快照） |
| **高危开关 2** | `Switch` | 标签：`持久存储` | 描述列出本地持久卷目录（动态展示 `openebsBasePath`；`通用模式` 同步列出 `/var/lib/longhorn`、`/opt/local-path-provisioner`、`/var/lib/rook`） |
| **高危开关 3** | `Switch` | 标签：`宿主容器` | **仅在 `通用模式` 下渲染**；描述列出停禁宿主机 Docker 并清空 `/var/lib/docker` 与 `/etc/docker` |
| **高危开关 4** | `Switch` | 标签：`自动重启` | 描述列出洁净度验收通过后经系统定时器延迟 `5s` 异步重启节点 |
| **二次确认输入** | 受控 `<input>` (`font-mono-code`) | 标签：`确认口令`；占位符：`CLEANUP` | 仅当 `cleanupPhrase.trim() === "CLEANUP"` 且 `!submitting` 时启用底部 `清理集群` 按钮；`Escape` 关闭弹窗 |
| **底部操作栏** | `Button` (`secondary` / `danger`) | `取消` / `清理集群` | 提交强类型 `CleanupExtraVars` 至 `startPlaybookOperation(clusterId, { playbook: "cleanup", forks, extra_vars })` 并跳转 `/jobs/:id` |

- **窄视口路径断行**：弹窗内容容器限定 `w-full`，`Switch` 描述中的动态路径以 `break-all` 渲染，保证 `375px` 视口零横向溢出（[web/src/components/primitives/Switch.tsx](../../web/src/components/primitives/Switch.tsx) 根节点为 `inline-flex`，描述 `<span>` 默认不断词）。

---

## 3. 三级门禁自动化断言矩阵（G1 / G2 / G3）

### 3.1 G2 Rust 单元与集成测试断言

1. **拓扑合成与无盘 `./pki/*` 桥接单测（`inventory_tests.rs` & `diskless_engine_tests.rs`）**：
   - 构造仅含 `roles: { kube_control_plane: ["cp-1"], kube_node: ["wk-1"], etcd: ["etcd-1"] }` 与 `role_vars: { k8s_cluster: { probe_var: "x" } }` 的清单，断言 `groups["k8s_cluster"] == ["cp-1", "wk-1"]`、`cp-1` / `wk-1` 继承 `probe_var` 且 `etcd-1` 满足 `not (has .inventory_hostname .groups.k8s_cluster)`；仅含 `etcd` 角色的清单解析后 `groups["k8s_cluster"]` 为空列表；
   - 在无盘 `AssetStore` 模式下模拟首控 `fetch` `./pki/etcd/ca.pem`、`./pki/kubernetes/sa.pub`、`./pki/kubernetes/sa.key` 与从控 `copy` 分发，断言宿主机磁盘零 `./pki` 目录生成且文件内容字节级一致，同时断言 `./pki/../master.key` 越界路径被硬拒绝。
2. **存储收敛、巡检回写与接口守卫单测（`db_store_tests.rs` & `daemon_core_tests.rs`）**：
   - 在同一集群写入 `custom/registry-ca`、`etcd/ca`、`cilium/ca` 3 条证书与 `kubeconfig`/`pki` 备份记录，置集群为 `Healthy`（`score = 98, monitor_enabled = true`）：断言 `finalize_cluster_cleanup(cid, false)` 精确删除 `etcd/ca` 与 `cilium/ca`、保留 `custom/registry-ca` 与全部备份，并将集群重置为 `Configured`（`health_score = None, monitor_enabled = false`）；`finalize_cluster_cleanup(cid, true)` 进一步清空该集群 `backups`；
   - 复位后写入 `trigger_source = Scheduled` 的巡检，断言巡检记录存在而集群 `status` / `health_score` 不变；写入 `Manual` 巡检则正常回写；
   - 写入 `kubernetes/sa`（非 X.509，`not_after_ms = 0`）后调用 `GET /api/v1/clusters/{cid}/pki/certificates`，断言响应不含该行；
   - **沙盒桩剧本收敛测试**（测试名 `cleanup_full_run_converges_sqlite_and_preserves_custom_certs`）：初始化临时目录 `SqliteStore` 与 Daemon 后，经 `rusqlite::Connection::open(layout.db_path())` 将 `builtin_assets` 表中 `asset_path = 'playbooks/cleanup.yaml'` 的内容替换为单个 `hosts: k8s_cluster`、`shell: "true"`、`tags: ["stage5"]` 的桩剧本，集群节点配置 `ansible_connection: local`；经真实 HTTP `POST /api/v1/clusters/{cid}/operations/run` 先以 `tags: ["stage5"]` 运行并断言证书与集群状态不变，再以 `tags: []` 运行并断言 `custom/*` 保留、其余证书清空、集群复位为 `Configured`；
   - 断言 `cleanup` 的未知键、错误类型、`rtkk + purge_docker`、`tags: ["stage2"]` 与 `deploy` 的 `force_reinstall: "true"`、`tags: ["check"] + force_reinstall: true`、`inventory.vars.force_reinstall: true + tags: ["cni"]` 均返回 `400 INVALID_ARGUMENT`。
3. **全分支 `/bin/sh -n`、用户态夹具实测与安全红线断言（`harden_and_scale_tests.rs` & `configs_render_tests.rs`）**：
   - 分别在「默认 `rtkk`」与「`universal` + 全开关 `true` + IPv6 `[fd00::30]:6443`」上下文下渲染 `cleanup.yaml`、`deploy.yaml` Play 0/0b、`scale-remove.yaml` Stage 2、`harden.yaml` 与 `renew-certs.yaml` 的全部 `shell` 任务并喂入 `/bin/sh -n` 断言零语法错误；
   - **非 root 用户态 `/bin/sh` 夹具实跑**：
     1. 将含 `:INPUT DROP [0:0]`、`DOCKER-USER`、`ufw-before-input`、`KUBE-SERVICES`、`CILIUM_FORWARD` 与 `169.254.20.10` 规则的固定 `iptables-save` 样本喂入防火墙剥离 `awk` 脚本，断言输出 `:INPUT ACCEPT [0:0]`、完整保留 `DOCKER-USER` / `ufw-before-input` 且剔除全部 K8s/Cilium 链；空输入不调用 `iptables-restore`；
     2. 在临时目录调用 `safe_rm_dir`，断言对 `/`、`/var`、`/var/lib`、`/var/backups`、`/opt`、`/usr/local/bin`、`/home/u/x`、`/etc/kubernetes/pki` 及 `< 3` 级浅路径全部返回非 `0`，`keep_docker=true` 时拒绝 `/var/lib/containerd/x`，仅对临时沙盒三级子目录成功删除；
     3. VIP 五分支对 `192.168.26.30:6443`、`[fd00::30]:6443`、`[fd00::30]`、`fd00::1:20`、`api.example.com:6443` 分别输出 `192.168.26.30`、`fd00::30`、`fd00::30`、`fd00::1:20`、`api.example.com`；
     4. 挂载解码对 `/a\040b`、`/a\134040b` 分别还原为 `/a b`、`/a\040b`；
     5. 进程匹配器在命令行含 `-namespace k8s.io kubelet etcd` 字面量的 `/bin/sh -c` 自身进程下不输出自身 PID；
     6. 含单引号的 `control_plane_endpoint` 经 `b64enc` 注入后脚本语法与提取结果保持正确；
   - 静态断言 `cleanup.yaml` / `deploy.yaml` / `scale-remove.yaml` 无顶层 `Play.when`、无 `ignore_errors`（`cleanup.yaml`）、无 `hosts: localhost` / `delegate_to: localhost` 删除任务、无全剧公共 `cleanup` 标签、Play 2 外层 `block` 无标签、Stage 5 声明 `failed_when`、无 `nft flush ruleset` / `apt-get autoremove` / `wipefs`、无无界 `^lxc` 网卡匹配；`cni-cilium` 显式声明 `logical_path: "cilium/ca"`，`deploy.yaml` 与 `renew-certs.yaml` 显式声明 `logical_path: "etcd/apiserver-etcd-client"`。

### 3.2 G3 `scripts/gate/step06.sh` 端到端断言（`"cleanup-extra-vars-guard-and-state-reset"`）

在不触碰宿主机/CI 运行环境真实系统目录的前提下，于 `step06.sh` 沙盒 Daemon 完成全闭环校验：
1. **大纲与参数白名单 `400` 拦截**：
   - `GET /api/v1/playbooks/cleanup/outline` 返回 `200`，包含 2 个 Play 与 `stage1`～`stage6` 标签；
   - `POST .../operations/run` 传入 `{"playbook":"cleanup","extra_vars":{"pki_dir":"/etc"}}`、`{"playbook":"cleanup","extra_vars":{"wipe_backups":"yes"}}`、`{"playbook":"cleanup","extra_vars":{"cleanup_profile":"rtkk","purge_docker":true}}`、`{"playbook":"cleanup","tags":["nonexistent_noop_tag"]}`、`{"playbook":"deploy","extra_vars":{"force_reinstall":"true"}}` 以及 `{"playbook":"deploy","tags":["check"],"extra_vars":{"force_reinstall":true}}` 均返回 HTTP `400`（`.code == "INVALID_ARGUMENT"`），且 `step06-ops` 沙盒集群证书数量与监控状态保持不变；
2. **全量收敛正例**：在 `step06.sh` 内串联执行 `cargo test --test daemon_core_tests cleanup_full_run_converges_sqlite_and_preserves_custom_certs --locked -- --exact`，零宿主副作用完成 `["stage5"]` 不收敛、全量 `tags: []` 锁内删证、`custom/*` 证书保护与集群状态复位验证。

---

## 4. 全量封板命令序列与 Debian 13 实机双场景回归

### 4.1 本地三级门禁封板序列

```bash
source "$HOME/.cargo/env"
python3 scripts/lint-guard.py
python3 scripts/web-guard.py
python3 scripts/configs-guard.py
python3 scripts/docs-and-plans-guard.py
python3 scripts/check_routes.py
python3 scripts/check_traceability.py
bash scripts/check-write-scope.sh --self-test
bash scripts/gate/all.sh
```

### 4.2 Debian 13（Linux 6.12）实机三场景验收标准

1. **场景 A（同机运行自有 Docker / Harbor 的 RTKK 高可用集群零残留还原与重装）**：
   - 执行默认 `cleanup_profile: "rtkk"`：Stage 5 日志输出 `CLEAN`；节点无 `k8s.io` shim、无 `/var/lib/kubelet` 与 `/run/cilium/cgroupv2` 挂载、无 `/sys/fs/bpf/cilium`、无 `200`/`2004`/`2005` 策略路由；SSH 会话全程不断连，同机 Docker 容器与 `DOCKER*` 端口映射正常，系统 `containerd` 处于 `active`；SQLite 内 `custom/*` 私库证书保留而集群证书清空、状态回到 `configured`；Daemon 宿主机文件系统无任何删除；
   - 不重启节点直接再次触发 `playbook: "deploy"`：高可用多控制面无盘签发并分发新 PKI / `sa.pub`，Etcd / Control Plane / Cilium / NodeLocalDNS 一次部署全绿且 12 项巡检评分 `100`。
2. **场景 B（外部异构 K8s 残留主机 `universal` 深度净化）**：
   - 在含 K3s / `dpkg` `kubeadm` / Calico `tunl0` & `cali*` / Flannel `flannel.1` 遗留的复用主机执行 `cleanup_profile: "universal"`（`purge_docker: false`）：Stage 5 输出 `CLEAN`，外部单元、软件包、虚拟网卡与 `nft` 表全部清空，宿主机自有 Docker 与 Podman `/var/lib/containers` 零受影响。
3. **场景 C（残留与失联负例）**：
   - 清理期间令一台 Worker SSH 不可达，或在节点预置被占用的挂载点使 Stage 5 输出 `RESIDUE:*`：任务状态为 `failed`，`jobs.error` 记录失败主机，SQLite 证书、备份与集群状态均保持清理前原值，未调度重启。
