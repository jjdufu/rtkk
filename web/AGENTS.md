# RTKK Park UI 前端工程约束（`web/`）

本文件定义 `web/` 子栈的专属工程纪律，与仓库根目录 [IRON_RULES.md](../IRON_RULES.md)、[AGENTS.md](../AGENTS.md)、[API_CONTRACT.md](../docs/API_CONTRACT.md) 及 [A1-CONVENTIONS-ENUMS-ROUTES.md](../docs/standards/A1-CONVENTIONS-ENUMS-ROUTES.md) 保持一致。

---

## 1. 技术栈与离线红线

1. **锁定依赖集**：仅允许使用 [A6-DEPENDENCY-BASELINE.md](../docs/standards/A6-DEPENDENCY-BASELINE.md) 核准的前端包（React `19`、TypeScript `5.7`、Vite `6`、`@ark-ui/react 5`、Tailwind CSS `v4`、`lucide-react`）。
2. **100% 纯离线渲染**：`index.html`、`src/**/*.css` 与 `src/**/*.{ts,tsx}` 严禁引用任何公网字体、CDN 脚本或外部 HTTP/HTTPS 资源；图标统一由 `lucide-react` 或内联 `<svg>` 提供。
3. **内网非 HTTPS 兼容**：`localStorage` 读写统一经 `src/lib/storage.ts` 的 `try / catch` 容错封装；剪贴板复制统一经 `src/lib/clipboard.ts`（优先 `navigator.clipboard.writeText`，回退隐藏 `<textarea>` + `document.execCommand("copy")`）。

---

## 2. 多集群工作区信息架构

1. **分组扁平导航**：`src/modules/registry.ts` 按三大业务分组声明 11 项侧栏直达入口，全站主业务页面零二级嵌套 Tab：
   - **集群运维**：`集群管理`（`/clusters`）、`概览巡检`（`/clusters/:id`）、`节点拓扑`（`/clusters/:id/nodes`）、`集群参数`（`/clusters/:id/config`）、`部署运维`（`/clusters/:id/deploy`）、`证书与备份`（`/clusters/:id/certs`）；
   - **离线资产**：`安装包缓存`（`/packages`）、`容器镜像`（`/images`）；
   - **平台中心**：`任务记录`（`/jobs` 与 `/jobs/:id`）、`下载源`（`/sources`）、`编排脚本`（`/assets`）。
2. **顶栏集群切换器与抽屉收纳**：7 个集群上下文页面在顶栏标题右侧展示 Ark UI 集群下拉切换器（URL 与 `activeClusterId` 同步）；`YAML 源码`、`自定义清单`、`预览渲染` 与 `托管 PKI` 统一以右侧抽屉按需展开。

---

## 3. TypeScript 严格模式与无障碍原语

1. **零静态绕过**：`tsconfig.json` 开启 `strict: true` 与 `noUncheckedIndexedAccess: true`；严禁出现 `: any`、`as any`、`<any>`、`@ts-ignore`、`@ts-expect-error`、`eslint-disable`。
2. **零原生阻塞控件**：严禁使用 `<select>`、`alert()`、`confirm()`、`prompt()`。下拉框、模态确认框、侧边抽屉、标签页、复选框与开关统一基于 `@ark-ui/react` 封装，具备完整键盘焦点环与 `Tab` / `Arrow` / `Enter` / `Escape` 导航。

---

## 4. Park UI 双色 Token、响应式与微文案

1. **语义变量与对比度**：`src/styles/tokens.css` 必须包含 `[hidden] { display: none !important; }`、`:root`（Light）与 `[data-theme="dark"]`（Dark）语义变量表；前景与背景对比度 `>= 4.5:1`。
2. **等宽数字对齐与窄屏零溢出**：所有 IP、端口、CIDR、字节体积、数量、耗时、时间戳、倒计时与 SHA256 摘要统一应用 `.tabular-nums`；所有页面覆盖加载、空态、错误 `重试` 与正常四态，`< 768px` 视口零横向滚动溢出。
3. **产品级极简微文案**：按钮、导航项与标签页仅用 2–4 字简练动词或领域名词；占位符仅给字面格式示例；高危操作模态框在正文陈述后果并保持按钮简短（`取消` / `删除` / `缩容` / `清理集群`）。

---

## 5. 本地校验命令

```bash
cd web && npm run typecheck && npm run build
python3 scripts/web-guard.py
python3 scripts/docs-and-plans-guard.py
```
