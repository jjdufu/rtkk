# Phase 4（`v1.2`）实施总纲：节点零残留彻底还原与通用全栈深度清理（RTKK + 非 RTKK 发行版）

本目录承载 `rtkk` 面向 Debian 13（Linux 6.12 内核优先，兼容常见 Debian/Ubuntu 宿主机）构建「**托管集群 100% 零残留还原（`rtkk` 标准档案）+ 非 RTKK 外部发行版全栈深度清理（`universal` 通用档案）**」的分阶段工程实施契约。全部演进严格受 [IRON_RULES.md](../../IRON_RULES.md)、[MULTI_AGENT_TEAM_WORKFLOW.md](../../docs/MULTI_AGENT_TEAM_WORKFLOW.md) 与 [QUALITY_GATES_AND_VERIFICATION.md](../../docs/QUALITY_GATES_AND_VERIFICATION.md) 约束。

---

## 1. 目标边界与安全隔离定案

- **双档案职责划分**：
  1. **`rtkk` 标准档案（默认）**：彻底卸载并还原 RTKK 及标准 `kubeadm + containerd + Cilium v1.20.5 + 混部/独立外部 etcd` 写入目标节点的全部进程、深层嵌套挂载、内核态 eBPF（TCX / cgroup `bpf_link` / XDP / `clsact`）、策略路由（`200` / `2004` / `2005`）、虚拟网卡、双栈 VIP、防火墙链、Systemd 单元、sysctl / modprobe / NTP / `/etc/hosts` 托管配置与控制面集群证书状态，保证清理后原地重跑 `deploy` 一次通过。
  2. **`universal` 通用档案（显式可选）**：在 `rtkk` 档案基础上叠加机房复用主机常见的 9 类外部遗留栈清理（K3s、RKE2、MicroK8s、`apt/dpkg` 托管 K8s 包、CRI-O / `cri-dockerd`、Calico、Flannel / Antrea / Weave / Kube-Router、IPVS / `kube-proxy` `nftables` 表、可选持久卷与宿主机 Docker 彻底清空）。
- **五大默认保护边界**：
  1. **SSH 零断连**：任何防火墙剥离前强制将 `iptables` / `ip6tables` 的 `INPUT`、`FORWARD`、`OUTPUT` 默认策略置为 `ACCEPT`，严禁在默认 `DROP` 宿主机执行裸 `-F` 踢断会话。
  2. **宿主机自有容器运行时隔离**：未同时开启 `cleanup_profile == "universal"` 与 `purge_docker == true` 时，自动识别宿主机 Docker（`keep_docker="true"`，判定倾向保留），仅终止 `k8s.io` 命名空间任务与 shim，完整保留系统 `containerd`、`moby` 容器（如私库 Harbor）、`overlay`/`br_netfilter` 模块配置、`DOCKER*` / `ufw-*` 链及 Podman `/var/lib/containers`。
  3. **高危持久化数据默认保留**：节点本地 Etcd 快照目录（`etcd_snapshot_dir`）与 SQLite `backups` 表、本地持久卷目录（`openebs_base_path` 及 Longhorn / local-path / Rook）默认保留，仅由显式布尔开关解锁删除；用户可配置路径一律经 `safe_rm_dir` 子树黑名单与三级深度守门。
  4. **物理块设备零破坏**：严禁对任何裸块设备、分区或 LVM 卷执行 `wipefs`、`dd`、`mkfs`。
  5. **Daemon 宿主机零删除**：全部删除动作仅在受控节点执行；`cleanup.yaml` 与 `deploy.yaml` 不含任何 `hosts: localhost` 或 `delegate_to: localhost` 的文件删除任务，无盘 `AssetStore` 模式下 Daemon 宿主机不存在 `pki_dir` 暂存目录。

---

## 2. 源码交叉核验与八项关键架构定案

对照代码库真实存储模型、编排引擎 DSL 与并发锁边界完成独立核验，锁定以下八项核心架构设计：

| 序号 | 耦合模块 | 潜在边界隐患 | 源码核验结论与锁定工程设计 |
| :---: | :--- | :--- | :--- |
| **1** | **拓扑组持久性** | 预设创建（`single`/`ha3`）与 WebUI 结构化保存仅写入 `kube_control_plane`、`kube_node`、`etcd` 三个角色键，未持久化 `k8s_cluster` | 核验 [src/daemon/routes/clusters.rs](../../src/daemon/routes/clusters.rs) `apply_topology_preset`、[web/src/components/cluster/ClusterConfigTab.tsx](../../web/src/components/cluster/ClusterConfigTab.tsx) `mutateHostsAndRoles` 与 [src/playbook/helpers.rs](../../src/playbook/helpers.rs) `resolve_play_hosts`：缺失 `k8s_cluster` 时 `hosts: k8s_cluster` 报 `no hosts matched unknown target` 阻断，且 `has` 对非数组返回 `false`。**锁定设计**：[src/inventory/resolver.rs](../../src/inventory/resolver.rs) 扁平与层级双解析路径在**合并 `role_vars` / 组变量之前**合成 `k8s_cluster = kube_control_plane ∪ kube_node` 有序并集（保留 `k8s_cluster` 组变量继承），并无条件保底空组。 |
| **2** | **无盘 PKI 桥接与命名空间** | 无盘模式下 `fetch.rs` / `copy.rs` 硬拒 `./pki/*`，`deploy.yaml` Play 3 无条件 `fetch ./pki/etcd/ca.pem`，任何拓扑的 Daemon `deploy` 均在 Etcd PKI 阶段中断；Cilium CA 默认推导为 `kubernetes/ca`，与桥接后的 K8s CA 撞唯一索引 | 核验 [src/tasks/fetch.rs](../../src/tasks/fetch.rs)、[src/tasks/copy.rs](../../src/tasks/copy.rs) 与 [src/tasks/gen_cert.rs](../../src/tasks/gen_cert.rs) `derive_logical_cert_path`：① 建立 `./pki/<ns>/<file>`（及 `pki_dir` 前缀）向 `pki://` / `cert://` 的受控内存映射，`sa.pub` 以非 X.509 公钥元数据入库，PKI 列表接口仅返回 X.509 行；② Cilium CA / Hubble 显式 `logical_path: "cilium/*"`；③ `apiserver-etcd-client` 显式 `logical_path: "etcd/apiserver-etcd-client"` 与 `root_logical_path: "etcd/ca"`，与桥接路径同行收敛。该桥接独立先行合入。 |
| **3** | **Playbook `Play` DSL 与标签继承** | `Play` 结构体不含 `when`、`delegate_to`、`run_once`、`tags` 字段且未开启 `deny_unknown_fields`；外层 `block` 直接命中 `tag_filter` 时子任务无条件全量执行 | 核验 [src/playbook/model.rs](../../src/playbook/model.rs) 与 [src/playbook/engine.rs](../../src/playbook/engine.rs) `execute_block`：**锁定设计**：`cleanup.yaml` Play 2 与 `deploy.yaml` Play 0b（`hosts: etcd`）统一使用单层外包 `block:` 任务承载 `Task.when: 'not (has .inventory_hostname .groups.k8s_cluster)'`，外层 `block` 不挂 `stageN` 标签，阶段标签逐条标注于子任务；`cleanup.yaml` 仅使用 `stage1`～`stage6` 标签，不设全剧公共标签。 |
| **4** | **PKI `custom/*` 隔离与重装换证** | 全删 `certificates` 表会销毁用户签发的 `custom/*` 私库证书；`deploy(force_reinstall)` 混入局部 `tags` 或经 `inventory.vars` 注入会在活集群重签 CA | 核验 [src/daemon/routes/pki.rs](../../src/daemon/routes/pki.rs) 与 [src/daemon/routes/operations.rs](../../src/daemon/routes/operations.rs)：① 删证仅存在于 `FinalizeClusterCleanup` 事务，采用大小写精确的 `logical_path NOT GLOB 'custom/*'`；② `force_reinstall` 仅接受 JSON `Bool`，`deploy` 携带非空 `tags` 时，请求 `extra_vars` 或合并后 `inventory.vars` 中任一 `force_reinstall` 为真即返回 `400`；剧本运行前不删证，由 `gen_cert` 按 `force_reinstall` 动态切换 `state: "always"` 原地重签。 |
| **5** | **全量收尾条件与巡检回写** | 节点清理失败被 `ignore_errors` 吞没时剧本仍返回 `Ok` 并误触发清库；在途定时巡检在清理复位后落库会覆盖 `clusters.status` | 核验 [src/playbook/engine.rs](../../src/playbook/engine.rs)、[src/daemon/jobs.rs](../../src/daemon/jobs.rs)、[src/monitor/mod.rs](../../src/monitor/mod.rs) 与 [src/db/writer.rs](../../src/db/writer.rs)：① `cleanup.yaml` 任务不设 `ignore_errors`，Stage 5 与 Play 2 验收以 `failed_when: 'ne .stdout "CLEAN"'` 判定，主机失联或残留即令剧本返回 `Err`；② 仅当 `tags` 为空且剧本成功时在 `ClusterLock(cid)` 锁内执行 `finalize_cluster_cleanup`；③ 巡检保持单向避让写锁（与 `IRON_RULES.md` 及 `API_CONTRACT.md` 一致），`exec_create_inspection` 对 `trigger_source = 'scheduled'` 且 `monitor_enabled = 0` 的集群仅写巡检记录、不回写集群健康摘要。 |
| **6** | **宿主 Docker 与系统 `containerd` 切换** | 保留 Docker 切回发行版系统 `containerd` 时，遗留 RTKK `version = 3` `config.toml` 或盲删 `/usr/local/bin/runc` 会导致宿主机容器异常 | 核验 [configs/templates/containerd-config.toml.gtmpl](../../configs/templates/containerd-config.toml.gtmpl)：`keep_docker` 以 `command -v dockerd` 或 `docker.{service,socket}` 单元存在判定；存在 `/lib` 或 `/usr/lib` 系统单元时移除含 RTKK 特征的 `/etc/containerd/config.toml`（有备份则还原），仅在 `/usr/bin/runc` 或 `/usr/sbin/runc` 存在时删 `/usr/local/bin/runc`，`containerd config dump` 校验通过后重启并以 `systemctl is-active --quiet containerd` 复核，未就绪计入 Stage 5 残留。 |
| **7** | **双栈 VIP 提取与模板注入防护** | `control_plane_endpoint` 存在 IPv4 `192.168.26.30:6443`、IPv6 `[fd00::30]:6443`、裸 IPv6 `fd00::1:20` 与主机名形态；集群配置中的字符串经模板渲染直接嵌入 `/bin/sh` 单引号 | 核验 [src/template/helpers/mod.rs](../../src/template/helpers/mod.rs)（提供 `b64enc`，无 Shell 转义函数）：节点脚本内全部用户可配置字符串统一以 `'{{ b64enc (default "" .<var>) }}'` 注入并经 `base64 -d` 解码；VIP 以 POSIX `case` 按「`[v6]:port` / `[v6]` / 多冒号裸 IPv6 / `host:port` / 无端口」五分支提取，校验 `vip != host_ip` 后按 `ip -o addr show` 反查真实前缀卸载。 |
| **8** | **存量集群 Cilium CA 迁移** | 已部署集群的 Cilium CA 存于 `kubernetes/ca`，`cilium/ca` 缺失时 `renew-certs` 无盘 `gen_cert` 报 `root CA 'cilium/ca' not found`，`deploy` 重新签发 Cilium CA 引发 Hubble 证书轮换 | 核验 [src/tasks/gen_cert.rs](../../src/tasks/gen_cert.rs) 根 CA 仅从 SQLite 读取：`cni-cilium` 与 `renew-certs.yaml` Stage 3 在 `gen_cert` 前探测节点 `/etc/kubernetes/pki/cilium/ca.{crt,key}`，存在即 `fetch` 至 `pki://cilium/ca#cert|key`，保持既有 Cilium CA 连续。 |

---

## 3. 能力追踪矩阵（`C43` ～ `C45`）

本阶段新增 3 项能力条目，于 Step 03 合流时登记至 [docs/standards/A7-REQUIREMENTS-TRACEABILITY.md](../../docs/standards/A7-REQUIREMENTS-TRACEABILITY.md) 并通过 [scripts/check_traceability.py](../../scripts/check_traceability.py) 双向核验：

| 编号 | 领域 | 能力规格摘要 | 归属文档 | 核心实现模块 | 单测与门禁断言绑定 |
| :---: | :--- | :--- | :--- | :--- | :--- |
| `C43` | G/C 契约、无盘桥接与状态收敛 | `k8s_cluster` 自动合成、`./pki/*` 无盘受控桥接与非 X.509 行过滤、`cleanup` 5 参数强类型白名单与标签约束、`force_reinstall` 组合校验、全量持锁状态复位（精确保留 `custom/*` 证书）与定时巡检防回写 | [01-STEP01](./01-STEP01-CONTRACT-DB-CLEANUP-AND-API-GUARD.md) | `src/inventory/resolver.rs`、`src/tasks/{fetch,copy,mod}.rs`、`src/db/{mod,writer}.rs`、`src/daemon/routes/{operations,pki}.rs` | `test/inventory_tests.rs`、`test/diskless_engine_tests.rs`、`test/db_store_tests.rs`、`test/daemon_core_tests.rs`；step06 `"cleanup-extra-vars-guard-and-state-reset"` |
| `C44` | E 节点零残留编排 | 角色隔离两段式六阶段 `cleanup.yaml`（`rtkk`/`universal` 双档案、`argv[0]` 精确进程查杀、`/proc/mounts` 编码态排序逆序卸载、Linux 6.12 零 `bpftool` 强依赖 Cilium eBPF 释放、保 SSH/Docker 防火墙原子剥离、`safe_rm_dir`、`b64enc` 变量注入、`CLEAN` 失败门控与 `systemd-run` 延迟重启）及 `deploy.yaml`、`cni-cilium`、`renew-certs.yaml`、`harden.yaml`、`scale-remove.yaml` 收敛 | [02-STEP02](./02-STEP02-SIX-STAGE-CLEANUP-AND-PLAYBOOK-CONVERGENCE.md) | `configs/{cleanup,deploy,scale-remove,renew-certs,harden}.yaml`、`configs/roles/cni-cilium/tasks/main.yaml` | `test/harden_and_scale_tests.rs`、`test/configs_render_tests.rs` |
| `C45` | H Park UI 深度清理工作台 | `ClusterDeployTab.tsx` 独立 `清理集群` 配置弹窗（`inventory.vars` 目录联动、`标准模式`/`通用模式`、4 项高危开关与五类托管备份提示、`下载归档`、`CLEANUP` 口令门禁、窄视口路径断行）及离线 E2E 验证 | [03-STEP03](./03-STEP03-PARKUI-CLEANUP-DIALOG-AND-GATE-VERIFICATION.md) | `web/src/components/cluster/ClusterDeployTab.tsx`、`web/src/lib/api/operations.ts` | step07 `"playwright-parkui-offline-e2e"` |

---

## 4. 分步方案索引与多代理 Worktree 协同编排

严格遵守铁律五（每次合入 `main` 均保持 [scripts/gate/all.sh](../../scripts/gate/all.sh) 全绿并输出 `ALL GATES PASS`）与 [scripts/check-write-scope.sh](../../scripts/check-write-scope.sh) 分队独占写入边界。合流顺序严格按依赖层级串行：`L0 → L1 → L2 → L3`，同层可并行开发、按表序合入。

| 步骤编号 | 依赖层级 | 方案文档 | 参与分队与 `WT_SLOT` | 交付范围 |
| :--- | :---: | :--- | :--- | :--- |
| **Step 01a** | **L0** | [01-STEP01](./01-STEP01-CONTRACT-DB-CLEANUP-AND-API-GUARD.md) §1 | `orchestrator`（`WT_SLOT=0`） | 更新 `API_CONTRACT.md`、`A1` 共享枚举表与 `web/src/lib/api/enums.ts` `CleanupProfile` |
| **Step 01b** | **L1** | [01-STEP01](./01-STEP01-CONTRACT-DB-CLEANUP-AND-API-GUARD.md) §2、§4.1 | `squad-engine`（`WT_SLOT=1`：`resolver`/`tasks`/`db`） | `k8s_cluster` 合成、`./pki/*` 无盘映射（独立先行合入）、`FinalizeClusterCleanup` 与定时巡检防回写 |
| **Step 01c** | **L2** | [01-STEP01](./01-STEP01-CONTRACT-DB-CLEANUP-AND-API-GUARD.md) §3、§4.2 | `squad-daemon`（`WT_SLOT=2`：`operations`/`pki`） | 5 参数白名单与标签约束、`force_reinstall` 组合校验、全量持锁收敛、PKI 列表非 X.509 行过滤 |
| **Step 02** | **L2** | [02-STEP02](./02-STEP02-SIX-STAGE-CLEANUP-AND-PLAYBOOK-CONVERGENCE.md) | `squad-ops-qa`（`WT_SLOT=3`：`configs/`） | 重构 `configs/cleanup.yaml`（2 Play + Stage 1~6），收敛 `deploy.yaml`、`cni-cilium`、`renew-certs.yaml`、`harden.yaml` 与 `scale-remove.yaml` |
| **Step 03** | **L3** | [03-STEP03](./03-STEP03-PARKUI-CLEANUP-DIALOG-AND-GATE-VERIFICATION.md) | `squad-web`（`WT_SLOT=1`：`web/src/`）+ `squad-ops-qa`（`WT_SLOT=2`：`test/`、`step06.sh`、`web/e2e/`）→ `orchestrator`（`A7` 收口） | 交付 `清理集群` 配置弹窗；补齐 `/bin/sh -n` 与用户态夹具单测、沙盒桩剧本收敛测试、`step06.sh` 正负例门禁、Playwright 离线测试与 `A7`（`C43`～`C45`）登记 |

```mermaid
flowchart TD
    C0["Step 01a 契约先行 (L0 · orchestrator)\nAPI_CONTRACT.md + A1 + enums.ts CleanupProfile"] --> S1E["Step 01b 引擎与存储底座 (L1 · WT_SLOT=1 · squad-engine)\nresolver k8s_cluster 合成 · fetch/copy ./pki 桥接 · FinalizeClusterCleanup · 定时巡检防回写"]
    S1E --> S1D["Step 01c 接口守卫 (L2 · WT_SLOT=2 · squad-daemon)\noperations.rs 白名单 + 标签约束 + 全量持锁收敛 · pki.rs 列表过滤"]
    S1E --> S2Q["Step 02 编排剧本闭环 (L2 · WT_SLOT=3 · squad-ops-qa)\ncleanup.yaml Stage 1..6 · deploy Play 0/0b · cilium 逻辑路径与迁移 · scale-remove Stage 2"]
    S1D --> S3W["Step 03a 前端弹窗 (L3 · WT_SLOT=1 · squad-web)\nClusterDeployTab.tsx 独立清理集群配置弹窗 + vars 目录联动"]
    S1D & S2Q --> S3T["Step 03b 单测与门禁 (L3 · WT_SLOT=2 · squad-ops-qa)\n/bin/sh 夹具实测 + 沙盒桩剧本收敛单测 + step06 正负例断言 + Playwright E2E"]
    S3W & S3T --> M["合流收口 (WT_SLOT=0 · orchestrator)\n登记 A7 C43..C45 -> G1 静态守卫 + G2 + scripts/gate/all.sh -> ALL GATES PASS"]
```

---

## 5. 零豁免安全与工程红线

1. **零新增第三方依赖与离线铁律**：全部 Linux 6.12 eBPF、挂载卸载、防火墙原子剥离与进程隔离均基于 Debian 13 基础 userland（`/proc`、`mawk`、`base64`、`iproute2`、`iptables-save`/`iptables-restore`、`systemd-run`）实现，不要求受控节点预装 `bpftool`；`Cargo.toml` 与 `web/package.json` 零新增依赖，SQLite Schema 零变更。
2. **受控路径参数防注入**：`POST /api/v1/clusters/{cid}/operations/run` 在 `playbook == "cleanup"` 时严格实施白名单拒绝（未知 `extra_vars` 键一律返回 `400 INVALID_ARGUMENT`），5 个清理开关以规范化值强制写入覆盖变量，`inventory.vars` 同名键不参与清理决策；节点脚本内用户可配置字符串统一经 `b64enc` 注入。
3. **清库前置门控**：SQLite 证书与备份的删除仅在「无 `tags` 全量运行 + 全部主机 Stage 5 / Play 2 验收输出 `CLEAN`」时于 `ClusterLock(cid)` 锁内执行。
4. **YAML 权限与 Rust/Web 零绕过静态守卫**：剧本内所有 `mode:` 字段加引号通过 [scripts/configs-guard.py](../../scripts/configs-guard.py)；Rust 代码零 `unwrap()`、零 `as` 强转、零索引切片、零无调用方代码（`dead_code = "deny"`）；前端零 `any`、零原生 `<select>` / `confirm()`，微文案全面符合 2–4 字动词/名词规范并通过 [scripts/web-guard.py](../../scripts/web-guard.py)。
