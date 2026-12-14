# 质量门禁与三级验证宪章（G1 / G2 / G3）

本文档定义 `rtkk` 跨阶段恒定生效的三级自动化质量门禁标准。所有本地提交、Git Worktree 分队交付物及 GitHub Actions Debian 13 CI 流水线均遵循同一套验证矩阵，严禁跳过或弱化任一检查项。

---

## 1. 三级门禁架构总览

```mermaid
flowchart LR
    G1["G1 · 静态守卫套件\n(Python 3 标准库 + Bash, < 1s)"] --> G2["G2 · 编译 · Lint · 文档 · 单测\n(Rust 1.100.0 + Web TS Strict)"]
    G2 --> G3["G3 · 端到端闭环门禁\n(step00 ~ step09 + 沙盒真二进制)"]
    G3 --> PASS["ALL GATES PASS"]
```

| 层级 | 门禁定位 | 执行载体 | 失败处置 |
| :--- | :--- | :--- | :--- |
| **G1** | 代码豁免拦截、前端红线扫描、YAML 权限审计、文档死链核验、路由与需求双向对齐、分队写入锁 | `scripts/*.py` + `scripts/check-write-scope.sh` | 毫秒级阻断，禁止进入编译环节 |
| **G2** | Rust 格式、Clippy 全量 `deny`、零警告 Rustdoc、14 套单元/集成测试；Web TS 严格类型检查与 Vite 离线打包 | `cargo`（`1.100.0`）+ `npm` | 阻断构建产物生成 |
| **G3** | 对真实编译出的 `rtkk` 二进制（及单卷 `/data` 容器镜像）在隔离沙盒目录与并发端口槽内执行黑盒业务断言 | `scripts/gate/step00.sh` ～ `step09.sh` | 阻断分支合流与发版 |

---

## 2. G1 静态守卫矩阵

| 脚本路径 | 校验范围与阻断规则 |
| :--- | :--- |
| [scripts/lint-guard.py](../scripts/lint-guard.py) | 核验 `rust-toolchain.toml` 与 `Cargo.toml` 锁定 `1.100.0` / Edition `2024` 及 `[workspace.lints]`；拦截 `unsafe`、`#[allow`/`expect`/`warn]`、`dbg!` 与白名单外裸 `println!` / `eprintln!` |
| [scripts/web-guard.py](../scripts/web-guard.py) | 拦截 `: any`、`as any`、`<any>`、`@ts-ignore`、`@ts-expect-error`、`eslint-disable`、原生 `<select`、`alert(`、`confirm(`、`prompt(`、外部 CDN，并核验双色 Token 与微文案规范 |
| [scripts/configs-guard.py](../scripts/configs-guard.py) | 扫描 `configs/` 与 `deploy/` 下全部 `.yaml`/`.yml`：拦截制表符、未加引号 `mode:` 及非 `0600` `hosts.toml` |
| [scripts/docs-and-plans-guard.py](../scripts/docs-and-plans-guard.py) | 强制核心记忆文件 `< 24,000` 字节、`AGENTS.md`/`GEMINI.md`/`CLAUDE.md` 同源同步、全仓相对链接零死链及现态文档洁净 |
| [scripts/check_routes.py](../scripts/check_routes.py) | 双向校验 `src/daemon/routes/**/*.rs` 全部 61 条已挂载路由与 [A4-API-CONTRACT-INDEX.md](./standards/A4-API-CONTRACT-INDEX.md) 精确一致 |
| [scripts/check_traceability.py](../scripts/check_traceability.py) | 校验 [A7-REQUIREMENTS-TRACEABILITY.md](./standards/A7-REQUIREMENTS-TRACEABILITY.md) 中 `C01`～`C42` 全部门禁断言真实存在于对应 `stepNN.sh` |
| [scripts/check-write-scope.sh](../scripts/check-write-scope.sh) | 按 `--role <role>` 强制校验分队独占写入白名单并提供 `--self-test` 正反例自检 |

---

## 3. G2 编译、文档与单测标准

```bash
source "$HOME/.cargo/env"
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps --locked
cargo test --workspace --locked
cd web && npm run typecheck && npm run build
```

---

## 4. G3 端到端闭环门禁规范（`step00` ～ `step09`）

| 门禁脚本 | 覆盖能力编号 | 核心黑盒验收闭环 |
| :--- | :--- | :--- |
| [scripts/gate/step00.sh](../scripts/gate/step00.sh) | `C01`、`C07`、`C14` | 纯 Daemon `rtkk --version`、`--healthcheck` 非运行态失败、非法 `--listen` / 错 `master.key` 拒启、API 99 年证书签发校验与本地无盘双次幂等 |
| [scripts/gate/step01.sh](../scripts/gate/step01.sh) | `C15`、`C16` | 多并发任务 `EventSink` 与实例级 `TemplateRegistry` 零串扰；静态资产与 SQLite 内置资产幂等对账 |
| [scripts/gate/step02.sh](../scripts/gate/step02.sh) | `C17`、`C18`、`C19` | 纯 Daemon（`:19912`）与 `--healthcheck` 探活、未登录 `401`、令牌登录 Cookie/Bearer 会话、双层写锁 `409` 与 SQLite SSE 回放 |
| [scripts/gate/step03.sh](../scripts/gate/step03.sh) | `C20` | `web-guard.py` + `typecheck` + `vite build`；内嵌 SPA 深层路由、`Accept-Encoding: gzip` 与 `If-None-Match` `304` |
| [scripts/gate/step04.sh](../scripts/gate/step04.sh) | `C21`、`C22`、`C23` | 多集群配置 `********` 脱敏与未改密文保留、12 位指纹、`public_registries_insecure` 双栈渲染、集群 9 模板 + 自定义清单实时预览 |
| [scripts/gate/step05.sh](../scripts/gate/step05.sh) | `C24`、`C25` | 共享 `<data_dir>/downloads/` 状态盘点与本地模拟 OCI + Harbor v2 完成集群级 `registry/ping`、`pull`、`push` |
| [scripts/gate/step06.sh](../scripts/gate/step06.sh) | `C26`、`C27` | 6 份内置剧本大纲与带 `tags` 异步编排、SQLite 内存 PKI 签发/零私钥元数据/链校验与解密加密备份 `.tar.gz` 流式下载 |
| [scripts/gate/step07.sh](../scripts/gate/step07.sh) | `C28`、`C29`、`C42` | Playwright 断网离线 E2E（多集群切换、6 大工作区、Light/Dark `>= 4.5:1`、零 `<select>`、全键盘无障碍、`<768px` 零溢出）与单卷 `/data` Compose `:19912` 启停 |
| [scripts/gate/step08.sh](../scripts/gate/step08.sh) | `C30`～`C34` | 零预置空态、Agent 纯 `curl` 全生命周期与 Phase 2 NTP/`sysctl`/`kube-vip`/`etcd`/Kubelet/Cilium KPR+LRP/CoreDNS HA/OpenEBS RBAC/`metrics-server` 联动 |
| [scripts/gate/step09.sh](../scripts/gate/step09.sh) | `C35`～`C41` | SQLite WAL 权限与落盘零明文扫描+错密钥拒启、内置资产篡改自愈、多集群双层锁隔离与流式 SHA256 上传、`harden`/`scale` 控制面拦截与保密回滚、12 探针巡检与写锁避让、`v0.0.7` YAML 一键导入 |
| [scripts/gate/vps-cluster-e2e.sh](../scripts/gate/vps-cluster-e2e.sh) | `C01`～`C42` 实机联调 | 当传入 `RTKK_VPS_INVENTORY` 时执行真实 Debian 13 VPS 集群端到端部署、巡检、加固与回收闭环 |

总入口 [scripts/gate/all.sh](../scripts/gate/all.sh) 串联 G1 → G2 → G3（`step00..step09`），全部通过后末行输出 `ALL GATES PASS`。
