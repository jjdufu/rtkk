import {
  ChevronsLeft,
  ChevronsRight,
  History,
  LogOut,
  Package,
  Server,
} from "lucide-react";
import type { ReactNode } from "react";
import type { AuthMeResponse } from "../../lib/api/auth";
import { SIDEBAR_ROUTES, type RouteKey } from "../../modules/registry";
import { Button } from "../primitives/Button";

const ROUTE_ICONS: Partial<Record<RouteKey, ReactNode>> = {
  clusters: <Server size={15} />,
  artifacts: <Package size={15} />,
  jobs: <History size={15} />,
};

export interface SidebarNavProps {
  activeRouteKey: RouteKey;
  authInfo: AuthMeResponse | null;
  collapsed?: boolean;
  showLogout?: boolean;
  onToggleCollapse?: () => void;
  onNavigate: (path: string) => void;
  onLogout: () => void;
}

export function SidebarNav({
  activeRouteKey,
  authInfo,
  collapsed = false,
  showLogout = false,
  onToggleCollapse,
  onNavigate,
  onLogout,
}: SidebarNavProps) {
  const versionTitle = authInfo
    ? `RTKK v${authInfo.version} · ${authInfo.bind_addr} · ${authInfo.data_dir}`
    : "RTKK";

  return (
    <div className="h-full flex flex-col justify-between select-none">
      <div className="space-y-4">
        <div
          className={`flex h-9 items-center ${
            collapsed ? "justify-center" : "pl-1.5 pr-0.5"
          }`}
        >
          <button
            type="button"
            onClick={() => onNavigate("/clusters")}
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

        <nav aria-label="主导航">
          <ul className="space-y-1 list-none m-0 p-0">
            {SIDEBAR_ROUTES.map((route) => {
              const active =
                route.key === activeRouteKey ||
                (route.key === "clusters" && activeRouteKey === "cluster_detail") ||
                (route.key === "jobs" && activeRouteKey === "job_detail");
              const iconNode = ROUTE_ICONS[route.key] ?? null;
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
                        : "w-full gap-2.5 pl-3 pr-2 py-2"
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
