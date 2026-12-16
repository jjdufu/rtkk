import { useEffect, useState, type ReactNode } from "react";
import type { AuthMeResponse } from "../../lib/api/auth";
import { safeGetStorageItem, safeSetStorageItem } from "../../lib/storage";
import { TopBarProvider, useTopBarSlotValue } from "../../lib/topbarContext";
import type { RouteKey } from "../../modules/registry";
import { ClusterDialogs } from "../ClusterDialogs";
import { Drawer } from "../primitives/Drawer";
import { CommandPalette } from "./CommandPalette";
import { DesktopSidebar, SidebarNav } from "./Sidebar";
import { TopBar } from "./TopBar";

const SIDEBAR_COLLAPSED_KEY = "rtkk-sidebar-collapsed";

export interface AppShellProps {
  activeRouteKey: RouteKey;
  pageTitle: string;
  showClusterSwitcher?: boolean;
  selectedClusterId: string | null;
  onSelectCluster?: (clusterId: string) => void;
  authInfo: AuthMeResponse | null;
  activeJobsCount: number;
  onNavigate: (path: string) => void;
  onClusterCreatedOrImported?: (clusterId: string) => void;
  onClusterDeleted?: (clusterId: string) => void;
  onLogout: () => void;
  children: ReactNode;
}

export function AppShell(props: AppShellProps) {
  return (
    <TopBarProvider>
      <AppShellInner {...props} />
    </TopBarProvider>
  );
}

function AppShellInner({
  activeRouteKey,
  pageTitle,
  showClusterSwitcher = false,
  selectedClusterId,
  onSelectCluster,
  authInfo,
  activeJobsCount,
  onNavigate,
  onClusterCreatedOrImported,
  onClusterDeleted,
  onLogout,
  children,
}: AppShellProps) {
  const topBarSlot = useTopBarSlotValue();
  const [mobileMenuOpen, setMobileMenuOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [mainScrolled, setMainScrolled] = useState(false);
  const [collapsed, setCollapsed] = useState<boolean>(
    () => safeGetStorageItem(SIDEBAR_COLLAPSED_KEY) === "1",
  );

  useEffect(() => {
    safeSetStorageItem(SIDEBAR_COLLAPSED_KEY, collapsed ? "1" : "0");
  }, [collapsed]);

  useEffect(() => {
    setMainScrolled(false);
  }, [activeRouteKey, pageTitle]);

  useEffect(() => {
    const onKeyDown = (evt: KeyboardEvent) => {
      if ((evt.metaKey || evt.ctrlKey) && !evt.shiftKey && !evt.altKey) {
        const key = evt.key.toLowerCase();
        if (key === "b") {
          const target = evt.target as HTMLElement | null;
          const tag = target?.tagName;
          if (tag === "INPUT" || tag === "TEXTAREA" || target?.isContentEditable) {
            return;
          }
          evt.preventDefault();
          setCollapsed((prev) => !prev);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  const handleNavigate = (path: string) => {
    setMobileMenuOpen(false);
    onNavigate(path);
  };

  return (
    <div className="flex h-screen w-full overflow-hidden rtkk-frame-surface">
      <DesktopSidebar
        activeRouteKey={activeRouteKey}
        activeClusterId={selectedClusterId}
        authInfo={authInfo}
        collapsed={collapsed}
        onToggleCollapse={() => setCollapsed((prev) => !prev)}
        onNavigate={handleNavigate}
        onLogout={onLogout}
      />

      <Drawer
        open={mobileMenuOpen}
        onOpenChange={setMobileMenuOpen}
        title="RTKK"
        side="left"
        widthClass="max-w-[240px]"
      >
        <div className="h-full">
          <SidebarNav
            activeRouteKey={activeRouteKey}
            activeClusterId={selectedClusterId}
            authInfo={authInfo}
            collapsed={false}
            showLogout
            hideBrand
            onNavigate={handleNavigate}
            onLogout={onLogout}
          />
        </div>
      </Drawer>

      <div className="flex-1 min-w-0 flex flex-col rtkk-canvas-surface rtkk-inset-sheet md:my-2 md:mr-2 md:rounded-xl overflow-hidden">
        <TopBar
          pageTitle={pageTitle}
          showClusterSwitcher={showClusterSwitcher}
          selectedClusterId={selectedClusterId}
          onSelectCluster={onSelectCluster}
          slot={topBarSlot}
          activeJobsCount={activeJobsCount}
          scrolled={mainScrolled}
          onOpenMobileMenu={() => setMobileMenuOpen(true)}
          onOpenCommandPalette={() => setPaletteOpen(true)}
          onNavigateToJobs={() => handleNavigate("/jobs")}
          onLogout={onLogout}
        />
        <main
          onScroll={(e) => {
            const next = e.currentTarget.scrollTop > 8;
            if (next !== mainScrolled) {
              setMainScrolled(next);
            }
          }}
          className="relative z-10 flex flex-col flex-1 overflow-y-auto overflow-x-hidden px-4 pb-5 pt-[54px] md:px-6 md:pb-6 md:pt-[56px] min-w-0"
        >
          {children}
        </main>
      </div>

      <CommandPalette
        open={paletteOpen}
        onOpenChange={setPaletteOpen}
        onNavigate={handleNavigate}
      />
      <ClusterDialogs
        onClusterCreatedOrImported={onClusterCreatedOrImported}
        onClusterDeleted={onClusterDeleted}
      />
    </div>
  );
}
