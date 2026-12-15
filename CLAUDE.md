# RTKK 工程记忆与协作总纲

本文件与根目录 [AGENTS.md](./AGENTS.md)、[GEMINI.md](./GEMINI.md) 同源同步，供所有开发终端与 AI 编码代理加载一致的全局铁律、Rust / Web 工具链规范、分队边界与三级门禁指令。通用规则见 `~/.pi/agent/AGENTS.md`；两者冲突时以本仓库 [IRON_RULES.md](./IRON_RULES.md) 与本文件为准。

---

## 1. 必读宪章与文档导航

开始任何调研、方案修订、编码或审查前，按任务类型查阅对应权威文档：

| 文档路径 | 职责边界 |
| :--- | :--- |
| [IRON_RULES.md](./IRON_RULES.md) | 五条零豁免全局红线（离线内嵌、契约先行、零绕过守卫、信封加密与双层锁、三级门禁） |
| [docs/QUALITY_GATES_AND_VERIFICATION.md](./docs/QUALITY_GATES_AND_VERIFICATION.md) | G1 静态守卫、G2 编译/Rustdoc/单测、G3 `step00`～`step09` 端到端门禁标准 |
| [docs/MULTI_AGENT_TEAM_WORKFLOW.md](./docs/MULTI_AGENT_TEAM_WORKFLOW.md) | 五大角色独占写入路径白名单、`git worktree` 隔离与 `WT_SLOT` 端口槽规范 |
| [docs/API_CONTRACT.md](./docs/API_CONTRACT.md) | 纯 Daemon HTTP REST（`/api/v1/*`，默认 `:19912`）、令牌鉴权、加密托管、双层锁与 SQLite SSE 契约 |
| [docs/standards/A1-CONVENTIONS-ENUMS-ROUTES.md](./docs/standards/A1-CONVENTIONS-ENUMS-ROUTES.md) | 模块词表、纯 Daemon 根级参数、6 大前端路由、公共枚举与 `RTKK_*` 环境变量全集 |
| [docs/standards/A4-API-CONTRACT-INDEX.md](./docs/standards/A4-API-CONTRACT-INDEX.md) | Daemon 62 条路由契约索引表（由 `scripts/check_routes.py` 双向强校验） |
| [docs/standards/A5-TEST-FIXTURES-AND-GATES.md](./docs/standards/A5-TEST-FIXTURES-AND-GATES.md) | 确定性测试夹具生成规范与 `scripts/gate/lib.sh` 断言函数手册 |
| [docs/standards/A6-DEPENDENCY-BASELINE.md](./docs/standards/A6-DEPENDENCY-BASELINE.md) | Rust 与 Web 锁定依赖基线及许可证准入清单 |
| [docs/standards/A7-REQUIREMENTS-TRACEABILITY.md](./docs/standards/A7-REQUIREMENTS-TRACEABILITY.md) | `C01`～`C45` 能力需求追踪矩阵（由 `scripts/check_traceability.py` 核验） |
| [plans/README.md](./plans/README.md) | 分阶段演进实施方案仓与历史基线归档索引（与 `docs/` 严格动静分离） |

---

## 2. Rust 项目专有规则（`1.100.0` · Edition `2024`）

### 2.1 工具链
- `cargo`、`rustc`、`rustup` 通过 `rustup` 安装在当前用户的 `$HOME/.cargo/bin/` 下。代理 Shell 不加载 `~/.bashrc` 和 `~/.profile`，执行前必须先运行 `source "$HOME/.cargo/env"`，或使用 `"$HOME/.cargo/bin/cargo"` 全路径。
- 严禁在规则、脚本、配置或测试夹具中写死特定用户名家目录，一律使用 `$HOME` 或 `~`。
- 仓库以 [rust-toolchain.toml](./rust-toolchain.toml) 锁定的 `1.100.0` 为唯一标准，禁止自行切换工具链，禁止执行 `rustup update`。

### 2.2 构建
- 执行全量门禁时统一调用 `bash scripts/gate/all.sh`；日常模块开发默认使用 Debug 编译（`cargo build` / `cargo check`），未经明确要求不切换至 `--release`。
- 遵守项目 `CARGO_TARGET_DIR` 约定；仅修改局部包时使用 `-p <crate>`（如 `cargo test -p rtkk`）按需编译验证。

### 2.3 格式与 Lint
- 修改代码后必须运行 `cargo fmt --all`，提交中不留任何格式差异。
- 必须运行 `cargo clippy --workspace --all-targets --locked -- -D warnings` 与 `RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps --locked`，所有告警全部清零。
- 严禁使用 `#[allow(...)]`、`#![allow(...)]`、`#[expect(...)]`、`#![expect(...)]`、`#[warn(...)]` 压制告警；无用代码直接删除。
- 全仓开启 `unsafe_code = "forbid"`、`as_conversions = "deny"`、`indexing_slicing = "deny"`。数值转换统一使用 `try_from` / `from`，集合访问统一使用 `.get()` / 迭代器模式。

### 2.4 错误处理、加密存储与日志纪律
- 业务代码与集成测试均禁止使用 `unwrap()`、`expect()`、`panic!`、`todo!`、`unimplemented!`；错误统一通过 `?` 与结构化 `RtkkError` 向上传递（测试函数返回 `Result<(), String>`）。
- 嵌入式 SQLite 统一收敛于 `<data_dir>`（`0700`），`rtkk.db` / `master.key` / `admin.token` / `known_hosts` 锁定 `0600`；所有凭据、PKI 私钥与节点备份均经 12B 随机 Nonce `AES-256-GCM` 信封加密落库。
- 除终端交互白名单模块（`src/main.rs`、`src/args.rs`、`src/logging/mod.rs`、`src/playbook/engine.rs`）外，其余引擎与 `src/daemon/` 模块严禁裸写 `println!`、`eprintln!`、`dbg!`。

### 2.5 依赖与测试
- 新增任何依赖前必须先向用户说明原因及现有依赖无法满足的理由，同步登记至 [A6-DEPENDENCY-BASELINE.md](./docs/standards/A6-DEPENDENCY-BASELINE.md)；严格按需启用最小 `features`，禁止开启 `full` 全家桶；禁止随手改动 `Cargo.lock` 中无关依赖版本。
- 先运行单个测试或 `cargo test -p rtkk --test <target>`，通过后再跑 `cargo test --workspace --locked`。
- 单元测试置于同文件 `#[cfg(test)] mod tests`，集成测试置于 `test/*.rs`（在 `Cargo.toml` 显式声明 `[[test]]`），异步测试统一使用 `#[tokio::test]`。

---

## 3. Park UI 多集群前端与文档微文案契约（`web/` 子栈）

1. **纯离线与技术栈锁定**：React `19` + TypeScript `5.7`（`strict: true`）+ Vite `6` + `@ark-ui/react` + Tailwind CSS `v4`；使用系统字体栈与本地内联 SVG 图标，零外部在线请求。
2. **零绕过与零原生阻塞控件**：禁止 `any`、`@ts-ignore`、`@ts-expect-error`、`eslint-disable`；禁止原生 `<select>`、`alert()`、`confirm()`，交互原语统一由 `@ark-ui/react` 封装并保证完整键盘无障碍导航（`Tab` / `Arrow` / `Enter` / `Escape`）。
3. **双色 Token 与六大工作区四态**：样式统一消费 `tokens.css` 中的 `:root` 与 `[data-theme="dark"]` 语义变量，正文与主按钮对比度 `>= 4.5:1`；所有数值、IP、端口、体积、耗时、倒计时列启用 `tabular-nums`；`/overview`、`/studio`、`/templates`、`/artifacts`、`/operations`、`/pki` 完备覆盖加载、空态、错误重试与正常四态，`<768px` 视口零横向溢出。
4. **极简产品微文案**：按钮、菜单与标签仅用 2–4 字简练动词/名词（如 `新建集群`、`导入配置`、`立即巡检`、`优化加固`、`部署集群`、`取消` / `缩容`）；表单占位符仅展示字面格式示例（如 `127.0.0.1:19912`）；文档坚持现态事实陈述。

---

## 4. 纯 Daemon 启动、并发锁、端口槽与门禁执行指令

- **纯 Daemon 启动与独立端口**：直接运行 `rtkk --listen 127.0.0.1:19912 --data-dir ./data`（Compose 容器单卷挂载 `/data` 并映射 `${RTKK_PORT:-19912}:19912`）。多 `git worktree` 并发验证通过 `WT_SLOT=1..4` 自动映射至 `29912`、`39912`、`49912`、`59912`。
- **双层并发锁**：集群级写任务持 `ClusterLock(cid)`（可跨集群并行），制品拉取/上传持 `GlobalArtifactsRwLock::Write`，集群部署/加固/扩容持 `GlobalArtifactsRwLock::Read`，12 项巡检自动避让写锁。
- **分队写入边界自检**：非 `orchestrator` 分队提交前必须运行 `bash scripts/check-write-scope.sh --role <role>`。
- **本地门禁标准命令序列**：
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

## 5. 完成汇报标准

`cargo fmt --all -- --check` 无差异、`cargo clippy` 与 `cargo doc` 零告警、G1 静态守卫与全量 `step00`～`step09` 门禁通过；向用户汇报结论时，必须附上实际执行的命令与真实终端输出摘要。
