# RTKK 分阶段演进方案仓（`plans/`）

本目录管理 `rtkk` 按阶段推进的工程实施蓝图与已封板归档记录，与存放跨阶段恒定生效宪章的 [docs/](../docs/QUALITY_GATES_AND_VERIFICATION.md) 保持严格动静分离。

---

## 1. 动静分离治理守则

1. **常驻宪章归入 `docs/`**：全局铁律、三级门禁规则、多代理边界、HTTP/SSE 契约与 `A1`～`A7` 标准表属于长期生效事实源，统一存放于根目录与 `docs/` 下，不在 `plans/` 重复维护副本。
2. **活跃阶段归入 `plans/<phase-name>/`**：当前正在实施或预置门禁的阶段方案存放于 `plans/` 顶层对应阶段子目录，按 `00` 总纲 + `01..NN` 分步契约拆解。
3. **封板归档归入 `plans/completed/`**：当某一阶段全部验收门禁（`scripts/gate/all.sh` 与 Debian 13 CI）全绿合入 `main` 后，将该阶段目录整体迁入 `plans/completed/` 只读封存。

---

## 2. 活跃演进阶段索引

- **[Phase 4（`v1.2`）· 节点零残留彻底还原与通用全栈深度清理（RTKK + 非 RTKK 发行版）](./phase4-node-deep-cleanup/00-PHASE4-MASTER-INDEX.md)**：
  - 根治孤儿 `k8s.io` shim 锁挂载、Debian 13（Linux 6.12）Cilium TCX/cgroup eBPF 与策略路由残留、共享 `containerd` 与宿主机自有 Docker 耦合、裸 `iptables -F` 断网、无盘 PKI 分发与命名空间隔离及独立外部 `etcd` 漏清等隐患，提供 `rtkk` 标准档案与 `universal` 通用深度清理档案（`C43`～`C45`）：
    - [01-STEP01-CONTRACT-DB-CLEANUP-AND-API-GUARD.md](./phase4-node-deep-cleanup/01-STEP01-CONTRACT-DB-CLEANUP-AND-API-GUARD.md)（`k8s_cluster` 底层合成、`./pki/*` 无盘受控桥接、巡检/写锁双向互斥、`cleanup` 5 参数强类型白名单与保留 `custom/*` 证书的全量锁内状态收敛）
    - [02-STEP02-SIX-STAGE-CLEANUP-AND-PLAYBOOK-CONVERGENCE.md](./phase4-node-deep-cleanup/02-STEP02-SIX-STAGE-CLEANUP-AND-PLAYBOOK-CONVERGENCE.md)（角色隔离三段式 `cleanup.yaml` Stage 1~6、9 类外部 K8s 栈防误伤卸载、`safe_rm_dir` 路径守门、`CLEAN` 验收、`systemd-run` 延迟重启及 `deploy.yaml`、`cni-cilium`、`renew-certs.yaml`、`scale-remove.yaml` 全链路收敛）
    - [03-STEP03-PARKUI-CLEANUP-DIALOG-AND-GATE-VERIFICATION.md](./phase4-node-deep-cleanup/03-STEP03-PARKUI-CLEANUP-DIALOG-AND-GATE-VERIFICATION.md)（Park UI 独立 `清理集群` 配置弹窗、用户态 `/bin/sh` 防火墙/路径守门夹具单测、`step06.sh` 正负例门禁及 Debian 13 实机双场景验收矩阵）

---

## 3. 已完成历史归档索引（`plans/completed/`）

- **[Phase 3（`v1.0`）· 嵌入式 SQLite 多集群部署、滚动加固与基础设施健康监测平台（去 CLI / 零外部配置）归档](./completed/phase3-sqlite-multi-cluster-platform/00-PHASE3-MASTER-INDEX.md)**：
  - 封存 `C35` ～ `C42`（纯 Daemon 单二进制 `:19912`、12 表 SQLite WAL + 12B 随机 Nonce `AES-256-GCM` 信封加密、无盘编排引擎与双层作用域锁、滚动加固/扩缩容、12 项基础设施探针、多集群 Park UI 工作台与 [step09.sh](../scripts/gate/step09.sh) 门禁）：
    - [01-STEP01-SQLITE-STORE-CRYPTO-AND-ASSET-SEED.md](./completed/phase3-sqlite-multi-cluster-platform/01-STEP01-SQLITE-STORE-CRYPTO-AND-ASSET-SEED.md)
    - [02-STEP02-DISKLESS-ENGINE-OCI-TASKS-AND-SCOPED-LOCKS.md](./completed/phase3-sqlite-multi-cluster-platform/02-STEP02-DISKLESS-ENGINE-OCI-TASKS-AND-SCOPED-LOCKS.md)
    - [03-STEP03-ROLLING-HARDEN-WORKER-SCALE-AND-MONITOR.md](./completed/phase3-sqlite-multi-cluster-platform/03-STEP03-ROLLING-HARDEN-WORKER-SCALE-AND-MONITOR.md)
    - [04-STEP04-MULTICLUSTER-API-AND-PURE-DAEMON.md](./completed/phase3-sqlite-multi-cluster-platform/04-STEP04-MULTICLUSTER-API-AND-PURE-DAEMON.md)
    - [05-STEP05-PARKUI-WORKSPACES-COMPOSE-AND-GATES.md](./completed/phase3-sqlite-multi-cluster-platform/05-STEP05-PARKUI-WORKSPACES-COMPOSE-AND-GATES.md)（[step09.sh](../scripts/gate/step09.sh)）

- **[Phase 2 · Kubernetes `v1.37.2` 集群审计根治、Cilium KPR/LRP 数据面收敛、干净空态与 Agent cURL 自动化归档](./completed/phase2-k8s-cluster-hardening/00-PHASE2-MASTER-INDEX.md)**：
  - 封存 `C30` ～ `C34`（13 项生产集群审计缺陷根治、干净空态自举、Agent 全链路 `curl` 接口与 [step08.sh](../scripts/gate/step08.sh) 门禁）：
    - [01-STEP01-PREFLIGHT-OS-ETCD-AND-KUBELET.md](./completed/phase2-k8s-cluster-hardening/01-STEP01-PREFLIGHT-OS-ETCD-AND-KUBELET.md)
    - [02-STEP02-CILIUM-KPR-LRP-AND-DNS-HA.md](./completed/phase2-k8s-cluster-hardening/02-STEP02-CILIUM-KPR-LRP-AND-DNS-HA.md)
    - [03-STEP03-ADDONS-RBAC-AND-KUBECTL-HYGIENE.md](./completed/phase2-k8s-cluster-hardening/03-STEP03-ADDONS-RBAC-AND-KUBECTL-HYGIENE.md)
    - [04-STEP04-ENGINE-DAEMON-WEBUI-AND-GATES.md](./completed/phase2-k8s-cluster-hardening/04-STEP04-ENGINE-DAEMON-WEBUI-AND-GATES.md)（[step08.sh](../scripts/gate/step08.sh)）
    - [05-LIVE-CLUSTER-HOTFIX-RUNBOOK.md](./completed/phase2-k8s-cluster-hardening/05-LIVE-CLUSTER-HOTFIX-RUNBOOK.md)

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
