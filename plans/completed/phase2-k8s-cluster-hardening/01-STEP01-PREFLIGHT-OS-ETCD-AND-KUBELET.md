# 01 · Phase 2 · Step 01：节点准入 NTP、内核 `sysctl`、控制面 `kube-vip`/`etcd` 与 Kubelet 运行态加固

本步骤解决底座与控制面稳定性隐患（覆盖 **GAP-01、GAP-03、GAP-05、GAP-06、BUG-03、GAP-08**，对应能力 `C30`、`C31`），在不破坏 `4 GiB` 轻量验收节点与独立外部 `etcd` 拓扑兼容性的前提下，完成时间同步、VM 脏页回写、VIP 租约收敛、`etcd` 配额/压缩/加密权限快照及异构节点 Kubelet 资源预留加固。

---

## 1. 文件变更清单（`squad-ops-qa` 独占作用域）

| 动作 | 文件路径 | 变更内容说明 |
| :---: | :--- | :--- |
| 修改 | [configs/inventory.yaml](../../../configs/inventory.yaml) | 清空全部预置测试主机、虚构私库/VIP/DNS 地址与占位口令，收敛为干净空态拓扑骨架（`hosts: {}`、空角色列表、空凭据串），保留软件组件版本基线并增补 NTP、`sysctl`、`kube-vip`、`etcd`、Kubelet 默认调优变量 |
| 删除 | `configs/inventory.yaml.full` | 移除生产 `configs/` 目录下的实验室测试拓扑副本（6 节点 HA 测试样本统一迁入 `test/fixtures/`） |
| 修改 | [configs/roles/debian13-preflight/defaults/main.yaml](../../../configs/roles/debian13-preflight/defaults/main.yaml) | 补充 `ntp_servers: []`、`require_time_sync: false` 默认值 |
| 修改 | [configs/roles/debian13-preflight/tasks/main.yaml](../../../configs/roles/debian13-preflight/tasks/main.yaml) | 下发 `systemd-timesyncd` / `chrony` 内网授时源配置并校验 `NTPSynchronized` 状态 |
| 新建 | `configs/templates/kube-vip.yaml.gtmpl` | 统一抽取首/从控制面 `kube-vip` 静态 Pod 模板，租约参数化默认 `15 / 10 / 2` |
| 修改 | [configs/templates/etcd.service.gtmpl](../../../configs/templates/etcd.service.gtmpl) | 增加 `--quota-backend-bytes`、`--auto-compaction-mode`、`--auto-compaction-retention` 与 `LimitNOFILE=1048576` |
| 修改 | [configs/templates/kubeadm-config.yaml.gtmpl](../../../configs/templates/kubeadm-config.yaml.gtmpl) | `KubeletConfiguration` 补齐 `systemReserved`、`kubeReserved`、`evictionHard`、可选 `evictionSoft`、并行拉取与容器日志轮转 |
| 修改 | [configs/deploy.yaml](../../../configs/deploy.yaml) | Play 0 增补 `rtkk-etcd-snapshot.{timer,service}` 重装清理；Play 1 增补 5 项 `sysctl`；Play 3 部署可选 `rtkk-etcd-snapshot.{service,timer}`；Play 4/5 切换 `templates/kube-vip.yaml.gtmpl`、启用 `kubelet --config-dir=/etc/kubernetes/kubelet.conf.d`（落盘 `90-rtkk-tuning.conf`）及可选非 `root` kubeconfig 同步 |
| 修改 | [configs/cleanup.yaml](../../../configs/cleanup.yaml) | Play 1（`k8s_cluster`）与 Play 2（独立外部 `etcd`）同步停止并清理 `rtkk-etcd-snapshot.timer` 与 `rtkk-etcd-snapshot.service` |

---

## 2. 干净空态 `inventory.yaml` 骨架与新增变量契约

平台部署首次初始化时绝不预置任何虚构测试节点、内网地址或占位口令（所有环境专属地址与密码字段均置为空字符串 `""`，避免在 API/WebUI 产生虚假的 `"********"` 掩码或测试节点污染；仅保留组件默认版本号、默认集群子网与安全运行基线，供用户或 Agent 通过 `PATCH` / `PUT` 创建配置）：

```yaml
vars:
  ansible_user: "root"
  ansible_ssh_pass: ""
  registry:
    url: ""
    host: ""
    username: ""
    password: ""
    auth_basic: ""
    insecure: true
    scheme: "auto"
    harbor_project_public: true
    push_empty_policy: warn_ok
  control_plane_endpoint: ""
  vip_interface: ""
  dns_upstream: ""

  # Node time synchronization & preflight gate (GAP-01)
  ntp_servers: []
  require_time_sync: false

  # Kernel VM dirty page & network backlog baseline (GAP-06)
  sysctl_vm_swappiness: "1"
  sysctl_vm_dirty_background_bytes: "67108864"
  sysctl_vm_dirty_bytes: "268435456"
  sysctl_net_somaxconn: "32768"
  sysctl_nf_conntrack_max: "262144"

  # kube-vip control-plane ARP lease tuning (BUG-03)
  kube_vip_lease_duration: "15"
  kube_vip_renew_deadline: "10"
  kube_vip_retry_period: "2"

  # External etcd quota, auto-compaction, and encrypted-permission local snapshot timer (GAP-05)
  etcd_quota_backend_bytes: "4294967296"
  etcd_auto_compaction_mode: "periodic"
  etcd_auto_compaction_retention: "1h"
  etcd_limit_nofile: "1048576"
  etcd_snapshot_enabled: true
  etcd_snapshot_interval: "6h"
  etcd_snapshot_retention_days: 7
  etcd_snapshot_dir: "/var/backups/etcd"

  # Kubelet reservations, eviction, parallel pulls, and log rotation (GAP-03 / GAP-06)
  # Defaults fit >= 4 GiB nodes; override per role/host for 16G Masters or 48G/64G Workers
  kubelet_system_reserved_cpu: "200m"
  kubelet_system_reserved_memory: "256Mi"
  kubelet_system_reserved_ephemeral_storage: "1Gi"
  kubelet_kube_reserved_cpu: "200m"
  kubelet_kube_reserved_memory: "256Mi"
  kubelet_kube_reserved_ephemeral_storage: "1Gi"
  kubelet_eviction_hard_memory_available: "500Mi"
  kubelet_eviction_hard_nodefs_available: "10%"
  kubelet_eviction_hard_nodefs_inodes_free: "5%"
  kubelet_eviction_hard_imagefs_available: "15%"
  kubelet_eviction_soft_memory_available: ""
  kubelet_eviction_soft_grace_memory_available: "1m30s"
  kubelet_serialize_image_pulls: false
  kubelet_max_parallel_image_pulls: 3
  kubelet_container_log_max_size: "50Mi"
  kubelet_container_log_max_files: 5

  # Optional kubeconfig sync to non-root SSH login account on control planes (GAP-08)
  sync_login_user_kubeconfig: false

hosts: {}
roles:
  kube_control_plane: []
  kube_node: []
  etcd: []
  k8s_cluster: [kube_control_plane, kube_node]
```

---

## 3. 关键模块详细技术规格

### 3.1 内网 NTP 授时收敛与预检断言（GAP-01）

在 [configs/roles/debian13-preflight/tasks/main.yaml](../../../configs/roles/debian13-preflight/tasks/main.yaml) 新增两项任务：

1. **下发授时源配置**（`tags: ["preflight", "ntp"]`，`when: "not (empty .ntp_servers)"`）：
   - 采用严格 `if / elif` 互斥分支，防止双授时守护进程互相抢占停机：
     - **优先分支（`chrony`）**：若节点已安装或启用 `chrony.service` / `chronyd.service`（或存在 `chronyd` 可执行文件），幂等写入 `/etc/chrony/sources.d/99-rtkk-ntp.sources`（逐行 `server <addr> iburst`，`mode: "0644"`）并重启 `chrony` 服务，不调用 `timedatectl set-ntp true` 以免唤醒 `systemd-timesyncd` 挤停 `chrony`；
     - **回退分支（`systemd-timesyncd`）**：否则若节点存在 `/lib/systemd/systemd-timesyncd` 或 `/usr/lib/systemd/systemd-timesyncd`，幂等写入 `/etc/systemd/timesyncd.conf.d/99-rtkk-ntp.conf`（`[Time]\nNTP=<空格分隔地址>`，`mode: "0644"`），执行 `timedatectl set-ntp true` 并重启 `systemd-timesyncd`。
2. **时钟同步态核验**（`tags: ["preflight", "check", "ntp"]`，`changed_when: "false"`）：
   - 读取 `timedatectl show -p NTPSynchronized --value`；
   - 当 `require_time_sync` 为 `true` 时，在 Shell 内部执行确定性 `5 × 3s`（上限 `15s`）有界轮询（不使用任务级 `retries` 指数退避，避免等待放大至 `150s+`），仍未同步则打印 `timedatectl status` 到 `stderr` 并以非零退出码快速失败；当 `require_time_sync` 为 `false` 时仅输出状态诊断不阻断离线沙盒。

### 3.2 内核脏页与连接队列 `sysctl` 收敛（GAP-06）

在 [configs/deploy.yaml](../../../configs/deploy.yaml) Play 1（紧随 `modprobe nf_conntrack` 与既有 `ip_forward` / `inotify` 之后）追加 5 项幂等 `sysctl` 任务（统一落盘 `/etc/sysctl.d/99-kubernetes.conf`，`tags: ["preflight", "baseline"]`）：
- `vm.swappiness` = `{{ default "1" .sysctl_vm_swappiness }}`
- `vm.dirty_background_bytes` = `{{ default "67108864" .sysctl_vm_dirty_background_bytes }}`（先写后台回写阈值 `64 MiB`，再写前台阻塞阈值 `256 MiB`，自动清零内核默认 `dirty_ratio=10`）
- `vm.dirty_bytes` = `{{ default "268435456" .sysctl_vm_dirty_bytes }}`
- `net.core.somaxconn` = `{{ default "32768" .sysctl_net_somaxconn }}`
- `net.netfilter.nf_conntrack_max` = `{{ default "262144" .sysctl_nf_conntrack_max }}`

### 3.3 `kube-vip.yaml.gtmpl` 模板抽取与引导顺序锁定（BUG-03）

新建 `configs/templates/kube-vip.yaml.gtmpl`：
- 保留 `hostNetwork: true`、`hostAliases`（`127.0.0.1 -> kubernetes`）与 `/etc/kubernetes/super-admin.conf -> /etc/kubernetes/admin.conf` 挂载结构；
- 将三项租约参数化：
  ```yaml
  - name: vip_leaseduration
    value: '{{ default "15" .kube_vip_lease_duration }}'
  - name: vip_renewdeadline
    value: '{{ default "10" .kube_vip_renew_deadline }}'
  - name: vip_retryperiod
    value: '{{ default "2" .kube_vip_retry_period }}'
  ```
- **首/从控制面落盘时序铁律**：
  - 首控节点（`eq .inventory_hostname .first_control_plane`）：保持在 `kubeadm init` **之前**通过 `template` 模块渲染 `/etc/kubernetes/manifests/kube-vip.yaml`（`mode: "0644"`），确保 `kubeadm init` 拉起 `kubelet` 后第一时间在本地绑定 `<VIP>:6443` 供 `upload-config` 与 `upload-certs` 阶段完成握手；
  - 从控节点（`ne .inventory_hostname .first_control_plane`）：保持在 `kubeadm join --control-plane` 及 `cp -p /etc/kubernetes/admin.conf /etc/kubernetes/super-admin.conf` **之后**通过同一 `template` 模块渲染 `/etc/kubernetes/manifests/kube-vip.yaml`，消除两处 140 行重复内联 YAML。

### 3.4 `etcd` 配额压缩与 `0700`/`0600` 定时快照（GAP-05）

1. **`configs/templates/etcd.service.gtmpl`**：
   - `ExecStart` 追加：
     ```ini
       --quota-backend-bytes={{ default "4294967296" .etcd_quota_backend_bytes }} \
       --auto-compaction-mode={{ default "periodic" .etcd_auto_compaction_mode }} \
       --auto-compaction-retention={{ default "1h" .etcd_auto_compaction_retention }}
     ```
   - `LimitNOFILE={{ default "1048576" .etcd_limit_nofile }}`。
2. **定时快照 `systemd` 单元（Play 3，`hosts: etcd`）**：
   - 当 `etcd_snapshot_enabled` 非 `"false"` 时：
     - 创建快照目录 `{{ default "/var/backups/etcd" .etcd_snapshot_dir }}` 并强制权限 `0700`；
     - 写入 `/etc/systemd/system/rtkk-etcd-snapshot.service`（`UMask=0077`，使用每台 `etcd` 节点均具备的 `--cacert=/etc/ssl/etcd/ssl/ca.pem --cert=/etc/ssl/etcd/ssl/etcd.pem --key=/etc/ssl/etcd/ssl/etcd-key.pem` 对 `https://127.0.0.1:2379` 执行 `etcdctl snapshot save`，通过原子 `.tmp` 重命名落盘 `0600` 快照文件并按 `-mtime +{{ default 7 .etcd_snapshot_retention_days }}` 清理过期备份）；
     - 写入并启用 `/etc/systemd/system/rtkk-etcd-snapshot.timer`（`OnActiveSec=15m`、`OnUnitActiveSec={{ default "6h" .etcd_snapshot_interval }}`、`RandomizedDelaySec=5m` 错峰防 3 节点同秒写盘）。

### 3.5 Kubelet 预留/驱逐与异构节点 `kubelet.conf.d` 机制（GAP-03 / GAP-06）

1. **`configs/templates/kubeadm-config.yaml.gtmpl`**：
   - 在 `KubeletConfiguration` 文档补齐 `systemReserved`、`kubeReserved`、`evictionHard`、条件 `evictionSoft` / `evictionSoftGracePeriod`（当 `kubelet_eviction_soft_memory_available` 非空时渲染）、`serializeImagePulls`、`maxParallelImagePulls`、`containerLogMaxSize`、`containerLogMaxFiles`。
2. **异构规格节点 `.conf` 分档覆盖与引导后重载时序**：
   - Play 4 与 Play 5 的 `kubelet.service` 在 `ExecStart` 中追加 `--config-dir=/etc/kubernetes/kubelet.conf.d`（`register: kubelet_unit`），在 `kubeadm init` / `kubeadm join` 之前仅执行 `enabled: true` 与 `daemon_reload: true` 而不提前启动 `kubelet`；
   - 在 Play 4（首控 `kubeadm init` 与从控 `kubeadm join` 完成后）及 Play 5（工作节点 `kubeadm join` 完成后）创建 `/etc/kubernetes/kubelet.conf.d` 目录，渲染 `/etc/kubernetes/kubelet.conf.d/90-rtkk-tuning.conf`（遵循 Kubelet `dropinFileExtension = ".conf"` 规范，内含完整 `apiVersion: kubelet.config.k8s.io/v1beta1` 与 `kind: KubeletConfiguration` 头，`mode: "0644"`，`register: kubelet_dropin`）；
   - 配合 Step 04 [src/inventory/resolver.rs](../../../src/inventory/resolver.rs) 的扁平角色组变量合并机制，使 `inventory.yaml` 中针对 `<role>.vars`（如 `kube_control_plane` 16G Master、`kube_node` 48G/64G Worker）或 `hosts.<host>` 设置的分档参数精确覆盖全局 `cm/kubelet-config`，并在 `kubelet_unit.changed` 或 `kubelet_dropin.changed`（且 `/var/lib/kubelet/config.yaml` 已就绪）时触发 `kubelet` 重启生效。

### 3.6 非 `root` SSH 登录用户可选同步 `kubeconfig`（GAP-08）

在 Play 4 控制面节点（首控与从控 `admin.conf` 就绪后）新增可选任务（显式声明 `become: true`）：
- 触发条件：`and (ne (default "root" .ansible_user) "root") (ne (printf "%v" (default false .sync_login_user_kubeconfig)) "false")`
- 执行逻辑：通过 `getent passwd '{{ .ansible_user }}'` 动态提取第 3、4、6 字段（数字 `uid`、主组数字 `gid` 与真实家目录 `uhome`，严禁硬编码 `/home/<user>` 或假定组名与用户名相同），校验 `[ -n "$uhome" ] && [ -d "$uhome" ]` 后，用 `install -d -m 0700 -o "$uid" -g "$gid" "$uhome/.kube"` 与 `install -m 0600 -o "$uid" -g "$gid" /etc/kubernetes/admin.conf "$uhome/.kube/config"` 原子落盘，零中间态权限暴露。

---

## 4. 对抗审查要点（Verifier & RedTeam Checklist）

1. **租约不等式校验**：渲染 `kube-vip.yaml.gtmpl` 时必须满足 `leaseDuration > renewDeadline > retryPeriod`，默认 `15 > 10 > 2` 高于 client-go `10s` 请求超时基线。
2. **快照明文凭据保护**：核验 `rtkk-etcd-snapshot.service` 声明 `UMask=0077` 且备份目录权限为 `0700`，独立外部 `etcd` 拓扑（`etcd-1..3` 与 `cp-1..3` 控制面分离）下证书路径 `etcd.pem` 在所有 `etcd` 节点均存在。
3. **4 GiB 节点零误杀**：核验默认 `inventory.yaml` 渲染出的 `systemReserved.memory (256Mi) + kubeReserved.memory (256Mi) + evictionHard.memory.available (500Mi) = 1012Mi`，不会在 `4 GiB` VPS 验收节点引发 `MemoryPressure` 驱逐风暴。
