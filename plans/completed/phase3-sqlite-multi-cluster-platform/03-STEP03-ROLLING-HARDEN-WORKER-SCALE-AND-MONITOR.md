# 03 · Phase 3 · Step 03（Stage 3.3）：存量集群滚动加固（`harden`）、Worker 在线扩缩容与健康监测引擎

本步骤交付平台三大支柱中的「**部署后优化与存量加固**」与「**基础设施健康与漂移监测**」核心引擎（对应需求 **R07、R08**，能力 `C39`、`C40`）：新增 3 份官方只读生命周期剧本 `harden.yaml`、`scale-add.yaml`、`scale-remove.yaml`（内置资产总数由 25 份扩展至 28 份），并落地 `src/monitor/` 12 项黄金只读探针、量化健康评分、写锁避让定时调度器与结构化修复标签映射。本阶段合入 `main` 时既有 `step00` ～ `step08` 与新增单测全部全绿。

---

## 1. 跨分队职责与文件变更矩阵

| 负责角色 | 动作 | 文件路径 | 变更内容说明 |
| :--- | :---: | :--- | :--- |
| `orchestrator` | 修改 | [src/lib.rs](../../../src/lib.rs) / [Cargo.toml](../../../Cargo.toml) | 导出 `pub mod monitor;`；注册集成测试 `[[test]] name = "harden_and_scale_tests"` 与 `[[test]] name = "monitor_tests"` |
| `squad-engine` | 修改 | `src/db/assets.rs` | `BUILTIN_ASSETS` 注册 `playbooks/harden.yaml`、`playbooks/scale-add.yaml`、`playbooks/scale-remove.yaml`（共 28 份内置资产） |
| `squad-engine` | 新建 | `src/monitor/mod.rs` | `MonitorEngine` 门面、单集群单飞防重标记 `InspectRunning(cid)`、`ClusterLock(cid)` 占用检测与 `post_deploy` / `post_harden` 自动基线触发器 |
| `squad-engine` | 新建 | `src/monitor/probes.rs` | 12 项黄金基础设施只读探针实现（受控 SSH 并发 `Semaphore(8)`、单探针 `10s` 硬超时、单节点失联故障隔离） |
| `squad-engine` | 新建 | `src/monitor/scoring.rs` | `0..100` 权重扣分模型、健康等级判定（`healthy` / `warn` / `critical` / `unreachable`）及 `fix_kind`（`harden_tags` / `global_artifacts` / `manual`）映射表 |
| `squad-engine` | 新建 | `src/monitor/scheduler.rs` | 后台定时巡检循环（强制 `monitor_interval_s >= 300`，自动跳过 `monitor_enabled == 0` 或正持有 `ClusterLock` 的集群） |
| `squad-ops-qa` | 新建 | `configs/harden.yaml` | 存量运行中集群四阶段零中断带健康门滚动加固剧本（所有 `mode:` 字段严格加引号通过 `configs-guard.py`） |
| `squad-ops-qa` | 新建 | `configs/scale-add.yaml` | 面向新增 `kube_node`（Worker）节点的在线扩容剧本 |
| `squad-ops-qa` | 新建 | `configs/scale-remove.yaml` | 面向指定 `kube_node`（Worker）节点的安全排空、卸载与拓扑剔除剧本 |
| `squad-ops-qa` | 新建 | `test/harden_and_scale_tests.rs` | 静态编译展开 `harden` / `scale-add` / `scale-remove`，核验 `serial: 1`、健康门命令、`block/always uncordon` 补偿、全量 `kubectl --kubeconfig` 与非 Worker 扩缩容拒绝守卫 |
| `squad-ops-qa` | 新建 | `test/monitor_tests.rs` | 基于 Mock Connector 覆盖 12 项探针正常/漂移/超时失联分支、健康分计算、去重 `harden_tags` 输出与写锁占用跳过逻辑 |

---

## 2. 内置只读生命周期剧本规格

### 2.1 `configs/harden.yaml`：存量运行中集群四阶段滚动加固

针对直接重跑 [configs/deploy.yaml](../../../configs/deploy.yaml) 会引发的二进制 `ETXTBSY`、`etcd` `state: started` 不重启或无序并发重启失联、存量 `kube-apiserver.yaml` 未修补及 `kubelet` 并发重启风险，`harden.yaml` 采用以下四阶段带健康门设计：

1. **阶段零：法定人数预检、前置加密权限快照与主从角色探测**（`tags: ["always"]`）：
   - 在 `etcd[0]`（`run_once: true`）校验全集群 `etcdctl endpoint health` 全绿，随后在 `0700` 目录 `/var/backups/etcd` 下以 `umask 0077` 落盘变更前 `0600` 快照 `pre-harden-<ts>.db`；
   - 解析 `etcdctl endpoint status -w fields` 提取当前 Leader IP，通过 `register: etcd_leader_ip` + `set_global: true` 广播至 `.global.etcd_leader_ip`；
   - 在 `kube_control_plane` 探测当前绑定 `control_plane_endpoint` VIP 的主机名，通过 `register: vip_holder` + `set_global: true` 广播至 `.global.vip_holder`。
2. **阶段一：无中断底座与集群级插件幂等收敛**：
   - `tags: ["ntp"]`：按 `chrony` / `systemd-timesyncd` 互斥分支收敛内网授时源并核验 `NTPSynchronized=yes`；
   - `tags: ["baseline"]`：全节点幂等写入并 `sysctl --system` 加载 5 项脏页、连接队列与连接跟踪参数；若存在二进制升级，一律经临时路径校验后原子 `mv` 替换 inode，绝不向运行中二进制执行原地 `tar -xzf`；
   - `tags: ["coredns"]`：收敛 CoreDNS 跨节点 `topologySpreadConstraints`（`maxSkew: 1`、`DoNotSchedule`）与 `PodDisruptionBudget`；
   - `tags: ["openebs"]`：收紧 `ClusterRole/openebs-maya-operator`（剥离 `secrets`/`pods/exec`/`nodes/proxy`/`*`）并补齐 `local-retain` StorageClass；
   - `tags: ["metrics-server"]`：当 `addons.metrics_server` 开启时渲染并应用离线 `metrics-server.yaml`。
3. **阶段二：控制面两遍 `serial: 1` 带健康门滚动加固**：
   - **外部 `etcd` 滚动更新（`tags: ["etcd"]`）**：
     - **Pass 1（Followers，`hosts: etcd`，`serial: 1`）**：仅对 `ne .ip .global.etcd_leader_ip.stdout` 的 Follower 节点渲染 `/etc/systemd/system/etcd.service`（4G 配额、周期压缩、`LimitNOFILE=1048576`）；仅当 `etcd_unit.changed` 时执行 `daemon_reload: true` + `state: restarted`，并**强制轮询全集群 `etcdctl --endpoints={{ .etcd_endpoints_str }} endpoint health` 全部恢复健康（上限 `30 × 2s`）后**才允许进入下一台节点；
     - **Pass 2（Former Leader，`hosts: etcd`，`serial: 1`）**：对 `eq .ip .global.etcd_leader_ip.stdout` 的原 Leader 执行相同更新、重启与全员健康门禁；
     - **在线碎片回收与快照 Timer**：在首台 `etcd` 执行一次当前 Revision `etcdctl compact`，再按 Pass 1 → Pass 2 顺序逐台单点 `etcdctl defrag`，最后全节点幂等启用 `rtkk-etcd-snapshot.{service,timer}`（`0700` 目录、`UMask=0077`）。
   - **控制面 VIP 与 APIServer 滚动修补（`tags: ["kube-vip", "apiserver"]`）**：
     - 按 **Pass 1（`ne .inventory_hostname .global.vip_holder.stdout`，`serial: 1`）→ Pass 2（`eq .inventory_hostname .global.vip_holder.stdout`，`serial: 1`）** 顺序逐台渲染 `/etc/kubernetes/manifests/kube-vip.yaml`（租约 `15/10/2`）并幂等修补存量 `/etc/kubernetes/manifests/kube-apiserver.yaml`（缺失 `--enable-aggregator-routing=true` 时自动注入）；
     - 若任一静态 Pod 清单发生变更，本机强制轮询 `https://127.0.0.1:6443/readyz` 返回 `ok`（上限 `30 × 2s`）后方可放行下一台控制面。
4. **阶段三：数据面 Cilium KPR/LRP 切换与 Kubelet `always uncordon` 滚动重启**：
   - **Cilium 与 NodeLocalDNS 收敛（`tags: ["cni", "nodelocaldns"]`）**：首控通过 `downloads://` 下发离线 `helm` 与 `cilium-chart.tgz` 渲染 `/etc/kubernetes/addons/cilium.yaml`（`0600`）并 `kubectl apply`；当 `cilium-values.yaml` 发生变更（如 `tunnel → native` 或开启 KPR/LRP）时自动执行 `rollout restart ds/cilium deploy/cilium-operator` 与 `rollout status --timeout=180s`，等待 `crd/ciliumlocalredirectpolicies.cilium.io` `Established` 后应用 LRP 模式 `nodelocaldns.yaml`；随后删除 `ds/kube-proxy cm/kube-proxy`，并在全集群 `k8s_cluster` 节点清理残留 `KUBE-*` iptables 链、`nodelocaldns` dummy 网卡及（当 `routingMode == "native"` 时）残留 `cilium_vxlan` 接口。
   - **Kubelet 分档 `.conf` 滚动生效（`tags: ["kubelet"]`，`hosts: k8s_cluster`，`serial: 1`）**：
     - 幂等更新 `kubelet.service`（确保携带 `--config-dir=/etc/kubernetes/kubelet.conf.d`）与 `/etc/kubernetes/kubelet.conf.d/90-rtkk-tuning.conf`；
     - 仅当单元或 drop-in 发生变更时，进入事务型 `block / always` 结构：
       - `block`：委托 `first_control_plane` 执行 `kubectl --kubeconfig=/etc/kubernetes/admin.conf cordon {{ .inventory_hostname }}` → 本机 `systemctl daemon-reload && systemctl restart kubelet` → 轮询该节点 `Ready` 状态恢复 `True`（上限 `30 × 2s`）；
       - `always`：**无论重启或就绪等待成功与否**，始终委托 `first_control_plane` 执行 `kubectl --kubeconfig=/etc/kubernetes/admin.conf uncordon {{ .inventory_hostname }}`，彻底杜绝异常中断遗留 `SchedulingDisabled` 不可调度孤岛节点。

### 2.2 `configs/scale-add.yaml` 与 `configs/scale-remove.yaml`：Worker 数据面在线扩缩容

严格遵守「控制面与外部 `etcd` 维持固定奇数拓扑、仅对 `kube_node` 执行在线弹性扩缩容」安全边界：

| 剧本 | 前置拓扑安全校验 | 标准执行流水线 |
| :--- | :--- | :--- |
| **`scale-add`** | 任务调用层先对比目标拓扑与已部署基线：若目标新增节点被放入 `etcd` 或 `kube_control_plane`，直接返回 `400 INVALID_ARGUMENT` 拒绝执行 | ① 首控校验集群健康并执行 `kubeadm token create --print-join-command --ttl 30m`（`register` + `set_global: true`，零日志泄漏敏感 token 明文摘要）；② 全集群节点幂等同步 `/etc/hosts` `# RTKK HOSTS` 区块；③ 仅对尚未初始化（`! -f /etc/kubernetes/kubelet.conf`）的 `kube_node` 节点执行 `debian13-preflight`、下发 `containerd`/CNI/`kubeadm`/`kubelet`、运行 `kubeadm join`、写入角色分档 `90-rtkk-tuning.conf`、等待节点 `Ready` 并通过 `backup://` 归档节点配置快照 |
| **`scale-remove`** | 请求参数显式传入 `target_hosts: Vec<String>`；服务层强校验每台目标节点均属于 `kube_node` 且**不属于** `kube_control_plane` 或 `etcd`，且缩容后集群至少保留 1 台可调度节点 | ① 首控执行有界排空 `kubectl --kubeconfig=/etc/kubernetes/admin.conf drain <node> --ignore-daemonsets --delete-emptydir-data --force --timeout=120s`；② 目标节点停止 `kubelet`/`containerd`，执行 `kubeadm reset -f`，清理 CNI/LRP/虚拟网卡/iptables 与 `/etc/kubernetes` `/var/lib/kubelet`；③ 首控执行 `kubectl --kubeconfig=/etc/kubernetes/admin.conf delete node <node> --ignore-not-found=true`；④ `SqliteStore` 自动写入一条 `source = 'scale'` 新配置修订剔除下线节点，并在剩余存活节点收敛 `/etc/hosts` |

---

## 3. 基础设施健康与漂移监测引擎（`src/monitor/`）

### 3.1 12 项黄金只读探针与评分/修复映射规格

每轮巡检通过 `Semaphore::new(8)` 限制并发 SSH 会话，每个探针包裹 `tokio::time::timeout(Duration::from_secs(10), ...)`；单台主机 SSH 失联时仅将该主机标记为不可达并继续其余节点探针：

| # | 探针编码（`code`） | 采集目标与只读命令 | 扣分权重与判定阈值 | `fix_kind` | `fix_target` |
| :---: | :--- | :--- | :--- | :---: | :--- |
| 1 | `NODE_READY_PRESSURE` | 全节点 SSH 连通 + 首控 `kubectl get nodes -o json` | 任一节点失联、`NotReady` 或 `Memory/Disk/PIDPressure=True` → `Fail`（`-30`） | `manual` | `[]` |
| 2 | `NTP_TIME_SYNC` | 全节点 `timedatectl show` 同步态与偏移微秒数 | `NTPSynchronized != yes` 或偏移 `> 500ms` → `Fail`（`-15`） | `harden_tags` | `["ntp"]` |
| 3 | `KERNEL_SYSCTL_DRIFT` | 全节点 `sysctl -n` 读取 5 项脏页/队列/conntrack 参数 | 任一参数偏离当前集群配置目标（或 `dirty_ratio != 0`） → `Warn`（`-8`） | `harden_tags` | `["baseline"]` |
| 4 | `ETCD_QUORUM_AND_DB` | `etcd` 组 `etcdctl endpoint status/health -w json` + 快照 timer | 成员不健康 → `Fail`（`-30`）；DB 体积 `> 75%` 配额、碎片率 `> 30%` 或缺快照 timer → `Warn`（`-12`） | `harden_tags` | `["etcd"]` |
| 5 | `PKI_CERT_EXPIRY` | 对账 SQLite `certificates` `not_after_ms` 与首控 `kubeadm certs check-expiration` | 剩余 `< 30 天` → `Fail`（`-25`）；`< 90 天` → `Warn`（`-10`） | `manual` | `[]` |
| 6 | `KUBE_VIP_HA_LEASE` | 控制面 VIP 绑定唯一性、静态 Pod 重启次数、`vip_leaseduration` | VIP 不可达 → `Fail`（`-25`）；`vip_leaseduration < 10` 或重启异常递增 → `Warn`（`-8`） | `harden_tags` | `["kube-vip"]` |
| 7 | `CILIUM_KPR_CLEANLINESS` | 首控 `ds/kube-proxy` 存在性 + 全节点 `iptables -t nat -S KUBE-SERVICES` | KPR 启用但残留 `ds/kube-proxy` 或 `KUBE-SERVICES` 链 → `Fail`（`-20`） | `harden_tags` | `["cni"]` |
| 8 | `DNS_COREDNS_LRP` | CoreDNS 副本跨节点分布、PDB 与 `nodelocaldns` `hostNetwork` / `cep` | LRP 开启仍 `hostNetwork: true` → `Fail`（`-15`）；CoreDNS 挤同节点或缺 PDB → `Warn`（`-8`） | `harden_tags` | `["coredns", "nodelocaldns"]` |
| 9 | `KUBELET_TUNING_DRIFT` | 全节点读取 `/etc/kubernetes/kubelet.conf.d/90-rtkk-tuning.conf` 比对角色组目标 | 缺失 drop-in 或预留/驱逐阈值偏离当前集群配置 → `Warn`（`-8`） | `harden_tags` | `["kubelet"]` |
| 10 | `OPENEBS_RBAC_AND_SC` | 首控读取 `ClusterRole/openebs-maya-operator` 与 `sc/local-retain` | 仍含 `*`/`secrets`/`pods/exec` 高危规则或缺失 `local-retain` → `Warn`（`-6`） | `harden_tags` | `["openebs"]` |
| 11 | `METRICS_API_AVAILABLE` | 当 `addons.metrics_server == true` 时查询 `APIService/v1beta1.metrics.k8s.io` | `Available != True` → `Warn`（`-6`）；未启用时记 `Pass` | `harden_tags` | `["metrics-server"]` |
| 12 | `ARTIFACTS_AND_REGISTRY` | 对账渲染后 `specs/images.yaml`、`<data_dir>/downloads/` 与私库 `/v2/` 探活 | 本地缺失必需离线包或私库鉴权探测失败 → `Warn`（`-6`） | `global_artifacts` | `[]` |

- **总分与状态聚合**：初始分 `100`，按触发项累减（下限 `0`）；若首控与全部节点均不可达则 `status = 'unreachable', score = 0`；否则存在任一 `Fail` 时 `status = 'critical'`（或 `score < 70`），仅存在 `Warn` 时 `status = 'warn'`，12 项全绿时 `status = 'healthy', score = 100`；完成后同步更新 `clusters.health_score`、`clusters.last_inspected_ms` 与（非运行态时）`clusters.status`。

### 3.2 按需巡检、变更后自动基线与写锁避让调度

1. **默认按需 + 变更后自动基线**：新建或导入集群默认 `monitor_enabled = 0`、`monitor_interval_s = 300`；每当集群的 `deploy` 或 `harden` 任务以 `succeeded` 结束并在释放 `ClusterLock(cid)` 后，`MonitorEngine` 自动异步触发一次 `trigger_source = 'post_deploy'` 或 `'post_harden'` 基线巡检。
2. **定时调度与写锁避让**：后台 `MonitorScheduler` 每 `30s` 扫描一次满足 `monitor_enabled == 1 AND configured == 1 AND now - last_inspected_ms >= monitor_interval_s * 1000` 的集群；若检测到该集群 `ClusterLock(cid)` 正被变更任务持有或 `InspectRunning(cid)` 已在执行，本轮静默跳过，绝不与滚动重启争抢连接或制造瞬态误报。

---

## 4. 对抗审查要点与 Stage 3.3 合流门禁

1. **`always uncordon` 故障注入断言**：`test/harden_and_scale_tests.rs` 对模拟节点注入 `restart kubelet` 非零退出码，断言引擎执行流必跑 `always` 块中的 `kubectl uncordon` 且最终将该任务标记为失败中止后续节点滚动（绝不带病滚完全集群）。
2. **控制面扩缩容硬拦截测试**：构造尝试通过 `scale-add` 增加第 4 台 `etcd` 或通过 `scale-remove` 下线 `kube_control_plane` 节点的输入，断言校验器在建立任何 SSH 连接前即刻拒绝。
3. **探针超时与写锁避让单测**：`test/monitor_tests.rs` 注入一台挂起 `60s` 的黑洞节点，断言单轮巡检在 `~10s` 内按超时收敛返回报告而不拖死调度器；并在持有 `ClusterLock(cid)` 期间断言定时巡检 0 次触发、手动巡检立即返回 `409 CONFLICT_ACTIVE_JOB`。
