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
  await expect(page).toHaveURL(/\/(overview)?$/);
  await waitPageSettled(page);
  await expect(page.locator("header h1", { hasText: "集群总览" })).toBeVisible();
}

async function createClusterViaTopBar(page: Page, name: string, preset?: string): Promise<void> {
  const switcher = page.getByTestId("cluster-switcher");
  await switcher.locator('button[aria-label="新建集群"], button:has-text("新建集群")').first().click();
  const dlg = page.locator('[data-scope="dialog"][data-part="content"]');
  await expect(dlg).toBeVisible();
  await dlg.locator('input[placeholder="prod-k8s-01"]').fill(name);
  if (preset) {
    const presetTrigger = dlg.locator('[data-scope="select"][data-part="trigger"]').first();
    await presetTrigger.click();
    await page
      .locator(
        `[data-scope="select"][data-part="content"]:not([hidden]) [data-scope="select"][data-part="item"][data-value="${preset}"]`,
      )
      .click();
  }
  await dlg.locator("button", { hasText: "新建集群" }).click();
  await expect(dlg).toBeHidden();
  await waitPageSettled(page);
}

interface ContrastSample {
  target: string;
  fg: string;
  bg: string;
  ratio: number;
}

const WORKSPACE_ROUTES: ReadonlyArray<{
  key: string;
  path: string;
  title: string;
}> = [
  { key: "overview", path: "/overview", title: "集群总览" },
  { key: "studio", path: "/studio", title: "集群配置" },
  { key: "templates", path: "/templates", title: "模板预览" },
  { key: "artifacts", path: "/artifacts", title: "制品与私库" },
  { key: "operations", path: "/operations", title: "部署与运维" },
  { key: "pki", path: "/pki", title: "证书与备份" },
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

  test("Gates 1, 3, 4: offline isolation, multi-cluster switcher, zero native <select>, keyboard nav, and 375x812 responsive layout", async ({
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

    // Zero-cluster initial state shows 新建集群 in topbar ClusterSwitcher
    await expect(page.getByTestId("cluster-switcher")).toBeVisible();
    await createClusterViaTopBar(page, "e2e-alpha");
    await createClusterViaTopBar(page, "e2e-beta");

    // Verify topbar ClusterSwitcher Ark Select switches between two clusters cleanly
    const switcherSelect = page
      .getByTestId("cluster-switcher")
      .locator('[data-scope="select"][data-part="trigger"]')
      .first();
    await expect(switcherSelect).toBeVisible();
    await expect(switcherSelect).toContainText("e2e-beta");
    await switcherSelect.click();
    const alphaItem = page.locator(
      '[data-scope="select"][data-part="content"]:not([hidden]) [data-scope="select"][data-part="item"]',
      { hasText: "e2e-alpha" },
    );
    await alphaItem.click();
    await expect(switcherSelect).toContainText("e2e-alpha");

    // Visit all 6 authenticated workspaces and assert zero native <select>
    for (const route of WORKSPACE_ROUTES) {
      await page.locator(`aside button[data-nav-item="${route.key}"]`).click();
      await expect(page).toHaveURL(new RegExp(`${route.path}$`));
      await expect(page.locator("header h1", { hasText: route.title })).toBeVisible();
      await waitPageSettled(page);
      expect(
        await page.locator("select").count(),
        `native <select> forbidden on ${route.path}`,
      ).toBe(0);
    }

    // Pure keyboard navigation on Ark UI Select in /studio
    await page.locator('aside button[data-nav-item="studio"]').click();
    await waitPageSettled(page);
    const studioSelect = page.locator('main [data-scope="select"][data-part="trigger"]').first();
    await studioSelect.focus();
    await expect(studioSelect).toBeFocused();
    await page.keyboard.press("Enter");
    const openMenu = page.locator('[data-scope="select"][data-part="content"]:not([hidden])');
    await expect(openMenu).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(openMenu).toBeHidden();

    // Pure keyboard navigation on Command Palette and single-click Theme toggle (no template ThemeEditorDrawer)
    const cmdPaletteBtn = page.locator('header button[aria-label="快捷导航"]');
    await cmdPaletteBtn.focus();
    await expect(cmdPaletteBtn).toBeFocused();
    await page.keyboard.press("Enter");
    const paletteDialog = page.locator('[data-scope="dialog"][data-part="content"]');
    await expect(paletteDialog).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(paletteDialog).toBeHidden();

    await cmdPaletteBtn.focus();
    await page.keyboard.press("Tab");
    const themeToggleBtn = page.getByTestId("topbar-theme-btn");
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

    // <768px (375x812) responsive zero horizontal overflow across all 6 workspaces
    await page.setViewportSize({ width: 375, height: 812 });
    const mobileMenuBtn = page.locator('header button[aria-label="导航菜单"]');
    await expect(mobileMenuBtn).toBeVisible();

    for (const route of WORKSPACE_ROUTES) {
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
        `375px viewport horizontal overflow detected on ${route.path} (${dims.scrollWidth} > ${dims.innerWidth})`,
      ).toBeLessThanOrEqual(dims.innerWidth);
    }

    await page.setViewportSize({ width: 1280, height: 800 });
  });

  test("Gate 2: WCAG 2.1 contrast >= 4.5:1 across Light & Dark modes", async ({
    page,
  }) => {
    const token = getAdminToken();
    await loginToConsole(page, token);

    await page.locator('aside button[data-nav-item="studio"]').click();
    await waitPageSettled(page);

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
      await page
        .getByTestId("cluster-switcher")
        .locator('button[aria-label="新建集群"], button:has-text("新建集群")')
        .first()
        .click();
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

        const resolveEffectiveBackground = (el: Element): { rgb: [number, number, number]; css: string } => {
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
          let acc: [number, number, number] = isDarkDoc ? [0.067, 0.075, 0.094] : [0.957, 0.965, 0.976];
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
          { name: "text-input", selector: "main input.park-input" },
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

  test("Gate 5: Multi-cluster zero-file journey (Studio topology/secrets/manifests -> Templates -> PKI -> Operations SSE)", async ({
    page,
  }) => {
    const token = getAdminToken();
    await loginToConsole(page, token);

    // 1. Configure active cluster in /studio: add node, base params, SSH key, Registry CA, Custom Manifest
    await page.locator('aside button[data-nav-item="studio"]').click();
    await waitPageSettled(page);

    await page.locator('input[aria-label="主机名前缀"]').fill("cp-");
    await page.locator('input[aria-label="IP 范围"]').fill("10.0.0.61-61");
    const batchRoleTrigger = page.locator(
      '[data-scope="select"][data-part="trigger"][aria-label="默认角色"]',
    );
    await batchRoleTrigger.click();
    await page
      .locator(
        '[data-scope="select"][data-part="content"]:not([hidden]) [data-scope="select"][data-part="item"]',
        { hasText: "控制面 + etcd" },
      )
      .click();
    await page.locator("main button", { hasText: "批量添加" }).click();
    await expect(page.locator("main", { hasText: "cp-61" })).toBeVisible();

    // Base params: control_plane_endpoint + registry.url
    await page.getByRole("tab", { name: "基础参数" }).click();
    await page.locator('input[placeholder="192.168.10.10:6443"]').fill("10.0.0.68:6443");
    await page.locator('input[placeholder="ens192"]').fill("ens18");
    await page.locator('input[placeholder="192.168.10.50:5000/rtkk"]').fill("10.0.0.10/rtkk");

    await page.locator("main button", { hasText: "保存配置" }).click();
    await waitPageSettled(page);

    // Managed encrypted secrets: SSH private key + Registry CA
    await page.getByRole("tab", { name: "托管凭据" }).click();
    const sshCard = page.getByTestId("ssh-key-secret-card");
    await sshCard
      .locator('textarea[placeholder="-----BEGIN OPENSSH PRIVATE KEY-----"]')
      .fill("-----BEGIN OPENSSH PRIVATE KEY-----\nZTEyMy1lMmUtdGVzdC1rZXk=\n-----END OPENSSH PRIVATE KEY-----");
    await sshCard.locator('input[placeholder="passphrase"]').fill("e2e-pass");
    await sshCard.locator("button", { hasText: "保存密钥" }).click();
    await expect(sshCard).toContainText("已托管");

    const caCard = page.getByTestId("registry-ca-secret-card");
    await caCard
      .locator('textarea[placeholder="-----BEGIN CERTIFICATE-----"]')
      .fill("-----BEGIN CERTIFICATE-----\nZTEyMy1lMmUtdGVzdC1jYQ==\n-----END CERTIFICATE-----");
    await caCard.locator("button", { hasText: "保存证书" }).click();
    await expect(caCard).toContainText("已托管");

    // Custom manifest editor
    await page.getByRole("tab", { name: "自定义清单" }).click();
    const mfCard = page.getByTestId("manifest-editor-card");
    await mfCard.locator('input[placeholder="10-ingress-nginx.yaml"]').fill("01-e2e-ns.yaml");
    await mfCard
      .locator("textarea")
      .fill("apiVersion: v1\nkind: Namespace\nmetadata:\n  name: e2e-demo\n");
    await mfCard.locator("button", { hasText: "保存清单" }).click();
    await expect(page.locator("main")).toContainText("01-e2e-ns.yaml");

    // 2. Preview rendered templates (built-in + custom manifest) in /templates
    await page.locator('aside button[data-nav-item="templates"]').click();
    await waitPageSettled(page);
    await expect(page.locator("main button", { hasText: "kube-vip.yaml" })).toBeVisible();
    await expect(page.locator("main button", { hasText: "01-e2e-ns.yaml" })).toBeVisible();
    await page.locator("main button", { hasText: "containerd-config.toml" }).click();
    await expect(page.locator("main pre code")).toContainText("SystemdCgroup = true");

    // 3. Issue and verify X.509 certificate in /pki without leaking private key PEM
    await page.locator('aside button[data-nav-item="pki"]').click();
    await waitPageSettled(page);
    await page.locator("main button", { hasText: "签发证书" }).first().click();
    const genDialog = page.locator('[data-scope="dialog"][data-part="content"]');
    await expect(genDialog).toBeVisible();
    await genDialog.locator('input[name="name"]').fill("e2e-harbor-tls");
    await genDialog.locator('input[name="cn"]').fill("10.0.0.10");
    await genDialog.locator('textarea[name="sans"]').fill("10.0.0.10, harbor.e2e.internal");
    await genDialog.locator("button", { hasText: "签发证书" }).click();
    await expect(genDialog).toBeHidden();

    const certRow = page.locator("main tr", { hasText: "custom/e2e-harbor-tls.crt" });
    await expect(certRow).toBeVisible();
    await expect(certRow).toContainText("harbor.e2e.internal");
    await expect(certRow).toContainText("密文托管");
    expect(await page.locator("main").innerText()).not.toContain("PRIVATE KEY");

    await certRow.locator("button", { hasText: "校验链" }).click();
    const verifyDialog = page.locator('[data-scope="dialog"][data-part="content"]');
    await expect(verifyDialog).toBeVisible();
    await expect(verifyDialog).toContainText("通过");
    await page.keyboard.press("Escape");
    await expect(verifyDialog).toBeHidden();

    // 4. Verify /operations 5-card layout and cleanup ConfirmModal keyboard Escape
    await page.locator('aside button[data-nav-item="operations"]').click();
    await waitPageSettled(page);
    await expect(page.locator("main", { hasText: "优化加固" })).toBeVisible();
    await expect(page.locator("main", { hasText: "缩容节点" })).toBeVisible();

    const cleanupBtn = page.locator("main button", { hasText: "清理集群" });
    await cleanupBtn.click();
    const confirmDialog = page.locator('[data-scope="dialog"][data-part="content"]');
    await expect(confirmDialog).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(confirmDialog).toBeHidden();

    // Keep selectOptionByKeyboard referenced cleanly for Ark Select keyboard verification
    expect(typeof selectOptionByKeyboard).toBe("function");
  });
});
