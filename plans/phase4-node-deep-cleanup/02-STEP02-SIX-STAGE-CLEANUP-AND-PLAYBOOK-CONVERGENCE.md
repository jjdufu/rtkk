# 02 · Phase 4 · Step 02：六阶段节点零残留清理流水线与编排剧本全链路收敛

本步骤根治节点清理中的孤儿 shim 锁挂载、Linux 6.12 Cilium eBPF 残留、共享 `containerd` 与宿主机 Docker 误伤、裸 `iptables -F` 踢断 SSH、Cilium/K8s CA 逻辑路径冲突、独立外部 `etcd` 漏清及 Daemon 宿主机本地删除等隐患（对应能力 `C44`），统一重构 [configs/cleanup.yaml](../../configs/cleanup.yaml)，并同步收敛 [configs/deploy.yaml](../../configs/deploy.yaml)、[configs/roles/cni-cilium/tasks/main.yaml](../../configs/roles/cni-cilium/tasks/main.yaml)、[configs/renew-certs.yaml](../../configs/renew-certs.yaml)、[configs/harden.yaml](../../configs/harden.yaml) 与 [configs/scale-remove.yaml](../../configs/scale-remove.yaml)。剧本运行语义依赖 Step 01b 的 `k8s_cluster` 合成与 `./pki/*` 桥接，按 L2 层级在其后合入。

---

## 1. 跨分队职责与文件变更矩阵

| 负责角色 | 动作 | 文件路径 | 变更内容说明 |
| :--- | :---: | :--- | :--- |
| `squad-ops-qa` | 重构 | [configs/cleanup.yaml](../../configs/cleanup.yaml) | 按 `k8s_cluster`（Stage 1~6）与独立外部 `etcd`（`Task.block` 条件隔离）两段式重构，支持 `rtkk` / `universal` 双档案、宿主 Docker 安全回切、`safe_rm_dir`、`b64enc` 变量注入、`CLEAN` 失败门控与 `systemd-run` 延迟重启；不含任何 Daemon 宿主机本地任务 |
| `squad-ops-qa` | 修改 | [configs/deploy.yaml](../../configs/deploy.yaml) | Play 0（`k8s_cluster`）对齐 Stage 2~4 节点还原逻辑；新增 Play 0b（`hosts: etcd` + 外层 `block` `when`）覆盖独立外部 `etcd`；全部 `gen_cert` 按 `force_reinstall` 动态切换 `state`；`apiserver-etcd-client` 显式逻辑路径；Play 9 不含本地 `pki_dir` 删除任务 |
| `squad-ops-qa` | 修改 | [configs/roles/cni-cilium/tasks/main.yaml](../../configs/roles/cni-cilium/tasks/main.yaml) / [configs/renew-certs.yaml](../../configs/renew-certs.yaml) | Cilium CA 与 Hubble 叶证书显式 `logical_path: "cilium/*"` 与 `root_logical_path: "cilium/ca"`；`gen_cert` 前探测节点既有 Cilium CA 并 `fetch` 入库；`renew-certs` `apiserver-etcd-client` 显式逻辑路径与 VIP 提取收敛 |
| `squad-ops-qa` | 修改 | [configs/harden.yaml](../../configs/harden.yaml) | VIP 持有者探测采用 §3.3 五分支 VIP 提取片段 |
| `squad-ops-qa` | 修改 | [configs/scale-remove.yaml](../../configs/scale-remove.yaml) | Stage 2（受 `has .inventory_hostname .scale_remove_targets` 约束）对齐 `rtkk` 档案 Worker 全量写入路径清理，同时保护同机自有 Docker 运行时 |

---

## 2. 存量缺口取证与非 RTKK 全景清理隔离矩阵

### 2.1 七类存量残留根治对照

| 隐患类别 | 仓库真实写入来源 | 根治手段 |
| :--- | :--- | :--- |
| **孤儿 shim 与嵌套挂载** | `containerd.service` 配置 `KillMode=process`；Cilium 挂载 `cgroup2fs` 至 `/run/cilium/cgroupv2` | 按 §3.3 进程匹配规则精确执行 `TERM -> 2s -> KILL`；`/proc/mounts` 以编码态排序逆序 `umount`（兜底 `umount -l`），先卸载 `/run/cilium/cgroupv2` 再删 `/run/cilium` |
| **Linux 6.12 Cilium eBPF** | [configs/roles/cni-cilium/tasks/main.yaml](../../configs/roles/cni-cilium/tasks/main.yaml) 部署 Cilium `v1.20.5`（TCX / cgroup `bpf_link` 固定于 `/sys/fs/bpf/cilium*`，含策略路由 `200`/`2004`/`2005`） | 零 `bpftool` 强依赖顺序释放：终止 `cilium*` 进程关 FD → 卸载 `/run/cilium/cgroupv2` → `rm -rf /sys/fs/bpf/cilium*` 归零引用计数 → 仅对挂载了 Cilium/BPF 过滤器的网卡移除 `clsact` 与 XDP → 清空 IPv4/IPv6 `200`/`2004`/`2005` 路由表与 `lookup` 规则 → 精确匹配 `^(lxc_health\|lxc[0-9a-f]+)$` 删除端点网卡（保护 `lxcbr0` 与 `veth*`） |
| **宿主机自有 Docker 耦合** | 宿主机自有 Docker（`moby` 命名空间，如同机部署 Harbor）共用 `containerd` 与 `runc` | 首部统一判定 `keep_docker`；仅用 `ctr -n k8s.io` 清理 K8s 容器，保留 `overlay`/`br_netfilter` 模块加载配置；按 §3.2 Stage 4 分流回切系统 `containerd` |
| **系统配置与用户凭据** | `modprobe` 持久化、[configs/harden.yaml](../../configs/harden.yaml) `99-rtkk-hardening.conf`、[configs/roles/debian13-preflight/tasks/main.yaml](../../configs/roles/debian13-preflight/tasks/main.yaml) NTP 片段、非 root `<uhome>/.kube` | 全量清理 `99-kubernetes.conf` / `99-rtkk-hardening.conf` / `*cilium*` 并 `sysctl --system`；仅在 `keep_docker == "false"` 时删 `br_netfilter`/`overlay`/`nf_conntrack` 模块配置；清理 `chrony`/`timesyncd` RTKK 托管文件并按需重启授时服务；保留 `/etc/resolv.conf` 基础 `nameserver`；清理 `/root/.kube`、`<uhome>/.kube`、`/tmp` 离线暂存包及 `.rtkk-tmp-*` |
| **防火墙断连与 Docker 断网** | 裸 `iptables -F` 在默认 `DROP` 主机踢断 SSH 并摧毁 `DOCKER*` / `ufw-*` 链 | 先对 `iptables` 与 `ip6tables` 设 `INPUT`/`FORWARD`/`OUTPUT` 为 `ACCEPT`，再以 `*-save` 落入临时文件、校验含 `COMMIT` 后经 `awk` 剥离 `KUBE-*`/`CILIUM_*`/`cali*`/`CNI-*`/`FLANNEL-*`/`WEAVE*` 链及引用 `cilium_*`/`nodelocaldns` 的规则并 `*-restore`；`nft` 仅精确删除 `kube-proxy\|kube_*\|k8s*\|cilium*\|calico*` 表 |
| **快照备份与业务持久卷** | `/var/backups/etcd`（`etcd_snapshot_dir`）与 [configs/templates/local-volume.yaml.gtmpl](../../configs/templates/local-volume.yaml.gtmpl) `/var/openebs/local`（`openebs_base_path`） | 默认保留；仅当 `wipe_backups` / `wipe_storage_data` 为 `true` 时经 `safe_rm_dir` 删除 |
| **Daemon 宿主机本地删除** | 存量 `cleanup.yaml` Play 1 末尾与 `deploy.yaml` Play 9 末尾以 `delegate_to: localhost` 执行 `rm -rf {{ default "./pki" .pki_dir }}` | 两处任务均不保留；无盘模式下 `./pki/*` 由 Step 01b 映射至 SQLite，Daemon 宿主机不存在暂存目录 |

### 2.2 `universal` 档案非 RTKK 外部组件隔离策略

| 外部组件栈 | 探测特征 | 标准还原动作 | 防误伤红线 |
| :--- | :--- | :--- | :--- |
| **K3s / RKE2** | `/usr/local/bin/{k3s,k3s-agent,rke2}-uninstall.sh`、`/usr/bin/rke2-uninstall.sh`、对应 systemd service | 优先执行官方卸载脚本释放内部挂载，随后兜底清理 `/etc/rancher`、`/var/lib/rancher`、`/run/k3s`、`/run/rke2`、`/usr/local/bin/k3s*` | 脚本不存在时静默跳过 |
| **MicroK8s** | `command -v snap` 且 `snap list microk8s` 成功 | `microk8s reset` → `snap remove --purge microk8s` | 不触碰其余 snap 软件包 |
| **`apt / dpkg` K8s 包** | `dpkg -s kubeadm kubelet kubectl kubernetes-cni cri-tools` | `apt-mark unhold` → `DEBIAN_FRONTEND=noninteractive apt-get -o DPkg::Lock::Timeout=120 purge -y`；清理 `/lib/systemd/system/kubelet.service*`、`/usr/lib/systemd/system/kubelet.service*`、`/etc/default/kubelet`、`/etc/crictl.yaml` | **严禁执行 `apt-get autoremove -y`** |
| **Calico / Flannel / Antrea / Weave / Kube-Router** | `vxlan.calico`、`wireguard.cali`、`cali*`、`flannel.1`、`flannel-v6.1`、`cni0`、`antrea-gw0`、`weave`、`kube-bridge`、`kube-dummy-if` | 删除上述虚拟网卡与 `/etc/calico`、`/var/lib/{calico,flannel,antrea,weave}`、`/run/flannel`；仅在检出 Calico 痕迹时卸载 `tunl0`；销毁 `^(cali\|KUBE-\|CILIUM)` `ipset` | 严禁通配删除 `veth*` 或物理网卡、默认路由 |
| **IPVS / `nftables`** | `kube-ipvs0`、`ipvsadm`、`nft list tables` | `ipvsadm --clear` + 删除 `kube-ipvs0`；精确删除 K8s/CNI 专属 `nft` 表 | **严禁执行 `nft flush ruleset`** |
| **CRI-O / `cri-dockerd` / Docker** | `crio.service`、`cri-docker.{service,socket}`、`docker.{service,socket}` | 停禁并清理 `crio` 与 `cri-dockerd`；仅在检出 CRI-O 且 `command -v podman` 不存在时删除 `/var/lib/containers`；仅当 `purge_docker == true` 时停禁并删除 `/var/lib/docker`、`/etc/docker`、`/run/docker*` 与 `docker0` | 保护 Podman 本地镜像与默认宿主机 Docker |
| **外部持久卷目录** | `/var/lib/longhorn`、`/opt/local-path-provisioner`、`/var/lib/rook` | 仅当 `wipe_storage_data == true` 时按固定字面路径删除 | 严禁触碰裸块设备与 LVM |

---

## 3. `configs/cleanup.yaml` 两段式角色隔离与六阶段详细规格

### 3.1 Play 拓扑、任务失败语义与标签规则

1. **Play 1（`hosts: k8s_cluster`）**：串联执行 Stage 1 ～ Stage 6，每个任务仅附加对应阶段标签（`["stage1"]` ～ `["stage6"]`），不设全剧公共标签，便于大纲预览与只读验收（`tags: ["stage5"]`）。
2. **Play 2（`hosts: etcd`）**：`Play` 结构无顶层 `when` 字段，`tasks:` 内放置**唯一外层 `block:` 任务**，该任务声明 `when: 'not (has .inventory_hostname .groups.k8s_cluster)'` 且不挂任何标签；`block` 内各子任务分别标注 `stage2` / `stage4` / `stage5` / `stage6`。仅针对未混部在 `k8s_cluster` 中的**独立外部 `etcd` 节点**执行：停禁 `rtkk-etcd-snapshot.{timer,service}` 与 `etcd.service`（`stage2`）→ 按 §3.3 进程匹配规则终止残留 `etcd` 进程（`stage2`）→ 删除 Etcd 单元、二进制（`/usr/local/bin/etcd*`）与数据证书目录（`/etc/etcd`、`/etc/ssl/etcd`、`/var/lib/etcd`），复位 RTKK sysctl / NTP / `/etc/hosts` 与 `/tmp` 暂存包，按 `wipe_backups` 调用 `safe_rm_dir` 清理 `etcd_snapshot_dir`（`stage4`）→ 独立 Etcd 洁净度验收（`stage5`）→ 按 `reboot_after_cleanup` 调度 `systemd-run` 5 秒异步重启（`stage6`）。
3. **任务失败语义**：全部任务不设 `ignore_errors`。Stage 1～4 脚本以 `set -u` 运行（不设 `-e`），单点卸载失败在脚本内部容错并以 `exit 0` 结束，SSH 失联与提权失败仍使任务失败；Stage 5 与 Play 2 验收任务声明 `failed_when: 'ne .stdout "CLEAN"'`，任一主机存在残留即令剧本返回 `Err`，阻断 Stage 6 重启与 SQLite 收敛。

### 3.2 Play 1 六阶段核心逻辑规范

- **Stage 1（外部发行版与包卸载）**：`when: 'eq (printf "%v" (default "rtkk" .cleanup_profile)) "universal"'`，依次执行 K3s/RKE2 卸载脚本、MicroK8s `snap remove --purge`、`dpkg -s` 检出包的 `apt-mark unhold` + `apt-get purge -y`。
- **Stage 2（服务停禁、进程查杀与逆序卸载）**：
  - 判定 `keep_docker` 后停禁 `kubelet`、`rtkk-etcd-snapshot.{timer,service}`、`etcd`（`universal` 追加 `k3s*`/`rke2*`/`crio`/`cri-docker*`，`purge_docker` 追加 `docker.{service,socket}`，`keep_docker == "false"` 追加 `containerd.service`）；
  - 执行 `kubeadm reset -f --cri-socket unix:///run/containerd/containerd.sock`；当 `keep_docker == "true"` 时通过 `ctr -n k8s.io` 杀除并移除全部 `k8s.io` 任务与容器；
  - 按 §3.3 进程匹配规则收集 `kube-*`、`kubelet`、`etcd`、`cilium-*` 以及 `k8s.io` 命名空间（或 `keep_docker == "false"` / cgroup 含 `kubepods`）的 `containerd-shim*`，执行 `kill -TERM` → `sleep 2` → 复查残留 `kill -KILL`；
  - 按 §3.3 挂载解码规则逆序执行 `umount "$mnt" 2>/dev/null || umount -l "$mnt" 2>/dev/null || true`，确保 `/run/cilium/cgroupv2` 在 Stage 4 删除 `/run/cilium` 前彻底卸载。
- **Stage 3（Linux 6.12 eBPF、策略路由、虚拟网卡、双栈 VIP 与原子防火墙复位）**：
  - 记录 `/sys/fs/bpf/cilium/devices/*` 关联网卡，若节点存在 `bpftool` 则先 `link detach`，随后 `rm -rf /sys/fs/bpf/cilium* /sys/fs/bpf/tc/globals/cilium_* /sys/fs/bpf/xdp/globals/cilium_*`；仅对含 Cilium/BPF 过滤器的网卡清理 `tc qdisc del dev "$dev" clsact` 与 `xdp off` / `xdpgeneric off`；
  - 清空 IPv4/IPv6 `200` / `2004` / `2005` 策略路由表与 `lookup` 规则；删除 `cilium_host`、`cilium_net`、`cilium_vxlan`、`cilium_geneve`、`cilium_health`、`nodelocaldns` 及 `^(lxc_health|lxc[0-9a-f]+)$` 接口（`universal` 叠加清理 Calico/Flannel/Antrea/Weave/IPVS 接口与 `ipset`）；
  - 按 §3.3 VIP 提取片段得到 `vip`，严格校验 `[ -n "$vip" ] && [ "$vip" != "$host_ip" ]`，从 `ip -o addr show` 反查真实 `ip/prefix` 精确 `ip addr del`；
  - 防火墙复位：双栈 `iptables` / `ip6tables` 先置 `INPUT`/`FORWARD`/`OUTPUT` 为 `ACCEPT`；仅在 `universal + purge_docker` 且 `keep_docker == "false"` 时全表 `-F`/`-X`，其余场景按 §2.1 落盘校验后原子剥离 K8s/CNI 链与 `nodelocaldns_ip` 规则；`nft` 仅删除 `kube-proxy|kube_*|k8s*|cilium*|calico*` 表。
- **Stage 4（文件系统、运行时分流、托管配置与高危开关）**：
  - 按 `keep_docker` 分流处理 `containerd`：
    - `keep_docker == "false"`：删除 `/etc/systemd/system/containerd.service`、`/usr/local/bin/{containerd*,ctr,runc}`、`/var/lib/containerd`、`/run/containerd`、`/etc/containerd`；
    - `keep_docker == "true"`：删除 `/etc/containerd/certs.d`；若存在 `/lib/systemd/system/containerd.service` 或 `/usr/lib/systemd/system/containerd.service`，移除 `/etc/systemd/system/containerd.service` 与 `/usr/local/bin/{containerd*,ctr}`（仅在 `/usr/bin/runc` 或 `/usr/sbin/runc` 存在时才删 `/usr/local/bin/runc`）；`/etc/containerd/config.toml` 含 RTKK 特征（`/etc/containerd/certs.d` 或 `pinned_images`）时恢复 `.orig` 备份或移除；系统 `containerd config dump >/dev/null 2>&1` 校验通过后执行 `systemctl daemon-reload && systemctl restart containerd`，并以 `systemctl is-active --quiet containerd` 复核；最后统一运行 `systemctl daemon-reload && systemctl reset-failed`；
  - 清理全部 K8s/Etcd/CNI 二进制、配置与日志目录、sysctl/NTP 托管片段、（仅 `keep_docker == "false"` 时）`/etc/modules-load.d/{br_netfilter,overlay,nf_conntrack}.conf`、`/root/.kube` 与非 root `getent passwd <ansible_user>` 对应的 `<uhome>/.kube`、`/etc/hosts` `# RTKK HOSTS` 标记块及 `/tmp` 离线暂存文件；
  - `wipe_backups` 与 `wipe_storage_data` 对用户可配置路径（`etcd_snapshot_dir`、`openebs_base_path`）调用 `safe_rm_dir`；`universal` 外部持久卷目录与 `purge_docker` 的 Docker 目录按固定字面路径删除。
- **Stage 5（洁净度验收）**：复查进程（§3.3 匹配规则，排除自身进程链）、`/proc/mounts`、虚拟网卡、`/sys/fs/bpf/cilium`、核心目录及 `keep_docker == "true"` 时系统 `containerd` 运行态，无残留输出 `CLEAN`，否则输出 `RESIDUE:<comma-list>`；任务声明 `failed_when: 'ne .stdout "CLEAN"'`。
- **Stage 6（可选异步延迟重启）**：`when: 'eq (printf "%v" (default false .reboot_after_cleanup)) "true"'`，通过 `systemd-run --unit="rtkk-cleanup-reboot-$$" --on-active=5s --timer-property=AccuracySec=1s systemctl reboot`（无 `systemd-run` 兜底 `shutdown -r +1`）脱离当前 SSH 会话安全重启。

### 3.3 公共 Shell 片段规范（Debian 13 `dash` + `mawk`）

`cleanup.yaml`、`deploy.yaml` Play 0/0b 与 `scale-remove.yaml` Stage 2 复用以下片段语义，全部脚本限定 POSIX `sh` 与 `mawk` 语法（禁用 `local`、`gensub`、GNU 正则扩展）。

1. **模板变量注入**：用户可配置字符串（`ip`、`ansible_user`、`control_plane_endpoint`、`vip_interface`、`etcd_snapshot_dir`、`openebs_base_path`）一律以 Base64 注入，杜绝单引号逃逸：
   ```sh
   b64d() { printf '%s' "$1" | base64 -d 2>/dev/null; }
   host_ip="$(b64d '{{ b64enc (default "" .ip) }}')"
   ep="$(b64d '{{ b64enc (default "" .control_plane_endpoint) }}')"
   ```
2. **VIP 五分支提取**：
   ```sh
   case "$ep" in
     \[*\]:*) vip="${ep#\[}"; vip="${vip%%\]*}" ;;
     \[*\])   vip="${ep#\[}"; vip="${vip%\]}" ;;
     *:*:*)   vip="$ep" ;;
     *:*)     vip="${ep%:*}" ;;
     *)       vip="$ep" ;;
   esac
   ```
3. **进程匹配**：遍历 `/proc/[0-9]*`，跳过 `$$`、`$PPID` 及沿 `/proc/<pid>/stat` 第 4 字段上溯的祖先进程链；以 `tr '\000' '\n' < "/proc/$pid/cmdline" | head -n 1` 取 `argv[0]` 后 `basename` 精确匹配目标二进制名；仅当 `basename` 为 `containerd-shim*` 时再以 `tr '\000' ' '` 展开参数检查 `-namespace k8s.io`。
4. **挂载解码**：以 `/proc/mounts` 第 2 字段的内核编码态过滤与 `sort -r` 排序（编码态不含换行，逐行读取安全），进入循环后才在 `mawk` 中按 `\040` → 空格、`\011` → 制表符、`\012` → 换行、`\134` → 反斜杠的顺序解码为真实路径（`\134` 最后解码，保证 `\134040` 还原为字面 `\040`）。
5. **`safe_rm_dir`**：
   ```sh
   safe_rm_dir() {
     p="$(realpath -m -- "$1" 2>/dev/null || true)"
     case "$p" in
       ""|/|/bin|/bin/*|/boot|/boot/*|/dev|/dev/*|/etc|/etc/*|/home|/home/*|/lib|/lib/*|/lib64|/lib64/*|\
       /proc|/proc/*|/root|/root/*|/run|/run/*|/sbin|/sbin/*|/sys|/sys/*|/usr|/usr/*|\
       /opt|/srv|/tmp|/mnt|/media|/var|/var/lib|/var/backups|/var/log|/var/log/*)
         echo "refuse: $p" >&2; return 1 ;;
     esac
     case "$p" in /*/*/*) ;; *) echo "refuse shallow: $p" >&2; return 1 ;; esac
     if [ "$keep_docker" = "true" ]; then
       case "$p" in /var/lib/docker|/var/lib/docker/*|/var/lib/containerd|/var/lib/containerd/*)
         echo "refuse runtime: $p" >&2; return 1 ;;
       esac
     fi
     rm -rf -- "$p"
   }
   ```
6. **`keep_docker` 判定**：`command -v dockerd >/dev/null 2>&1`，或 `systemctl list-unit-files docker.service docker.socket` 存在条目时置 `keep_docker="true"`；仅当 `cleanup_profile == "universal"` 且 `purge_docker == "true"` 时置 `"false"`；无 Docker 痕迹时置 `"false"`。

---

## 4. `deploy.yaml`、`cni-cilium` / `renew-certs.yaml`、`harden.yaml` 与 `scale-remove.yaml` 收敛

1. **[configs/deploy.yaml](../../configs/deploy.yaml) Play 0 / Play 0b 与 `force_reinstall` 原地换证**：
   - **Play 0（`hosts: k8s_cluster`）**：在 `force_reinstall == true` 时执行 `keep_docker` 感知服务停禁、§3.3 进程查杀与挂载逆序卸载（含 `/run/cilium`）、Cilium eBPF 与 `200`/`2004`/`2005` 策略路由清理、双栈 VIP 安全卸载及保 SSH/Docker 原子防火墙剥离（不含 `universal` 包卸载、备份/持久卷删除与重启）；
   - **Play 0b（`hosts: etcd`）**：单层 `block:` + `when: 'and (eq (printf "%v" (default false .force_reinstall)) "true") (not (has .inventory_hostname .groups.k8s_cluster))'`，停禁独立外部 `etcd` 节点的 `rtkk-etcd-snapshot.{timer,service}` 与 `etcd.service`，终止残留 `etcd` 进程并清空 `/etc/etcd`、`/etc/ssl/etcd`、`/var/lib/etcd`；
   - **`gen_cert` 动态重签策略**：`deploy.yaml` 与 `cni-cilium` 内全部 `gen_cert` 的 `state` 统一为 `'{{ if eq (printf "%v" (default false .force_reinstall)) "true" }}always{{ else }}ifnotpresent{{ end }}'`，仅在 Play 0 与 Play 1 成功后原地签发新 CA 与叶证书覆写 SQLite `certificates` 表；
   - **Etcd 客户端证书逻辑路径**：`Generate API server Etcd client certificate` 显式声明 `logical_path: "etcd/apiserver-etcd-client"` 与 `root_logical_path: "etcd/ca"`，与 `./pki/etcd/apiserver-etcd-client.pem` 桥接路径收敛为同一行；
   - **Play 9**：仅保留节点配置备份任务，不含 `pki_dir` 删除任务。
2. **[configs/roles/cni-cilium/tasks/main.yaml](../../configs/roles/cni-cilium/tasks/main.yaml) & [configs/renew-certs.yaml](../../configs/renew-certs.yaml) 证书命名空间隔离与连续性**：
   - Cilium CA 显式声明 `logical_path: "cilium/ca"`；Hubble Server 叶证书显式声明 `logical_path: "cilium/{{ .inventory_hostname }}-hubble-server"` 与 `root_logical_path: "cilium/ca"`，与 Kubernetes 根 CA（`kubernetes/ca`）物理隔离；
   - `cni-cilium` 在 Cilium CA `gen_cert` 前，于 `first_control_plane` 以 `test -s /etc/kubernetes/pki/cilium/ca.crt && test -s /etc/kubernetes/pki/cilium/ca.key && echo present` 探测（`register`），输出 `present` 时 `run_once` `fetch` 至 `pki://cilium/ca#cert` 与 `pki://cilium/ca#key`；
   - `renew-certs.yaml` Stage 3 在 `Verify Cilium CA exists` 之后、Hubble 叶证书 `gen_cert` 之前执行同样两条 `fetch`；`Re-issue kube-apiserver Etcd client certificate` 显式声明 `logical_path: "etcd/apiserver-etcd-client"` 与 `root_logical_path: "etcd/ca"`；VIP 持有者探测采用 §3.3 注入与五分支提取片段。
3. **[configs/harden.yaml](../../configs/harden.yaml) VIP 持有者探测**：`regexReplaceAll ":[0-9]+$"` 提取写法替换为 §3.3 注入与五分支提取片段。
4. **[configs/scale-remove.yaml](../../configs/scale-remove.yaml) Stage 2 下线 Worker 全路径收敛**：
   - 在 `hosts: kube_node`（`serial: 1`，`when: 'has .inventory_hostname .scale_remove_targets'`）中对齐 `rtkk` 标准档案 Worker 写入全集：判定 `keep_docker` 停禁 `kubelet`（及非 `keep_docker` 下的 `containerd`）→ `kubeadm reset -f` → §3.3 进程查杀 `k8s.io` shim 与 `cilium*` → §3.3 逆序卸载 `/var/lib/kubelet`、`/run/cilium`、`/run/netns/cni-*` → 清理 `/sys/fs/bpf/cilium*`、`clsact`/XDP、`200`/`2004`/`2005` 策略路由与 `cilium_*`/`nodelocaldns`/`^(lxc_health|lxc[0-9a-f]+)$` 网卡 → 保 SSH/Docker 原子剥离防火墙与 `nft` 表 → 按 `keep_docker` 分流还原或删除 `containerd` 单元/配置/目录 → 清理 `/usr/bin/{kubeadm,kubelet,kubectl,helm}`、`/etc/systemd/system/kubelet.service`、`/etc/kubernetes`（含 `kubelet.conf.d`）、`/var/lib/kubelet`、`/etc/cni`、`/opt/cni`、`/var/lib/cni`、`/var/lib/cilium`、`/run/cilium`、`/var/log/{pods,containers}`、RTKK sysctl/NTP 片段、（非 `keep_docker` 时）`modules-load.d` 及 `/etc/hosts` `# RTKK HOSTS` 块，最后执行 `systemctl daemon-reload && systemctl reset-failed`。
