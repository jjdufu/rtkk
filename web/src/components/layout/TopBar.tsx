import { LogOut, Menu, Moon, Sun } from "lucide-react";
import { formatThemeLabel, useTheme } from "../../lib/theme";
import type { TopBarSlot } from "../../lib/topbarContext";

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
  slot?: TopBarSlot | null;
  activeJobsCount: number;
  scrolled: boolean;
  onOpenMobileMenu: () => void;
  onNavigateToJobs: () => void;
  onLogout: () => void;
}

export function TopBar({
  pageTitle,
  slot,
  activeJobsCount,
  scrolled,
  onOpenMobileMenu,
  onNavigateToJobs,
  onLogout,
}: TopBarProps) {
  const { mode, toggleTheme } = useTheme();
  const themeLabel = formatThemeLabel(mode);

  return (
    <header
      data-testid="app-topbar"
      data-scrolled={scrolled ? "true" : "false"}
      className="absolute inset-x-0 top-0 z-30 h-12 rtkk-glass-topbar md:rounded-t-xl px-4 md:px-6 flex items-center justify-between gap-2.5 shrink-0"
    >
      <div className="flex items-center gap-2 min-w-0 flex-1">
        <button
          type="button"
          aria-label="导航菜单"
          onClick={onOpenMobileMenu}
          className="md:hidden inline-flex h-8 w-8 items-center justify-center rounded-md rtkk-btn-ghost shrink-0 cursor-pointer"
        >
          <Menu size={16} />
        </button>

        {slot?.left ? (
          <div className="flex items-center gap-2 min-w-0 flex-1">{slot.left}</div>
        ) : (
          <div className="flex items-center gap-2 min-w-0 flex-1">
            <h1
              key={pageTitle}
              className="text-[15px] font-semibold tracking-tight truncate m-0 rtkk-title-enter shrink-0"
              style={{ color: "var(--text)" }}
            >
              {pageTitle}
            </h1>
          </div>
        )}
      </div>

      <div className="flex items-center justify-end gap-1.5 shrink-0">
        {slot?.right ? (
          <>
            <div className="flex items-center gap-1.5 shrink-0">{slot.right}</div>
            <span
              aria-hidden="true"
              className="hidden sm:block h-4 w-px mx-0.5 shrink-0"
              style={{ backgroundColor: "var(--border)" }}
            />
          </>
        ) : null}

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
