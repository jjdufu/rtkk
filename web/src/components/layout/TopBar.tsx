import { LogOut, Menu, Moon, Search, Sun } from "lucide-react";
import { formatThemeLabel, useTheme } from "../../lib/theme";

export function AutoThemeIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.85}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      className="h-4 w-4 shrink-0"
    >
      <path d="M12 2.2L14.8 5H19V9.2L21.8 12L19 14.8V19H14.8L12 21.8L9.2 19H5V14.8L2.2 12L5 9.2V5H9.2L12 2.2Z" />
      <path d="M9.4 15.3L12 8.3L14.6 15.3" />
      <path d="M10.25 13.35H13.75" />
    </svg>
  );
}

export interface TopBarProps {
  pageTitle: string;
  activeJobsCount: number;
  scrolled: boolean;
  onOpenMobileMenu: () => void;
  onOpenCommandPalette: () => void;
  onNavigateToJobs: () => void;
  onLogout: () => void;
}

export function TopBar({
  pageTitle,
  activeJobsCount,
  scrolled,
  onOpenMobileMenu,
  onOpenCommandPalette,
  onNavigateToJobs,
  onLogout,
}: TopBarProps) {
  const { mode, toggleTheme } = useTheme();
  const themeLabel = formatThemeLabel(mode);

  return (
    <header
      data-testid="app-topbar"
      data-scrolled={scrolled ? "true" : "false"}
      className="absolute inset-x-0 top-0 z-30 h-12 rtkk-glass-topbar md:rounded-t-xl px-4 md:px-6 flex items-center justify-between md:grid md:grid-cols-[1fr_minmax(220px,400px)_1fr] gap-3 shrink-0"
    >
      <div className="flex items-center gap-2 min-w-0">
        <button
          type="button"
          aria-label="导航菜单"
          onClick={onOpenMobileMenu}
          className="md:hidden inline-flex h-8 w-8 items-center justify-center rounded-md rtkk-btn-ghost shrink-0 cursor-pointer"
        >
          <Menu size={16} />
        </button>

        <h1
          key={pageTitle}
          className="text-[15px] font-semibold tracking-tight truncate m-0 rtkk-title-enter"
          style={{ color: "var(--text)" }}
        >
          {pageTitle}
        </h1>
      </div>

      <div className="flex flex-1 md:flex-none justify-center min-w-0">
        <button
          type="button"
          data-testid="global-cmdk-trigger"
          onClick={onOpenCommandPalette}
          aria-label="快捷导航"
          className="inline-flex h-8 w-8 sm:w-full max-w-[400px] items-center justify-center sm:justify-between gap-2 rounded-md border px-2 sm:px-3 text-xs transition-[background-color,border-color,color] duration-150 cursor-pointer"
          style={{
            backgroundColor: "color-mix(in srgb, var(--control-bg) 78%, transparent)",
            borderColor: "var(--border-subtle)",
            color: "var(--text-muted)",
          }}
        >
          <span className="inline-flex items-center gap-2 min-w-0">
            <Search size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
            <span className="hidden sm:inline truncate">搜索集群或页面…</span>
          </span>
          <kbd
            className="hidden sm:inline-block rounded px-1.5 py-0.5 text-[10px] font-mono-code shrink-0"
            style={{
              backgroundColor: "var(--bg)",
              color: "var(--text-muted)",
            }}
          >
            ⌘K
          </kbd>
        </button>
      </div>

      <div className="flex items-center justify-end gap-1.5 shrink-0 md:justify-self-end">
        {activeJobsCount > 0 ? (
          <button
            type="button"
            onClick={onNavigateToJobs}
            className="park-badge park-badge-warn tabular-nums font-mono-code cursor-pointer shrink-0 hidden sm:inline-flex"
          >
            <span
              className="w-1.5 h-1.5 rounded-full inline-block shrink-0"
              style={{ backgroundColor: "var(--status-warn-fg)" }}
            />
            <span>运行中 {activeJobsCount}</span>
          </button>
        ) : null}

        <button
          type="button"
          onClick={toggleTheme}
          aria-label={`切换主题：${themeLabel}`}
          title={`主题：${themeLabel}`}
          data-testid="topbar-theme-btn"
          className="inline-flex h-8 w-8 items-center justify-center rounded-md rtkk-btn-ghost shrink-0 cursor-pointer transition-colors"
        >
          {mode === "auto" ? (
            <AutoThemeIcon />
          ) : mode === "dark" ? (
            <Moon size={16} />
          ) : (
            <Sun size={16} />
          )}
        </button>

        <button
          type="button"
          onClick={onLogout}
          aria-label="退出"
          title="退出"
          data-testid="topbar-logout-btn"
          className="hidden md:inline-flex h-8 w-8 items-center justify-center rounded-md rtkk-btn-ghost shrink-0 cursor-pointer transition-colors"
        >
          <LogOut size={15} />
        </button>
      </div>
    </header>
  );
}
