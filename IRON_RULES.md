# RTKK 全局工程铁律（Iron Rules）

本文档定义 `rtkk` 仓库不可豁免的五条顶层工程红线，统一约束 Rust 无盘编排引擎、嵌入式 SQLite 存储与纯 Daemon 控制面（`:19912`）、内嵌 Park UI 多集群工作台、离线 Kubernetes Playbook 配置与单卷 `/data` 容器交付产物。任何代码、配置或文档变更违反任一条款，均由 G1/G2/G3 自动化门禁直接拦截。

---

## 铁律一：离线零外部运行时依赖

1. **受控节点零额外依赖**：目标 Debian 13（`Trixie`）集群节点仅依赖标准 OpenSSH（SSH / SFTP）与基础系统工具，严禁要求目标节点预装 Python 解释器、Ansible、crane、skopeo 或预置容器守护进程。
2. **单二进制纯离线 WebUI 与内嵌 SQLite**：前端构建产物（`web/dist/`）与 28 份官方编排资产完整编译内嵌至单一 `rtkk` 可执行文件且不向发行包释放 `configs/`；集群配置、版本栈、下载源、额外镜像清单与用户编排覆写统一持久化至嵌入式 SQLite（`rusqlite` `bundled`），零外部数据库依赖；`web/src/` 严格保持零公网字体、外部图标库与外部 URL 字面量（官方下载源预设由后端 API 下发）。
3. **依赖准入与许可证红线**：新增任何 Rust crate 或前端 npm 依赖前，必须先在 [A6-DEPENDENCY-BASELINE.md](./docs/standards/A6-DEPENDENCY-BASELINE.md) 完成准入登记、说明现有依赖无法覆盖的原因并核验开源许可证；严禁引入 `AGPL`、`SSPL`、`BUSL` 等传染性或商业限制许可证组件。

---

## 铁律二：契约先行与公共入口写入锁

1. **契约先行闭环**：跨模块特性开发必须先由 `orchestrator` 提交契约变更（包含 Rust 公共结构体/枚举、[API_CONTRACT.md](./docs/API_CONTRACT.md)、[A1](./docs/standards/A1-CONVENTIONS-ENUMS-ROUTES.md) / [A4](./docs/standards/A4-API-CONTRACT-INDEX.md) / [A7](./docs/standards/A7-REQUIREMENTS-TRACEABILITY.md) 标准表、前端强类型接口签名以及对应 `scripts/gate/stepNN.sh` 验收门禁），随后各实现分队方可在独立 `git worktree` 并行编码。
2. **公共入口独占保护**：非 `orchestrator` 角色严禁修改以下公共入口与全局装配文件，违者由 [scripts/check-write-scope.sh](./scripts/check-write-scope.sh) 强制阻断：
   - 构建与工具链：`Cargo.toml`、`Cargo.lock`、`rust-toolchain.toml`、`build.rs`、`.github/`
   - Rust 根入口与总路由：`src/lib.rs`、`src/main.rs`、`src/args.rs`、`src/error.rs`、`src/daemon/mod.rs`、`src/daemon/state.rs`、`src/daemon/routes/mod.rs`
   - 前端根入口与全局注册表：`web/package.json`、`web/package-lock.json`、`web/tsconfig.json`、`web/vite.config.ts`、`web/src/App.tsx`、`web/src/lib/api/enums.ts`、`web/src/modules/registry.ts`
   - 治理文档与守卫底座：`IRON_RULES.md`、`AGENTS.md`、`GEMINI.md`、`CLAUDE.md`、`docs/`、`plans/`、`scripts/*.py`、`scripts/check-write-scope.sh`、`scripts/gate/lib.sh`、`scripts/gate/all.sh`

---

## 铁律三：代码零绕过静态守卫

1. **Rust 严格静态契约（`1.100.0`，Edition `2024`）**：
   - 全仓强制 `unsafe_code = "forbid"`；严禁任何 `unsafe` 块或声明。
   - 严禁使用 `#[allow(...)]`、`#![allow(...)]`、`#[expect(...)]`、`#![expect(...)]`、`#[warn(...)]` 局部或全局压制编译器与 Clippy 告警。
   - 全仓强制拒绝 `unwrap()`、`expect()`、`panic!`、`todo!`、`unimplemented!`、`unreachable!`、`as` 数值/指针强转与切片下标 `[]`；错误统一通过 `Result<T, RtkkError>` 与 `?` 显式向上传播。
   - 除终端输出白名单（`src/main.rs`、`src/args.rs`、`src/logging/mod.rs`、`src/playbook/engine.rs`）外，其余引擎与 `src/daemon/` 模块严禁出现裸 `println!`、`eprintln!` 或 `dbg!`。
   - 所有公开结构体、枚举、函数与模块必须具备完整 Rustdoc（含 `# Errors` 说明），且 `RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps --locked` 零警告。
2. **Web 前端严格契约（React 19 + TypeScript Strict + Park UI）**：
   - 严禁使用 `: any`、`as any`、`<any>`、`@ts-ignore`、`@ts-expect-error`、`eslint-disable`。
   - 严禁使用浏览器原生 `<select>`、`alert()`、`confirm()`、`prompt()`；所有交互原语必须基于 `@ark-ui/react` 无障碍状态机构建。
   - 必须同时提供 Light 与 Dark 双套 Park UI 中性色阶 Token，保证交互控件与正文对比度 `>= 4.5:1`，全部数值/IP/端口/体积/耗时/倒计时列开启 `tabular-nums`。
   - 界面控件微文案严格遵循 2–4 字简练动词或领域名词，禁止交互动作修饰词与冗长引导副标题。

---

## 铁律四：凭据零泄漏、信封加密与双层锁保护

1. **落盘零明文与最小权限**：
   - 仓库内所有配置文件、测试夹具、门禁脚本与文档严禁包含真实生产口令、访问令牌或私钥原文。
   - `<data_dir>` 目录强制收敛为 `0700`；`rtkk.db`、`master.key`、`admin.token`、`known_hosts` 及节点侧敏感文件强制锁定 `0600`；Playbook YAML 中所有 `mode:` 字段必须使用引号包裹为八进制字符串。
   - 所有集群密码、SSH 私钥与口令、私库 CA、PKI 私钥与节点备份快照均经 12B 随机 Nonce `AES-256-GCM` 信封加密存入 SQLite；启动通过 `cipher_canary` 校验主密钥，错密钥立即拒绝启动；HTTP 读取仅暴露 12 位 `SHA-256` 指纹与 `"********"` 掩码，严禁查询或回显任何私钥密文。
2. **纯 Daemon 最小暴露与双层作用域并发锁**：
   - `rtkk` 在宿主机直接启动时默认绑定回环地址 `127.0.0.1:19912`（Compose 容器显式传 `--listen 0.0.0.0:19912 --data-dir /data`），强制开启 CSPRNG 高熵令牌与常量时间比对会话鉴权。
   - 并发控制按 `ClusterLock(cid)` + `GlobalArtifactsRwLock` + `InspectRunning(cid)` 分层隔离：不同集群可并行部署与读取共享制品，同集群写任务冲突立即返回 `409 CONFLICT_ACTIVE_JOB`，12 项基础设施巡检自动避让集群写锁。
3. **编排覆写层安全守卫与威胁模型**：
   - 单管理员 Bearer Token 鉴权模型下，写入 `asset_overrides` 具备与运维操作员等同的编排执行权限；`asset_overrides.content` 与 `builtin_assets.content` 同为明文编排正文，凭据一律经 `cluster_secrets` 信封加密托管，严禁写入编排正文。
   - 写入或批量导入覆写资产前强制执行四道静态校验：① **白名单路径校验**（仅允许覆写官方 28 份资产对应的规范路径，拒绝路径穿越与任意文件名）；② **静态编译与沙盒语法校验**（Playbook/Role 走内存 Overlay 全量编译全部 7 份官方剧本，校验 Role `defaults` 为合法 YAML Mapping、任务内联模板语法与全部 `hosts.toml` 任务锁定 `mode: "0600"`；`.gtmpl` 模板走纯解析入口不求值；`specs/images.yaml` 在隔离沙盒试渲染校验非空 `ImagesFile`；YAML 拒绝行首 Tab 与无引号 `mode:`）；③ **零凭据拦截**（拒绝私钥 PEM 头与非注释行携带 `userinfo` 的 URL）；④ **可审计与可回滚**（记录 `updated_at_ms`、`source` 与基线 `base_builtin_sha256`，支持单条与全部一键恢复官方基线）。

---

## 铁律五：分支隔离与三级门禁纪律

1. **物理隔离与并发槽**：多代理分队开发必须使用独立 `git worktree` 分支隔离工作区，并按 `WT_SLOT=0..4` 绑定互不冲突的本地监听端口（主槽 `19912`，并发槽 `29912` / `39912` / `49912` / `59912`）与独立沙盒目录（`.gate/work-slot*`）。
2. **工作区洁净纪律**：严禁向 Git 仓库提交 `target/`、`web/node_modules/`、`web/dist/`、`.gate/`、`.env`、`data/`、`logs/`、`downloads/`、`pki/`、`rtkk_bak/` 或任何运行态挂载数据。
3. **三级门禁全绿合入**：任何代码、配置或文档合入 `main` 分支前，必须完整通过 [QUALITY_GATES_AND_VERIFICATION.md](./docs/QUALITY_GATES_AND_VERIFICATION.md) 定义的 **G1（静态守卫）**、**G2（严格编译、文档与单测）**、**G3（`step00`～`step09` 端到端门禁）** 全链路验证，并以 `bash scripts/gate/all.sh` 末行输出 `ALL GATES PASS` 作为唯一放行凭证。
