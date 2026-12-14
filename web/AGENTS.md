# RTKK Park UI 前端工程约束（`web/`）

本文件定义 `web/` 子栈的专属工程纪律，与仓库根目录 [IRON_RULES.md](../IRON_RULES.md)、[AGENTS.md](../AGENTS.md)、[API_CONTRACT.md](../docs/API_CONTRACT.md) 及 [A1-CONVENTIONS-ENUMS-ROUTES.md](../docs/standards/A1-CONVENTIONS-ENUMS-ROUTES.md) 保持一致。

---

## 1. 技术栈与离线红线

1. **锁定依赖集**：仅允许使用 [A6-DEPENDENCY-BASELINE.md](../docs/standards/A6-DEPENDENCY-BASELINE.md) 核准的前端包（React `19`、TypeScript `5.7`、Vite `6`、`@ark-ui/react 5`、Tailwind CSS `v4`、`lucide-react`）。
2. **100% 纯离线渲染**：`index.html`、`src/**/*.css` 与 `src/**/*.{ts,tsx}` 严禁引用任何公网字体、CDN 脚本或外部 HTTP/HTTPS 资源；图标统一由 `lucide-react` 或内联 `<svg>` 提供。
3. **内网非 HTTPS 兼容**：`localStorage` 读写统一经 `src/lib/storage.ts` 的 `try / catch` 容错封装；剪贴板复制统一经 `src/lib/clipboard.ts`（优先 `navigator.clipboard.writeText`，回退隐藏 `<textarea>` + `document.execCommand("copy")`）。

---

## 2. 多集群六大工作区信息架构

1. **全局集群上下文与切换器**：`src/hooks/useActiveCluster.tsx` 持久化当前活跃 `cluster_id`；顶栏 `src/components/ClusterSwitcher.tsx` 基于 `@ark-ui/react` 提供多集群切换、`新建集群`、`导入配置`（`inventory.yaml`）、`克隆集群` 与 `删除集群`。
2. **六大托管工作区路由**：
   - `/overview`（`集群总览`）：多集群态势卡片、当前集群 12 项基础设施健康探针网格、定时巡检策略及 `优化加固` 标签联动；
   - `/studio`（`集群配置`）：节点拓扑、基础参数、Master/Worker/etcd 角色分档（`role_vars`）、SSH 私钥与私库 CA 密文托管、自定义清单编辑器及双栏修订对比回滚；
   - `/templates`（`模板预览`）：目标节点切换、内置 `.gtmpl` / `images.yaml` / 自定义清单实时渲染与 SHA256 摘要；
   - `/artifacts`（`制品与私库`）：全局共享 `<data_dir>/downloads/` 读写锁状态、流式 `上传制品`、`拉取制品`、私库探测/同步与 Harbor 透明镜像治理；
   - `/operations`（`部署与运维`）：`部署集群` / `优化加固` / `扩容节点` / `缩容节点` / `清理集群` 五大动作卡片、SSE 实时事件流、节点任务矩阵与失败任务 `stderr` 定位器；
   - `/pki`（`证书与备份`）：SQLite 证书有效期倒计时、`签发证书` / `校验链`、加密快照清单与 `下载归档` / `导出凭据`。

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
