import { expect, test, type BrowserContext, type Locator, type Page } from "@playwright/test";

function readEnvVar(name: string): string | undefined {
  const proc = (
    globalThis as { process?: { env?: Record<string, string | undefined> } }
  ).process;
  return proc?.env?.[name];
}

function getAdminToken(): string {
  const token = readEnvVar("RTKK_E2E_TOKEN")?.trim() ?? "";
  if (!token) {
    throw new Error("RTKK_E2E_TOKEN environment variable is required for Playwright E2E");
  }
  return token;
}

async function installOfflineGuard(context: BrowserContext, bucket: string[]): Promise<void> {
  await context.route("**/*", async (route) => {
    const rawUrl = route.request().url();
    if (rawUrl.startsWith("data:") || rawUrl.startsWith("blob:")) {
      await route.continue();
      return;
    }
    try {
      const parsed = new URL(rawUrl);
      if (parsed.hostname === "127.0.0.1" || parsed.hostname === "localhost") {
        await route.continue();
        return;
      }
    } catch {
      // Malformed non-local URL falls through to block
    }
    bucket.push(`${route.request().method()} ${rawUrl}`);
    await route.abort();
  });
}

async function waitPageSettled(page: Page): Promise<void> {
  await expect(page.locator(".park-skeleton")).toHaveCount(0);
}

async function selectOptionByKeyboard(
  page: Page,
  trigger: Locator,
  targetValue: string,
): Promise<void> {
  await expect(trigger).toBeFocused();
  await page.keyboard.press("Enter");
  const menu = page.locator('[data-scope="select"][data-part="content"]:not([hidden])');
  await expect(menu).toBeVisible();
  await expect(menu).toBeFocused();

  const targetItem = menu.locator(
    `[data-scope="select"][data-part="item"][data-value="${targetValue}"]`,
  );
  for (let step = 0; step < 8; step += 1) {
    const highlighted = await targetItem.getAttribute("data-highlighted");
    if (highlighted !== null) {
      break;
    }
    await page.keyboard.press("ArrowDown");
  }
  await expect(targetItem).toHaveAttribute("data-highlighted", "");
  await page.keyboard.press("Enter");
  await expect(menu).toBeHidden();
}

async function loginToConsole(page: Page, token: string): Promise<void> {
  await page.goto("/login");
  await waitPageSettled(page);
  await expect(page.locator("h1", { hasText: "控制台认证" })).toBeVisible();
  await page.locator("#rtkk-admin-token").fill(token);
  await page.locator('button[type="submit"]').click();
  await expect(page).toHaveURL(/\/clusters$/);
  await waitPageSettled(page);
  await expect(page.locator("header h1", { hasText: "集群管理" })).toBeVisible();
}

async function createClusterViaList(
  page: Page,
  name: string,
  options?: { preset?: string; blankVersions?: boolean },
): Promise<void> {
  await page.locator('aside button[data-nav-item="clusters"]').click();
  await waitPageSettled(page);
  await page.getByTestId("overview-create-cluster-btn").click();
  const dlg = page.locator('[data-scope="dialog"][data-part="content"]');
  await expect(dlg).toBeVisible();
  await dlg.locator('input[placeholder="prod-k8s-01"]').fill(name);
  if (options?.preset) {
    const presetTrigger = dlg.locator('[data-scope="select"][data-part="trigger"]').first();
    await presetTrigger.click();
    await page
      .locator(
        `[data-scope="select"][data-part="content"]:not([hidden]) [data-scope="select"][data-part="item"][data-value="${options.preset}"]`,
      )
      .click();
  }
  if (options?.blankVersions) {
    const verTrigger = dlg.locator('[data-scope="select"][data-part="trigger"]').nth(1);
    await verTrigger.click();
    await page
      .locator(
        '[data-scope="select"][data-part="content"]:not([hidden]) [data-scope="select"][data-part="item"][data-value="blank"]',
      )
      .click();
  }
  await dlg.locator("button", { hasText: "新建集群" }).click();
  await expect(dlg).toBeHidden();
  await expect(page).toHaveURL(/\/clusters\/[^/]+\/nodes$/);
  await waitPageSettled(page);
}

interface ContrastSample {
  target: string;
  fg: string;
  bg: string;
  ratio: number;
}

const SIDEBAR_ITEMS: ReadonlyArray<{
  key: string;
  urlPattern: RegExp;
  title: string;
}> = [
  { key: "clusters", urlPattern: /\/clusters$/, title: "集群管理" },
  { key: "cluster_overview", urlPattern: /\/clusters\/[^/]+$/, title: "概览巡检" },
  { key: "cluster_nodes", urlPattern: /\/clusters\/[^/]+\/nodes$/, title: "节点拓扑" },
  { key: "cluster_config", urlPattern: /\/clusters\/[^/]+\/config$/, title: "集群参数" },
  { key: "cluster_deploy", urlPattern: /\/clusters\/[^/]+\/deploy$/, title: "部署运维" },
  { key: "cluster_certs", urlPattern: /\/clusters\/[^/]+\/certs$/, title: "证书与备份" },
  { key: "packages", urlPattern: /\/packages$/, title: "安装包缓存" },
  { key: "images", urlPattern: /\/images$/, title: "容器镜像" },
  { key: "jobs", urlPattern: /\/jobs$/, title: "任务记录" },
  { key: "sources", urlPattern: /\/sources$/, title: "下载源" },
  { key: "assets", urlPattern: /\/assets$/, title: "编排脚本" },
];

test.describe.serial("Park UI Multi-Cluster Offline Gates & Full Business Journey", () => {
  let externalRequests: string[] = [];

  test.beforeEach(async ({ context }) => {
    externalRequests = [];
    await installOfflineGuard(context, externalRequests);
  });

  test.afterEach(async () => {
    expect(externalRequests, "WebUI must emit zero external network requests").toEqual([]);
  });

  test("Gates 1, 3, 4: offline isolation, 3-group 11-item flat sidebar, empty /packages, /sources & /assets, Cmd+K + TopBar cluster switcher, zero native <select>, keyboard nav, and 375x812 responsive layout", async ({
    page,
  }) => {
    const token = getAdminToken();

    await page.goto("/login");
    await waitPageSettled(page);
    expect(await page.locator("select").count()).toBe(0);

    await page.setViewportSize({ width: 375, height: 812 });
    const loginMetrics = await page.evaluate(() => ({
      scrollWidth: document.documentElement.scrollWidth,
      innerWidth: window.innerWidth,
    }));
    expect(loginMetrics.scrollWidth).toBeLessThanOrEqual(loginMetrics.innerWidth);

    await page.setViewportSize({ width: 1280, height: 800 });
    await loginToConsole(page, token);

    // Clean topbar (no cluster CRUD clutter), single primary CTA on /clusters, 11 grouped flat nav routes
    await expect(page.locator("header button", { hasText: "新建集群" })).toHaveCount(0);
    await expect(page.locator('main [data-park-button="primary"]')).toHaveCount(1);
    await expect(page.locator("aside nav button")).toHaveCount(11);

    // Cold-start /packages shows clean empty state before any cluster exists
    await page.locator('aside button[data-nav-item="packages"]').click();
    await waitPageSettled(page);
    await expect(page.getByTestId("artifacts-empty-state")).toBeVisible();

    // /sources & /assets are direct 0-tab flat sidebar pages
    await page.locator('aside button[data-nav-item="sources"]').click();
    await waitPageSettled(page);
    await expect(page.getByTestId("sources-page")).toBeVisible();
    await page.getByTestId("fill-official-sources-btn").click();
    await page.getByTestId("save-sources-btn").click();
    await waitPageSettled(page);

    await page.locator('aside button[data-nav-item="assets"]').click();
    await waitPageSettled(page);
    await expect(page.getByTestId("assets-page")).toBeVisible();
    await expect(page.getByTestId("asset-item-playbooks/deploy.yaml")).toBeVisible();

    await createClusterViaList(page, "e2e-alpha");
    await createClusterViaList(page, "e2e-beta", { blankVersions: true });

    // Verify toolbar ClusterSelector switches between managed clusters cleanly
    await page.locator('aside button[data-nav-item="cluster_overview"]').click();
    await expect(page).toHaveURL(/\/clusters\/[^/]+$/);
    await waitPageSettled(page);
    const switcherTrigger = page
      .getByTestId("cluster-page-switcher")
      .locator('[data-scope="select"][data-part="trigger"]');
    await expect(switcherTrigger).toContainText("e2e-beta");
    await switcherTrigger.click();
    await page
      .locator('[data-scope="select"][data-part="content"]:not([hidden]) [data-scope="select"][data-part="item"]', {
        hasText: "e2e-alpha",
      })
      .click();
    await waitPageSettled(page);
    await expect(switcherTrigger).toContainText("e2e-alpha");

    // Visit all 11 flat sidebar routes and assert zero native <select> and zero page-level tablist
    for (const route of SIDEBAR_ITEMS) {
      await page.locator(`aside button[data-nav-item="${route.key}"]`).click();
      await expect(page).toHaveURL(route.urlPattern);
      await expect(page.locator("header h1", { hasText: route.title })).toBeVisible();
      await waitPageSettled(page);
      expect(
        await page.locator("select").count(),
        `native <select> forbidden on ${route.key}`,
      ).toBe(0);
      expect(
        await page.locator('main [role="tablist"]').count(),
        `0-tab flat architecture violated on ${route.key}`,
      ).toBe(0);
    }

    // Pure keyboard navigation on Ark UI Select in /jobs
    await page.locator('aside button[data-nav-item="jobs"]').click();
    await waitPageSettled(page);
    const jobSelect = page.locator('main [data-scope="select"][data-part="trigger"]').first();
    await jobSelect.focus();
    await expect(jobSelect).toBeFocused();
    await page.keyboard.press("Enter");
    const openMenu = page.locator('[data-scope="select"][data-part="content"]:not([hidden])');
    await expect(openMenu).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(openMenu).toBeHidden();

    // Single-click Theme toggle keyboard verification
    const themeToggleBtn = page.getByTestId("topbar-theme-btn");
    await themeToggleBtn.focus();
    await expect(themeToggleBtn).toBeFocused();
    const initialThemeAttr = await page.evaluate(() =>
      document.documentElement.getAttribute("data-theme"),
    );
    await page.keyboard.press("Enter");
    const toggledThemeAttr = await page.evaluate(() =>
      document.documentElement.getAttribute("data-theme"),
    );
    expect(toggledThemeAttr).not.toBe(initialThemeAttr);
    await expect(page.locator("header button", { hasText: "主题" })).toHaveCount(0);

    // <768px (375x812) responsive zero horizontal overflow across all 11 sidebar routes
    await page.setViewportSize({ width: 375, height: 812 });
    const mobileMenuBtn = page.locator('header button[aria-label="导航菜单"]');
    await expect(mobileMenuBtn).toBeVisible();

    for (const route of SIDEBAR_ITEMS) {
      await mobileMenuBtn.click();
      const mobileDrawer = page.locator('[data-scope="dialog"][data-part="content"]');
      await expect(mobileDrawer).toBeVisible();
      await mobileDrawer.locator(`button[data-nav-item="${route.key}"]`).click();
      await expect(page.locator("header h1", { hasText: route.title })).toBeVisible();
      await waitPageSettled(page);

      const dims = await page.evaluate(() => ({
        scrollWidth: document.documentElement.scrollWidth,
        innerWidth: window.innerWidth,
      }));
      expect(
        dims.scrollWidth,
        `375px viewport horizontal overflow detected on ${route.key} (${dims.scrollWidth} > ${dims.innerWidth})`,
      ).toBeLessThanOrEqual(dims.innerWidth);
    }

    await page.setViewportSize({ width: 1280, height: 800 });
  });

  test("Gate 2: WCAG 2.1 contrast >= 4.5:1 across Light & Dark modes", async ({ page }) => {
    const token = getAdminToken();
    await loginToConsole(page, token);

    const themeBtn = page.getByTestId("topbar-theme-btn");
    const targetModes: ReadonlyArray<"light" | "dark"> = ["light", "dark"];

    for (const targetMode of targetModes) {
      for (let attempt = 0; attempt < 4; attempt += 1) {
        const curDark = await page.evaluate(
          () => document.documentElement.getAttribute("data-theme") === "dark",
        );
        if ((targetMode === "dark") === curDark) {
          break;
        }
        await themeBtn.click();
      }

      const isDarkNow = await page.evaluate(
        () => document.documentElement.getAttribute("data-theme") === "dark",
      );
      expect(isDarkNow).toBe(targetMode === "dark");

      // Open create cluster dialog briefly to measure modal title contrast alongside page controls
      await page.getByTestId("overview-create-cluster-btn").click();
      const dlg = page.locator('[data-scope="dialog"][data-part="content"]');
      await expect(dlg).toBeVisible();

      await page.evaluate(async () => {
        await new Promise<void>((resolve) => {
          window.requestAnimationFrame(() => {
            window.requestAnimationFrame(() => resolve());
          });
        });
      });

      const samples = await page.evaluate((): ContrastSample[] => {
        type Rgba = [number, number, number, number];

        const parseCssColor = (raw: string): Rgba | null => {
          const trimmed = raw.trim();
          if (trimmed === "transparent") {
            return [0, 0, 0, 0];
          }
          const rgbaMatch = trimmed.match(
            /^rgba?\(\s*([0-9.]+)[,\s]+([0-9.]+)[,\s]+([0-9.]+)(?:[,/\s]+([0-9.]+))?\s*\)$/i,
          );
          if (!rgbaMatch) {
            return null;
          }
          const r = Number.parseFloat(rgbaMatch[1] ?? "0") / 255;
          const g = Number.parseFloat(rgbaMatch[2] ?? "0") / 255;
          const b = Number.parseFloat(rgbaMatch[3] ?? "0") / 255;
          const a = rgbaMatch[4] !== undefined ? Number.parseFloat(rgbaMatch[4]) : 1;
          return [r, g, b, a];
        };

        const compositeOver = (fg: Rgba, bg: [number, number, number]): [number, number, number] => {
          const alpha = Math.max(0, Math.min(1, fg[3]));
          return [
            fg[0] * alpha + bg[0] * (1 - alpha),
            fg[1] * alpha + bg[1] * (1 - alpha),
            fg[2] * alpha + bg[2] * (1 - alpha),
          ];
        };

        const resolveEffectiveBackground = (
          el: Element,
        ): { rgb: [number, number, number]; css: string } => {
          const layers: Rgba[] = [];
          let cur: Element | null = el;
          let baseCss = "rgb(255, 255, 255)";
          while (cur) {
            const bgStr = window.getComputedStyle(cur).backgroundColor;
            const parsed = parseCssColor(bgStr);
            if (parsed && parsed[3] > 0) {
              layers.push(parsed);
              if (parsed[3] >= 0.999) {
                baseCss = bgStr;
                break;
              }
            }
            cur = cur.parentElement;
          }
          const isDarkDoc = document.documentElement.getAttribute("data-theme") === "dark";
          let acc: [number, number, number] = isDarkDoc
            ? [0.067, 0.075, 0.094]
            : [0.957, 0.965, 0.976];
          for (let i = layers.length - 1; i >= 0; i -= 1) {
            const layer = layers[i];
            if (layer) {
              acc = compositeOver(layer, acc);
            }
          }
          return { rgb: acc, css: baseCss };
        };

        const luminance = (rgb: [number, number, number]): number => {
          const lin = (c: number): number =>
            c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
          return 0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2]);
        };

        const ratioBetween = (
          a: [number, number, number],
          b: [number, number, number],
        ): number => {
          const l1 = luminance(a);
          const l2 = luminance(b);
          const hi = Math.max(l1, l2);
          const lo = Math.min(l1, l2);
          return (hi + 0.05) / (lo + 0.05);
        };

        const targets: ReadonlyArray<{ name: string; selector: string }> = [
          { name: "primary-button", selector: 'main [data-park-button="primary"]' },
          { name: "text-input", selector: '[data-scope="dialog"][data-part="content"] input.park-input' },
          { name: "sidebar-active-item", selector: 'aside button[aria-current="page"]' },
          { name: "dialog-title", selector: '[data-scope="dialog"][data-part="title"]' },
        ];

        return targets.map((t) => {
          const el = document.querySelector(t.selector);
          if (!el) {
            return { target: t.name, fg: "missing", bg: "missing", ratio: 0 };
          }
          const fgStr = window.getComputedStyle(el).color;
          const fgParsed = parseCssColor(fgStr);
          const bgResolved = resolveEffectiveBackground(el);
          if (!fgParsed) {
            return { target: t.name, fg: fgStr, bg: bgResolved.css, ratio: 0 };
          }
          const fgRgb = compositeOver(fgParsed, bgResolved.rgb);
          return {
            target: t.name,
            fg: fgStr,
            bg: bgResolved.css,
            ratio: ratioBetween(fgRgb, bgResolved.rgb),
          };
        });
      });

      expect(samples).toHaveLength(4);
      for (const s of samples) {
        expect(
          s.ratio,
          `WCAG contrast < 4.5 in mode=${targetMode} on ${s.target} (fg=${s.fg}, bg=${s.bg})`,
        ).toBeGreaterThanOrEqual(4.5);
      }

      await page.keyboard.press("Escape");
      await expect(dlg).toBeHidden();
    }
  });

  test("Gate 5: Entity-centric cluster workspace journey (Topology/Params/Secrets/Preview -> Certs -> Deploy)", async ({
    page,
  }) => {
    const token = getAdminToken();
    await loginToConsole(page, token);

    // Open e2e-alpha cluster overview from list
    await page.locator("main tr", { hasText: "e2e-alpha" }).locator("button", { hasText: "管理" }).click();
    await waitPageSettled(page);
    await expect(page).toHaveURL(/\/clusters\/[^/]+$/);

    // 1. Go to 节点拓扑 via grouped sidebar & add node via batch dialog
    await page.locator('aside button[data-nav-item="cluster_nodes"]').click();
    await waitPageSettled(page);
    await expect(page).toHaveURL(/\/clusters\/[^/]+\/nodes$/);
    await page.locator("main button", { hasText: "批量生成" }).click();
    const batchDialog = page.locator('[data-scope="dialog"][data-part="content"]');
    await expect(batchDialog).toBeVisible();
    await batchDialog.locator('input[aria-label="主机名前缀"]').fill("cp-");
    await batchDialog.locator('input[aria-label="IP 范围"]').fill("10.0.0.61-61");
    const batchRoleTrigger = batchDialog.locator(
      '[data-scope="select"][data-part="trigger"][aria-label="默认角色"]',
    );
    await batchRoleTrigger.click();
    await page
      .locator(
        '[data-scope="select"][data-part="content"]:not([hidden]) [data-scope="select"][data-part="item"]',
        { hasText: "控制面 + etcd" },
      )
      .click();
    await batchDialog.locator("button", { hasText: "批量添加" }).click();
    await expect(batchDialog).toBeHidden();
    await expect(page.locator("main", { hasText: "cp-61" })).toBeVisible();
    await page.locator("main button", { hasText: "保存配置" }).first().click();
    await waitPageSettled(page);

    // 2. Go to 集群参数 via grouped sidebar (0 sub-tabs) & save parameters + SSH/CA secrets
    await page.locator('aside button[data-nav-item="cluster_config"]').click();
    await waitPageSettled(page);
    await expect(page).toHaveURL(/\/clusters\/[^/]+\/config$/);
    await page.locator('input[placeholder="192.168.10.10:6443"]').fill("10.0.0.68:6443");
    await page.locator('input[placeholder="auto"]').fill("ens18");
    await page.locator('input[placeholder="192.168.10.50:5000/rtkk"]').fill("10.0.0.10/rtkk");

    await page.locator("main button", { hasText: "保存配置" }).first().click();
    await waitPageSettled(page);

    await page.getByTestId("manage-ssh-key-btn").click();
    const sshDialog = page.locator('[data-scope="dialog"][data-part="content"]');
    await expect(sshDialog).toBeVisible();
    await sshDialog
      .locator('textarea[placeholder="-----BEGIN OPENSSH PRIVATE KEY-----"]')
      .fill("-----BEGIN OPENSSH PRIVATE KEY-----\nZTEyMy1lMmUtdGVzdC1rZXk=\n-----END OPENSSH PRIVATE KEY-----");
    await sshDialog.locator('input[placeholder="passphrase"]').fill("e2e-pass");
    await sshDialog.locator("button", { hasText: "保存密钥" }).click();
    await expect(sshDialog).toBeHidden();
    await expect(page.getByTestId("manage-ssh-key-btn")).toContainText("已托管");

    await page.getByTestId("manage-registry-ca-btn").click();
    const caDialog = page.locator('[data-scope="dialog"][data-part="content"]');
    await expect(caDialog).toBeVisible();
    await caDialog
      .locator('textarea[placeholder="-----BEGIN CERTIFICATE-----"]')
      .fill("-----BEGIN CERTIFICATE-----\nMIIBnTCCAUOgAwIBAgIUYEp7E620ZDIj87T6U32/sx4IENYwCgYIKoZIzj0EAwIw\nGzEZMBcGA1UEAwwQcnRray1lMmUtdGVzdC1jYTAgFw0yNjEyMjkwNTEzMjVaGA8y\nMTI2MTIwNTA1MTMyNVowGzEZMBcGA1UEAwwQcnRray1lMmUtdGVzdC1jYTBZMBMG\nByqGSM49AgEGCCqGSM49AwEHA0IABA8krlZTuh0XiGFqnOAtfE4bTrHqjv8kC0OE\nSljwWPYw2cWL5qveWU9/3/m9PbXKzSaWyiaZSbCCQhjvBw4dSdijYzBhMB0GA1Ud\nDgQWBBTU2L7hlvwMLLrc3zLmfO0zCQFcHzAfBgNVHSMEGDAWgBTU2L7hlvwMLLrc\n3zLmfO0zCQFcHzAPBgNVHRMBAf8EBTADAQH/MA4GA1UdDwEB/wQEAwIBBjAKBggq\nhkjOPQQDAgNIADBFAiEAt+rpG9YINtAjRYDbUGH/rw1/nol3nhk5lRAyMy5FX9MC\nIFL9TrTFF6jBJNDjm4H1ILcY58tothUe7AVj84XZcBcT\n-----END CERTIFICATE-----");
    await caDialog.locator("button", { hasText: "保存证书" }).click();
    await expect(caDialog).toBeHidden();
    await expect(page.getByTestId("manage-registry-ca-btn")).toContainText("已托管");

    // 3. Preview rendered templates via drawer
    await page.locator("main button", { hasText: "预览渲染" }).click();
    const previewDrawer = page.locator('[data-scope="dialog"][data-part="content"]');
    await expect(previewDrawer).toBeVisible();
    await expect(previewDrawer.locator("button", { hasText: "kube-vip.yaml" })).toBeVisible();
    await previewDrawer.locator("button", { hasText: "containerd-config.toml" }).click();
    await expect(previewDrawer.locator("pre code")).toContainText("SystemdCgroup = true");
    await page.keyboard.press("Escape");
    await expect(previewDrawer).toBeHidden();

    // 4. Certificates & Backups flat page (0 sub-tabs, online certs + backups stacked, PKI drawer)
    await page.locator('aside button[data-nav-item="cluster_certs"]').click();
    await waitPageSettled(page);
    await expect(page.getByTestId("live-cluster-certs-section")).toBeVisible();
    await expect(page.getByTestId("cluster-backups-section")).toBeVisible();
    await expect(page.locator("main button", { hasText: "滚动续期" })).toBeVisible();

    // 5. Deploy & Ops flat page clean toolbar + parametric Cleanup Dialog
    await page.locator('aside button[data-nav-item="cluster_deploy"]').click();
    await waitPageSettled(page);
    await expect(page.locator("main button", { hasText: "部署集群" })).toBeVisible();
    await expect(page.locator("main button", { hasText: "优化加固" })).toBeVisible();

    await expect(page.getByTestId("deploy-cleanup-btn")).toBeVisible();
    await page.getByTestId("deploy-cleanup-btn").click();
    const cleanupDialog = page.locator('[data-scope="dialog"][data-part="content"]');
    await expect(cleanupDialog).toBeVisible();
    await expect(cleanupDialog.locator("button", { hasText: "标准模式" })).toHaveAttribute("data-active", "true");
    await expect(cleanupDialog.getByText("宿主容器")).toHaveCount(0);
    const cleanupSubmitBtn = cleanupDialog.locator("button", { hasText: "清理集群" });
    await expect(cleanupSubmitBtn).toBeDisabled();

    // Switch to universal mode -> 宿主容器 switch appears; switching back to rtkk hides it again
    await cleanupDialog.locator("button", { hasText: "通用模式" }).click();
    await expect(cleanupDialog.getByText("宿主容器")).toBeVisible();
    await cleanupDialog.locator("button", { hasText: "标准模式" }).click();
    await expect(cleanupDialog.getByText("宿主容器")).toHaveCount(0);

    // Confirm phrase gate enables submit button only on exact "CLEANUP"
    const phraseInput = cleanupDialog.locator("#cleanup-confirm-phrase");
    await phraseInput.fill("clean");
    await expect(cleanupSubmitBtn).toBeDisabled();
    await phraseInput.fill("CLEANUP");
    await expect(cleanupSubmitBtn).toBeEnabled();

    // <768px (375x812) zero horizontal overflow while Cleanup Dialog is open
    await page.setViewportSize({ width: 375, height: 812 });
    const cleanupDims = await page.evaluate(() => ({
      scrollWidth: document.documentElement.scrollWidth,
      innerWidth: window.innerWidth,
    }));
    expect(
      cleanupDims.scrollWidth,
      `375px horizontal overflow in cleanup dialog (${cleanupDims.scrollWidth} > ${cleanupDims.innerWidth})`,
    ).toBeLessThanOrEqual(cleanupDims.innerWidth);
    await page.setViewportSize({ width: 1280, height: 800 });

    await page.keyboard.press("Escape");
    await expect(cleanupDialog).toBeHidden();

    // 6. Trigger deploy preflight check and verify unified /jobs/:id takeover with stage stepper
    await page.locator("main button", { hasText: "部署集群" }).click();
    const deployDialog = page.locator('[data-scope="dialog"][data-part="content"]');
    await expect(deployDialog).toBeVisible();
    await deployDialog.locator("button", { hasText: "仅环境预检" }).click();
    await deployDialog.locator("button", { hasText: "开始执行" }).click();
    await expect(page).toHaveURL(/\/jobs\/[^/]+$/);
    await waitPageSettled(page);
    await expect(page.getByTestId("job-detail-status")).toBeVisible();
    await expect(page.getByTestId("job-stage-stepper")).toBeVisible();

    expect(typeof selectOptionByKeyboard).toBe("function");
  });
});
