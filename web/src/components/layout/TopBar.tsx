import { Menu, Palette, Search } from "lucide-react";
import { ClusterSwitcher } from "../ClusterSwitcher";
import { Button } from "../primitives/Button";

export interface TopBarProps {
  pageTitle: string;
  activeJobsCount: number;
  onOpenMobileMenu: () => void;
  onOpenThemeEditor: () => void;
  onOpenCommandPalette: () => void;
  onNavigateToOperations: () => void;
}

export function TopBar({
  pageTitle,
  activeJobsCount,
  onOpenMobileMenu,
  onOpenThemeEditor,
  onOpenCommandPalette,
  onNavigateToOperations,
}: TopBarProps) {
  return (
    <header
      className="min-h-14 py-2 px-3 md:px-6 border-b flex flex-wrap items-center justify-between gap-2 shrink-0"
      style={{
        backgroundColor: "var(--bg)",
        borderColor: "var(--border)",
      }}
    >
      <div className="flex items-center gap-2 min-w-0 flex-1">
        <Button
          variant="secondary"
          size="sm"
          aria-label="导航菜单"
          icon={<Menu size={15} />}
          onClick={onOpenMobileMenu}
          className="md:hidden shrink-0"
        />
        <h1 className="text-sm sm:text-base font-semibold truncate m-0 shrink-0" style={{ color: "var(--text)" }}>
          {pageTitle}
        </h1>
        <div className="min-w-0">
          <ClusterSwitcher />
        </div>
        {activeJobsCount > 0 ? (
          <button
            type="button"
            onClick={onNavigateToOperations}
            className="park-badge tabular-nums font-mono-code cursor-pointer shrink-0 hidden sm:inline-flex"
          >
            <span
              className="w-2 h-2 inline-block shrink-0"
              style={{ backgroundColor: "var(--warning)", borderRadius: "99px" }}
            />
            <span>运行中 · {activeJobsCount}</span>
          </button>
        ) : null}
      </div>

      <div className="flex items-center gap-1.5 shrink-0">
        <Button
          variant="secondary"
          size="sm"
          icon={<Search size={13} />}
          onClick={onOpenCommandPalette}
          aria-label="快捷导航"
        >
          <span className="hidden sm:inline">导航</span>
          <span className="font-mono-code text-[11px] opacity-75">⌘K</span>
        </Button>
        <Button
          variant="secondary"
          size="sm"
          icon={<Palette size={14} />}
          onClick={onOpenThemeEditor}
        >
          <span className="hidden sm:inline">主题</span>
        </Button>
      </div>
    </header>
  );
}
