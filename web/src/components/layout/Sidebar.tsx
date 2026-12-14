import {
  ChevronsLeft,
  ChevronsRight,
  FileCode2,
  LayoutDashboard,
  LogOut,
  Package,
  Play,
  Server,
  ShieldCheck,
} from "lucide-react";
import type { ReactNode } from "react";
import type { AuthMeResponse } from "../../lib/api/auth";
import { SIDEBAR_ROUTES, type RouteKey } from "../../modules/registry";
import { Button } from "../primitives/Button";

const ROUTE_ICONS: Record<Exclude<RouteKey, "login">, ReactNode> = {
  overview: <LayoutDashboard size={15} />,
  studio: <Server size={15} />,
  templates: <FileCode2 size={15} />,
  artifacts: <Package size={15} />,
  operations: <Play size={15} />,
  pki: <ShieldCheck size={15} />,
};

interface NavGroup {
  readonly key: string;
  readonly title: string;
  readonly routeKeys: readonly Exclude<RouteKey, "login">[];
}

const NAV_GROUPS: readonly NavGroup[] = [
  { key: "cluster", title: "集群中心", routeKeys: ["overview", "studio", "templates"] },
  { key: "delivery", title: "交付运维", routeKeys: ["artifacts", "operations"] },
  { key: "security", title: "安全托管", routeKeys: ["pki"] },
];

export interface SidebarNavProps {
  activePath: string;
  authInfo: AuthMeResponse | null;
  collapsed?: boolean;
  showLogout?: boolean;
  onToggleCollapse?: () => void;
  onNavigate: (path: string) => void;
  onLogout: () => void;
}

export function SidebarNav({
  activePath,
  authInfo,
  collapsed = false,
  showLogout = false,
  onToggleCollapse,
  onNavigate,
  onLogout,
}: SidebarNavProps) {
  const routeByKey = new Map(SIDEBAR_ROUTES.map((r) => [r.key, r]));
  const versionTitle = authInfo
    ? `RTKK v${authInfo.version} · ${authInfo.bind_addr} · ${authInfo.data_dir}`
    : "RTKK";

  return (
    <div className="h-full flex flex-col justify-between select-none">
      <div className="space-y-3">
        <div
          className={`flex h-9 items-center ${
            collapsed ? "justify-center" : "pl-1.5 pr-0.5"
          }`}
        >
          <button
            type="button"
            onClick={() => onNavigate("/overview")}
            className={`flex items-center gap-2 min-w-0 rounded-md cursor-pointer ${
              collapsed ? "mx-auto justify-center" : ""
            }`}
            aria-label="RTKK"
          >
            <span
              className="inline-flex h-7 w-7 items-center justify-center rounded-md text-xs font-bold tracking-tight shrink-0"
              style={{
                backgroundColor: "var(--accent)",
                color: "var(--accent-fg)",
                boxShadow:
                  "0 2px 8px color-mix(in srgb, var(--accent) 40%, transparent), inset 0 1px 0 rgba(255, 255, 255, 0.28)",
              }}
            >
              R
            </span>
            {!collapsed ? (
              <span
                className="text-[15px] font-semibold tracking-tight truncate"
                style={{ color: "var(--text)" }}
              >
                RTKK
              </span>
            ) : null}
          </button>
        </div>

        <nav aria-label="主导航" className="space-y-0.5">
          {NAV_GROUPS.map((group, groupIdx) => {
            const items = group.routeKeys
              .map((k) => routeByKey.get(k))
              .filter((r): r is (typeof SIDEBAR_ROUTES)[number] => Boolean(r));
            if (items.length === 0) {
              return null;
            }
            return (
              <div key={group.key} className={!collapsed && groupIdx > 0 ? "pt-3" : ""}>
                {collapsed ? (
                  groupIdx > 0 ? (
                    <div
                      aria-hidden="true"
                      className="mx-1.5 my-2 border-t"
                      style={{ borderColor: "var(--border-subtle)" }}
                    />
                  ) : null
                ) : (
                  <div
                    className="px-2 pb-1 text-[11px] font-medium tracking-wide truncate"
                    style={{ color: "var(--sidebar-muted)" }}
                  >
                    {group.title}
                  </div>
                )}

                <ul className="space-y-0.5 list-none m-0 p-0">
                  {items.map((route) => {
                    const active =
                      route.path === "/overview"
                        ? activePath === "/" || activePath === "/overview"
                        : activePath.startsWith(route.path);
                    const iconNode = route.key !== "login" ? ROUTE_ICONS[route.key] : null;
                    return (
                      <li key={route.key}>
                        <button
                          type="button"
                          aria-current={active ? "page" : undefined}
                          aria-label={collapsed ? route.label : undefined}
                          title={collapsed ? route.label : undefined}
                          data-nav-item={route.key}
                          onClick={() => onNavigate(route.path)}
                          className={`group relative flex items-center rounded-lg text-[13px] transition-colors duration-150 ease-out cursor-pointer ${
                            collapsed
                              ? "h-9 w-9 mx-auto justify-center p-0"
                              : "w-full gap-2 px-2 py-1.5"
                          } ${active ? "font-semibold" : "font-medium rtkk-nav-item"}`}
                          style={
                            active
                              ? {
                                  backgroundColor: "var(--sidebar-active)",
                                  color: "var(--xblue)",
                                }
                              : {
                                  backgroundColor: "transparent",
                                  color: "var(--text-muted)",
                                }
                          }
                        >
                          {active ? (
                            <span
                              aria-hidden="true"
                              className={`absolute top-2 bottom-2 w-[2.5px] rounded-full ${
                                collapsed ? "-left-1.5" : "left-1"
                              }`}
                              style={{ backgroundColor: "var(--accent)" }}
                            />
                          ) : null}
                          <span
                            className="shrink-0 inline-flex items-center justify-center transition-colors duration-150"
                            style={{ color: active ? "var(--xblue)" : undefined }}
                          >
                            {iconNode}
                          </span>
                          {!collapsed ? <span className="truncate">{route.label}</span> : null}
                        </button>
                      </li>
                    );
                  })}
                </ul>
              </div>
            );
          })}
        </nav>
      </div>

      <div className="mt-3 pt-2 space-y-2">
        {showLogout ? (
          <div className="px-1">
            <Button
              variant="secondary"
              size="sm"
              icon={<LogOut size={13} />}
              onClick={onLogout}
              className="w-full"
            >
              退出
            </Button>
          </div>
        ) : null}

        <div
          className={`h-8 flex items-center ${
            collapsed ? "justify-center" : "pl-2 pr-0.5 justify-between"
          }`}
        >
          {!collapsed && authInfo ? (
            <span
              title={versionTitle}
              className="text-[11px] font-mono-code tabular-nums truncate"
              style={{ color: "color-mix(in srgb, var(--text-muted) 70%, transparent)" }}
            >
              v{authInfo.version}
            </span>
          ) : null}
          {onToggleCollapse ? (
            <button
              type="button"
              onClick={onToggleCollapse}
              aria-label={collapsed ? "展开导航栏" : "收起导航栏"}
              title={collapsed ? "展开导航栏 (⌘B)" : "收起导航栏 (⌘B)"}
              data-testid="sidebar-collapse-btn"
              className="inline-flex h-7 w-7 items-center justify-center rounded-md rtkk-btn-ghost cursor-pointer transition-colors"
            >
              {collapsed ? <ChevronsRight size={15} /> : <ChevronsLeft size={15} />}
            </button>
          ) : null}
        </div>
      </div>
    </div>
  );
}

export function DesktopSidebar(props: SidebarNavProps) {
  const collapsed = Boolean(props.collapsed);
  return (
    <aside
      data-testid="app-sidebar"
      data-collapsed={collapsed ? "true" : "false"}
      className={`hidden md:flex h-full bg-transparent flex-col justify-between shrink-0 transition-[width] duration-150 ease-out overflow-y-auto overflow-x-hidden ${
        collapsed ? "w-[52px] px-1.5 py-2.5" : "w-[156px] px-2 py-2.5"
      }`}
    >
      <SidebarNav {...props} />
    </aside>
  );
}
