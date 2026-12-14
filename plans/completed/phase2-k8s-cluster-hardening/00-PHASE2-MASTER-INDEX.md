# Phase 2 实施总纲：Kubernetes `v1.37.2` 集群审计根治、Cilium KPR/LRP 数据面收敛、干净空态与 Agent cURL 自动化

本目录承载面向 13 节点 Debian 13 / Kubernetes `v1.37.2` 集群（3 Master `host-p31~33` + 10 Worker `host-p40~49`，同二层 `192.168.26.0/24` / `1GbE`，VIP `192.168.26.30:6443`，外部 `etcd 3.7.4` / `containerd 2.4.2` / `Cilium v1.20.5` / `kube-vip v1.3.2` / `nodelocaldns 1.27.1` / `OpenEBS LocalPV 4.6.0`）实测审计结论及平台化交付底座要求制定的 Phase 2 双轨实施方案：**Track A（`rtkk` 源码、离线模板根治、平台部署干净空态与 Agent 全链路 `curl` 自动化，Step 01 ～ Step 04，`C30` ～ `C34`）** 与 **Track B（13 节点存量集群零业务窗口分阶段热修 Runbook）**。全部演进严格受 [IRON_RULES.md](../../../IRON_RULES.md)、[MULTI_AGENT_TEAM_WORKFLOW.md](../../../docs/MULTI_AGENT_TEAM_WORKFLOW.md) 与 [QUALITY_GATES_AND_VERIFICATION.md](../../../docs/QUALITY_GATES_AND_VERIFICATION.md) 约束。

---

## 1. 源码交叉核验与五项关键架构修正

在将审计报告转化为工程方案前，对照 `rtkk` 真实源码与 Kubernetes `v1.37.2` / Cilium `v1.20.5` / OpenEBS `4.6.0` 机制完成独立核验，确立以下五项防故障设计修正：

| 序号 | 关联编号 | 审计报告原始假设 / 隐患 | 源码核验结论与锁定设计 |
| :---: | :---: | :--- | :--- |
| **1** | **BUG-03** | 认为首控 `kube-vip.yaml` 早于 `kubeadm init` 落盘导致重启，建议延后落盘 | [configs/deploy.yaml](../../../configs/deploy.yaml) L543-L547 在 `kubeadm init` 前仅 `enabled` 而未启动 `kubelet`；`kubeadm init` 先生成 `super-admin.conf` 再拉起 `kubelet` 同时启动 `kube-apiserver` 与 `kube-vip` 绑定 VIP，随后 `upload-config`/`upload-certs` 阶段必须连接 `<VIP>:6443`。**若将首控 `kube-vip.yaml` 移至 `kubeadm init` 之后，会导致 VIP 无人承载而死锁超时**。锁定方案：保留首控在 `kubeadm init` 前落盘、从控在 `kubeadm join` 并补齐 `super-admin.conf` 后落盘；抽取统一 `configs/templates/kube-vip.yaml.gtmpl` 消除 140 行重复内联，租约收敛至可配的 `15 / 10 / 2` |
| **2** | **BUG-02** | `nodelocaldns` 直接切为非 `hostNetwork` + `CiliumLocalRedirectPolicy` | 若无条件输出 `CiliumLocalRedirectPolicy`，当 `cni_plugin != "cilium"` 或未启用 KPR 时会因 CRD 不存在导致 `kubectl apply` 失败。锁定方案：`nodelocaldns.yaml.gtmpl` 按 `$cilium_lrp` 双模分支；LRP 模式下必须显式锁定 `dnsPolicy: Default`（继承宿主机 `resolv.conf`，严禁设为 `ClusterFirst` 以防 `__PILLAR__UPSTREAM__SERVERS__` 回指 `10.233.64.10` 死循环），并将指标监听改为 `0.0.0.0:9353`；Cilium 侧同步启用 `localRedirectPolicies.enabled: true` + `socketLB.hostNamespaceOnly: true` 并等待 LRP CRD `Established` |
| **3** | **GAP-03** | 64G Worker 采用 `1Gi + 1Gi + 1Gi = 3Gi` 资源预留与驱逐阈值 | 若将 `3Gi` 写入全局 `cm/kubelet-config`，会直接击穿 `4 GiB` VPS 实机验收矩阵（`2 vCPU / 4 GiB`）与中小测试节点。锁定方案：`kubeadm-config.yaml.gtmpl` 采用 `4 GiB` 安全默认基线（`256Mi` 预留 + `500Mi` `evictionHard` + 并行拉取 `3` + `50Mi × 5` 日志轮转），同时为 `kubelet.service` 启用 K8s 原生 `--config-dir=/etc/kubernetes/kubelet.conf.d`（落盘 `.conf` 后缀片段 `90-rtkk-tuning.conf`），并扩展 [src/inventory/resolver.rs](../../../src/inventory/resolver.rs) 使扁平 `inventory.yaml` 支持按角色组（`<role>.vars`）与单机（`hosts.<host>`）分级覆盖异构节点配置（如 16G Master 与 48G/64G Worker 分档） |
| **4** | **GAP-05** | `etcdctl snapshot save` 使用 `apiserver-etcd-client.pem`，未限定备份目录权限 | [configs/deploy.yaml](../../../configs/deploy.yaml) L438-L446 `apiserver-etcd-client.pem` 仅在首台 etcd `run_once: true` 生成并分发给控制面，**独立外部 `etcd` 拓扑的 `etcd-2/3` 不存在该证书**；且快照内含全集群明文 `Secret`。锁定方案：统一使用每台 etcd 节点必有的 `/etc/ssl/etcd/ssl/etcd.pem` 与 `etcd-key.pem`（SAN 已含 `127.0.0.1`），强制 `/var/backups/etcd` 目录 `0700` 与 `umask 0077`（快照文件 `0600`，符合铁律四），并在 [configs/deploy.yaml](../../../configs/deploy.yaml) Play 0 与 [configs/cleanup.yaml](../../../configs/cleanup.yaml) Play 1/2 同步清理 `rtkk-etcd-snapshot.{service,timer}` |
| **5** | **GAP-07** | 收紧 OpenEBS `ClusterRole` 并补充离线 `metrics-server` | `provisioner-localpv:4.6.0` 需在 `kube-system` 动态创建/删除 `init-pvc-*` 与 `cleanup-pvc-*` Helper Pod 并通过 `leases`/`endpoints`/`configmaps` 选主；收紧 RBAC 时剔除 `secrets`、`pods/exec`、`nodes/proxy`、`deployments`、`customresourcedefinitions` 与通配 `*`，但**必须保留 `pods`、`pods/log`、PV/PVC/SC、`events`、`leases`、`endpoints`、`configmaps`**。新增 `addon-metrics-server` 默认 `addons.metrics_server: false`，按需开启时自动联动 [configs/images.yaml](../../../configs/images.yaml) 拉取/推送离线镜像，保持存量 12 镜像离线缓存 100% 兼容 |

---

## 2. 审计问题全覆盖追踪矩阵（13/13 闭环）

| 审计编号 | 优先级 | 问题摘要 | 归属实施文档 | 新增能力编号 | 门禁与单测绑定 |
| :---: | :---: | :--- | :--- | :---: | :--- |
| **GAP-01** | **P0** | 内网 NTP 授时配置缺失与时钟同步未校验 | [01-STEP01](./01-STEP01-PREFLIGHT-OS-ETCD-AND-KUBELET.md) | `C30` | `step08` `"preflight-ntp-and-sysctl-render"` |
| **GAP-06** | **P1** | VM 脏页/Swap `sysctl` 未收敛 & Kubelet 串行拉镜像 | [01-STEP01](./01-STEP01-PREFLIGHT-OS-ETCD-AND-KUBELET.md) | `C30` | `step08` `"preflight-ntp-and-sysctl-render"` |
| **BUG-03** | **P1** | `kube-vip` 租约 `5/3/1` 过激抖动与双份内联重复 | [01-STEP01](./01-STEP01-PREFLIGHT-OS-ETCD-AND-KUBELET.md) | `C31` | `step08` `"control-plane-kubevip-etcd-kubelet"` |
| **GAP-05** | **P1** | `etcd` 缺 4G 配额、自动压缩、`LimitNOFILE` 与加密权限快照 | [01-STEP01](./01-STEP01-PREFLIGHT-OS-ETCD-AND-KUBELET.md) | `C31` | `step08` `"control-plane-kubevip-etcd-kubelet"` |
| **GAP-03** | **P0** | Kubelet 缺资源预留、`evictionHard` 仅 `100Mi`、日志仅 `10Mi` | [01-STEP01](./01-STEP01-PREFLIGHT-OS-ETCD-AND-KUBELET.md) | `C31` | `step08` `"control-plane-kubevip-etcd-kubelet"` |
| **GAP-08** | **P2** | 非 `root` SSH 登录账号可选同步 `0600` `~/.kube/config` | [01-STEP01](./01-STEP01-PREFLIGHT-OS-ETCD-AND-KUBELET.md) | `C31` | `test/configs_render_tests.rs` |
| **BUG-01** | **P0** | Cilium KPR/L2 开启时未跳过或清理 `kube-proxy` | [02-STEP02](./02-STEP02-CILIUM-KPR-LRP-AND-DNS-HA.md) | `C32` | `step08` `"cilium-kpr-lrp-and-coredns-ha"` |
| **BUG-02** | **P0** | `nodelocaldns` `hostNetwork` 被 Cilium KPR 绕过（零命中） | [02-STEP02](./02-STEP02-CILIUM-KPR-LRP-AND-DNS-HA.md) | `C32` | `step08` `"cilium-kpr-lrp-and-coredns-ha"` |
| **BUG-04** | **P1** | Cilium L2 模式缺失 `k8sClientRateLimit`（`20/40`） | [02-STEP02](./02-STEP02-CILIUM-KPR-LRP-AND-DNS-HA.md) | `C32` | `step08` `"cilium-kpr-lrp-and-coredns-ha"` |
| **GAP-04** | **P1** | Cilium 硬编码 `tunnel/vxlan`，未暴露 `native` 直连与 `socketLB` | [02-STEP02](./02-STEP02-CILIUM-KPR-LRP-AND-DNS-HA.md) | `C32` | `step08` `"cilium-kpr-lrp-and-coredns-ha"` |
| **GAP-02** | **P0** | CoreDNS 双副本挤单节点，缺 `topologySpreadConstraints` 与 PDB | [02-STEP02](./02-STEP02-CILIUM-KPR-LRP-AND-DNS-HA.md) | `C32` | `step08` `"cilium-kpr-lrp-and-coredns-ha"` |
| **BUG-05** | **P2** | 3 处 `kubectl` 未显式指定 `--kubeconfig=/etc/kubernetes/admin.conf` | [03-STEP03](./03-STEP03-ADDONS-RBAC-AND-KUBECTL-HYGIENE.md) | `C33` | `step08` `"addons-rbac-metrics-and-preview"` |
| **GAP-07** | **P2** | OpenEBS RBAC 过宽、缺 `Retain` 策略与离线 `metrics-server` | [03-STEP03](./03-STEP03-ADDONS-RBAC-AND-KUBECTL-HYGIENE.md) | `C33` | `step08` `"addons-rbac-metrics-and-preview"` |
| **PLAT-01** | **P0** | 平台部署预置测试主机/私库/假口令污染，缺干净空态与 Agent 全链路 `curl` 接口 | [01-STEP01](./01-STEP01-PREFLIGHT-OS-ETCD-AND-KUBELET.md) / [04-STEP04](./04-STEP04-ENGINE-DAEMON-WEBUI-AND-GATES.md) | `C34` | `step08` `"clean-slate-and-agent-curl-workflow"` |

---

## 3. 分步文档索引与多代理协同拓扑

| 文档编号 | 依赖层级 | 方案文档 | 协同分队 | 交付范围 |
| :--- | :---: | :--- | :--- | :--- |
| **Step 01** | **L1** | [01-STEP01-PREFLIGHT-OS-ETCD-AND-KUBELET.md](./01-STEP01-PREFLIGHT-OS-ETCD-AND-KUBELET.md) | `squad-ops-qa` | 干净空态 `inventory.yaml` 骨架（零预置测试拓扑/口令）、NTP 预检、脏页 `sysctl`、`kube-vip.yaml.gtmpl`、`etcd` 配额压缩与快照、`KubeletConfiguration` 及 `.conf` 分档覆盖、非 `root` kubeconfig 同步 |
| **Step 02** | **L1** | [02-STEP02-CILIUM-KPR-LRP-AND-DNS-HA.md](./02-STEP02-CILIUM-KPR-LRP-AND-DNS-HA.md) | `squad-ops-qa` | `kubeadm` 跳过与全节点清理 `kube-proxy`、Cilium `native`/LRP/`socketLB`/`k8sClientRateLimit`、`nodelocaldns` 双模 LRP 清单、CoreDNS 跨节点反亲和与 PDB |
| **Step 03** | **L1** | [03-STEP03-ADDONS-RBAC-AND-KUBECTL-HYGIENE.md](./03-STEP03-ADDONS-RBAC-AND-KUBECTL-HYGIENE.md) | `squad-ops-qa` | 全量 `kubectl --kubeconfig` 自包含加固、OpenEBS 最小权限 RBAC + `local-retain` SC、离线 `addon-metrics-server` Role/模板与 `images.yaml` 联动 |
| **Step 04** | **L2** | [04-STEP04-ENGINE-DAEMON-WEBUI-AND-GATES.md](./04-STEP04-ENGINE-DAEMON-WEBUI-AND-GATES.md) | `orchestrator` + `squad-engine` + `squad-daemon` + `squad-web` + `squad-ops-qa` | 干净空态 `configured` 判定、Agent 全链路 `curl` API（`PATCH`/`DELETE`/原生 YAML/`ssh-key`/`jobs/{id}/logs`/`backups/kubeconfig`）、`resolver.rs` 角色组变量、`workspace.rs` 内嵌清单、`templates.rs` 9 模板预览、Park UI 空态引导与控件、测试夹具解耦、`A4`/`A7`（`C30`～`C34`）与 `scripts/gate/step08.sh` |
| **Runbook** | **线上操作** | [05-LIVE-CLUSTER-HOTFIX-RUNBOOK.md](./05-LIVE-CLUSTER-HOTFIX-RUNBOOK.md) | 基础设施运维执行 | 线上 13 节点（`host-p31~33` + `host-p40~49`）零业务窗口四阶段热修复、量化验收指标与单步回滚手册 |

```mermaid
flowchart TD
    C0["契约立项 (orchestrator)\n登记 A4 5 条新路由 · A7 C30~C34 · API_CONTRACT"] --> S1["Layer 1 · Step 01~03 (WT_SLOT=1)\nsquad-ops-qa: 干净空态 inventory · 模板 · Role · 测试夹具解耦"]
    C0 --> S4E["Layer 2a (WT_SLOT=2)\nsquad-engine: resolver.rs · workspace.rs"]
    C0 --> S4D["Layer 2b (WT_SLOT=3)\nsquad-daemon: 空态与 Agent cURL 路由 · 9 模板预览"]
    C0 --> S4W["Layer 2c (WT_SLOT=4)\nsquad-web: Overview 空态引导 · InventoryPage 参数面板"]
    S1 --> M["合流总门禁 (WT_SLOT=0)\norchestrator: 挂载 routes/mod.rs · 激活 step08 -> scripts/gate/all.sh"]
    S4E --> M
    S4D --> M
    S4W --> M
    M --> PASS["ALL GATES PASS\n(step00 ~ step08 + Playwright 离线 E2E)"]
```

---

## 4. 门禁合流与零豁免红线

1. **平台部署干净空态与 Agent `curl` 全等价性**：新部署的二进制工作区或 Docker Compose 容器绝不预置任何虚构测试节点、内网 IP、网卡名或占位密码（初始 `configured == false`、`hosts == 0`、无虚假 `"********"` 掩码），必须由运维人员或 Agent 显式创建配置；全部配置读写、增量 `PATCH`、原生 YAML 直传、SSH 私钥托管、模板预览、异步编排、JSON 结构化日志查询与 `kubeconfig` 导出均 100% 支持纯 `curl` + `Authorization: Bearer <token>` 无交互闭环。
2. **零新增第三方依赖**：Phase 2 全部改造基于现有 Rust `1.100.0` / `gtmpl` / `axum` 与 `@ark-ui/react` 原语完成，`Cargo.toml` 与 `web/package.json` 零新增外部依赖。
3. **YAML 八进制权限强制引号**：所有新增 `copy` / `template` 任务的 `mode:` 字段必须加引号（如 `mode: "0600"`、`mode: "0644"`、`mode: "0755"`），由 `python3 scripts/configs-guard.py` 强制校验。
4. **写入边界隔离**：非 `orchestrator` 分队合流前必须通过 `bash scripts/check-write-scope.sh --role <role>`，`src/daemon/routes/mod.rs`、`src/inventory/resolver.rs`、`src/workspace.rs`、`src/daemon/routes/*.rs`、`web/src/pages/*.tsx` 与 `configs/*` 严格按角色白名单落盘。
5. **全量三级门禁放行**：合入 `main` 前执行 [scripts/gate/all.sh](../../../scripts/gate/all.sh)（串联 `step00` ～ `step08`），以终端末行输出 `ALL GATES PASS` 作为唯一封板凭证。
