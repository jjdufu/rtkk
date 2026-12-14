# RTKK 分阶段演进方案仓（`plans/`）

本目录管理 `rtkk` 按阶段推进的工程实施蓝图与已封板归档记录，与存放跨阶段恒定生效宪章的 [docs/](../docs/QUALITY_GATES_AND_VERIFICATION.md) 保持严格动静分离。

---

## 1. 动静分离治理守则

1. **常驻宪章归入 `docs/`**：全局铁律、三级门禁规则、多代理边界、HTTP/SSE 契约与 `A1`～`A7` 标准表属于长期生效事实源，统一存放于根目录与 `docs/` 下，不在 `plans/` 重复维护副本。
2. **活跃阶段归入 `plans/<phase-name>/`**：当前正在实施或预置门禁的阶段方案存放于 `plans/` 顶层对应阶段子目录，按 `00` 总纲 + `01..NN` 分步契约拆解。
3. **封板归档归入 `plans/completed/`**：当某一阶段全部验收门禁（`scripts/gate/all.sh` 与 Debian 13 CI）全绿合入 `main` 后，将该阶段目录整体迁入 `plans/completed/` 只读封存。

---

## 2. 活跃演进阶段索引

- **[Phase 2 · Kubernetes `v1.37.2` 集群审计根治、Cilium KPR/LRP 数据面收敛、干净空态与 Agent cURL 自动化](./phase2-k8s-cluster-hardening/00-PHASE2-MASTER-INDEX.md)**：
  - 覆盖 13 节点生产集群实测暴露的全部 13 项问题（`BUG-01`～`BUG-05`、`GAP-01`～`GAP-08`）以及平台部署零预置测试配置、Agent 全链路 `curl` 无交互运维的双轨工程实施方案（`C30`～`C34`）：
    - [01-STEP01-PREFLIGHT-OS-ETCD-AND-KUBELET.md](./phase2-k8s-cluster-hardening/01-STEP01-PREFLIGHT-OS-ETCD-AND-KUBELET.md)（干净空态 `inventory.yaml` 骨架、NTP 预检、脏页 `sysctl`、`kube-vip.yaml.gtmpl`、`etcd` 配额/压缩/`0600` 快照、Kubelet 异构 `conf.d` 预留）
    - [02-STEP02-CILIUM-KPR-LRP-AND-DNS-HA.md](./phase2-k8s-cluster-hardening/02-STEP02-CILIUM-KPR-LRP-AND-DNS-HA.md)（跳过/清理 `kube-proxy`、Cilium `native`/LRP/`socketLB`/`k8sClientRateLimit`、`nodelocaldns` 双模 LRP、CoreDNS 跨节点 HA + PDB）
    - [03-STEP03-ADDONS-RBAC-AND-KUBECTL-HYGIENE.md](./phase2-k8s-cluster-hardening/03-STEP03-ADDONS-RBAC-AND-KUBECTL-HYGIENE.md)（全仓 `kubectl --kubeconfig` 自包含、OpenEBS 最小权限 RBAC + `local-retain`、可选离线 `metrics-server`）
    - [04-STEP04-ENGINE-DAEMON-WEBUI-AND-GATES.md](./phase2-k8s-cluster-hardening/04-STEP04-ENGINE-DAEMON-WEBUI-AND-GATES.md)（零预置空态自举、Agent 全链路 `curl` API、`resolver.rs` 角色组变量、`workspace.rs` 内嵌资产、`templates.rs` 9 模板预览、Park UI 空态/配置台与 `step08.sh` 三级门禁）
    - [05-LIVE-CLUSTER-HOTFIX-RUNBOOK.md](./phase2-k8s-cluster-hardening/05-LIVE-CLUSTER-HOTFIX-RUNBOOK.md)（线上 13 节点存量集群零业务窗口四阶段热修复与回滚手册）

---

## 3. 已完成历史归档索引（`plans/completed/`）

- **[Phase 1（Stage B）· Daemon（`:19912`）+ 单二进制 Park UI + Compose + Docker Hub 演进归档](./completed/phase1-daemon-webui-and-compose/00-PHASE1-MASTER-INDEX.md)**：
  - 封存 `C15` ～ `C29`（Step 01 ～ Step 07）完整实施方案与 Debian 13 实机集群验收矩阵：
    - [01-STEP01-ENGINE-DECOUPLING-AND-WORKSPACE.md](./completed/phase1-daemon-webui-and-compose/01-STEP01-ENGINE-DECOUPLING-AND-WORKSPACE.md)（[step01.sh](../scripts/gate/step01.sh)）
    - [02-STEP02-DAEMON-CORE-AUTH-AND-EMBED.md](./completed/phase1-daemon-webui-and-compose/02-STEP02-DAEMON-CORE-AUTH-AND-EMBED.md)（[step02.sh](../scripts/gate/step02.sh)）
    - [03-STEP03-PARKUI-DESIGN-SYSTEM-AND-SHELL.md](./completed/phase1-daemon-webui-and-compose/03-STEP03-PARKUI-DESIGN-SYSTEM-AND-SHELL.md)（[step03.sh](../scripts/gate/step03.sh)）
    - [04-STEP04-INVENTORY-STUDIO-AND-PREVIEW.md](./completed/phase1-daemon-webui-and-compose/04-STEP04-INVENTORY-STUDIO-AND-PREVIEW.md)（[step04.sh](../scripts/gate/step04.sh)）
    - [05-STEP05-ARTIFACT-PREFETCH-AND-REGISTRY.md](./completed/phase1-daemon-webui-and-compose/05-STEP05-ARTIFACT-PREFETCH-AND-REGISTRY.md)（[step05.sh](../scripts/gate/step05.sh)）
    - [06-STEP06-EXECUTION-CONSOLE-PKI-AND-BACKUPS.md](./completed/phase1-daemon-webui-and-compose/06-STEP06-EXECUTION-CONSOLE-PKI-AND-BACKUPS.md)（[step06.sh](../scripts/gate/step06.sh)）
    - [07-STEP07-COMPOSE-DOCKERHUB-AND-E2E.md](./completed/phase1-daemon-webui-and-compose/07-STEP07-COMPOSE-DOCKERHUB-AND-E2E.md)（[step07.sh](../scripts/gate/step07.sh)）
    - [08-VPS-CLUSTER-ACCEPTANCE-MATRIX.md](./completed/phase1-daemon-webui-and-compose/08-VPS-CLUSTER-ACCEPTANCE-MATRIX.md)（[vps-cluster-e2e.sh](../scripts/gate/vps-cluster-e2e.sh)）

- **[Phase 0 · 纯 Rust CLI 编排底座与 Stage A 门禁治理归档](./completed/phase0-cli-foundation/00-PHASE0-BASELINE-ARCHIVE.md)**：
  - 封存 `v0.0.0` ～ `v0.0.5` 核心连接器、Playbook 引擎、PKI、OCI Registry 同步、Debian 13 高可用 K8s 离线部署配置及 53 项测试基线；
  - 附 Stage A（Step M1 ～ M4）治理迁移归档记录（`migration-records/01..04*.md`）。
