import { Dialog as ArkDialog, Portal } from "@ark-ui/react";
import {
  Activity,
  ArrowRight,
  Download,
  FileCode2,
  FileUp,
  History,
  Layers,
  Network,
  Package,
  Play,
  Plus,
  Search,
  Server,
  ShieldCheck,
  SlidersHorizontal,
  SunMoon,
  X,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { useActiveCluster } from "../../hooks/useActiveCluster";
import { clusterStatusLabel, type ClusterStatus } from "../../lib/api/enums";
import { formatThemeLabel, useTheme } from "../../lib/theme";
import {
  buildClusterPath,
  resolveSidebarTargetPath,
  SIDEBAR_ROUTES,
} from "../../modules/registry";

export interface CommandPaletteProps {
  open: boolean;
  onOpenChange: (nextOpen: boolean) => void;
  onNavigate: (path: string) => void;
}

interface PaletteAction {
  readonly id: string;
  readonly group: "cluster" | "nav" | "action";
  readonly label: string;
  readonly hint: string;
  readonly clusterStatus?: ClusterStatus;
  readonly run: () => void;
}

function statusHintColor(status?: ClusterStatus): string {
  switch (status) {
    case "healthy":
      return "var(--status-ok-fg)";
    case "degraded":
    case "running":
      return "var(--status-warn-fg)";
    case "error":
      return "var(--status-err-fg)";
    default:
      return "var(--text-muted)";
  }
}

export function CommandPalette({ open, onOpenChange, onNavigate }: CommandPaletteProps) {
  const { mode, toggleTheme } = useTheme();
  const {
    clusters,
    activeClusterId,
    setActiveClusterId,
    setCreateModalOpen,
    setImportModalOpen,
  } = useActiveCluster();
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    const onKeyDown = (evt: KeyboardEvent) => {
      if ((evt.metaKey || evt.ctrlKey) && evt.key.toLowerCase() === "k") {
        evt.preventDefault();
        onOpenChange(!open);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [open, onOpenChange]);

  useEffect(() => {
    if (!open) {
      setQuery("");
      setActiveIndex(0);
      return;
    }
    const raf = window.requestAnimationFrame(() => {
      inputRef.current?.focus();
    });
    return () => window.cancelAnimationFrame(raf);
  }, [open]);

  const actions = useMemo<PaletteAction[]>(() => {
    const list: PaletteAction[] = [];

    for (const c of clusters) {
      list.push({
        id: `cluster:${c.id}`,
        group: "cluster",
        label: c.name,
        hint: `${clusterStatusLabel(c.status)} · r${c.current_revision}`,
        clusterStatus: c.status,
        run: () => {
          onOpenChange(false);
          setActiveClusterId(c.id);
          onNavigate(buildClusterPath(c.id));
        },
      });
    }

    for (const route of SIDEBAR_ROUTES) {
      const targetPath = resolveSidebarTargetPath(route, activeClusterId);
      list.push({
        id: `nav:${route.key}`,
        group: "nav",
        label: route.label,
        hint: targetPath,
        run: () => {
          onOpenChange(false);
          onNavigate(targetPath);
        },
      });
    }

    list.push(
      {
        id: "action:create",
        group: "action",
        label: "新建集群",
        hint: "集群",
        run: () => {
          onOpenChange(false);
          setCreateModalOpen(true);
        },
      },
      {
        id: "action:import",
        group: "action",
        label: "导入配置",
        hint: "YAML",
        run: () => {
          onOpenChange(false);
          setImportModalOpen(true);
        },
      },
      {
        id: "action:theme",
        group: "action",
        label: `切换主题（当前：${formatThemeLabel(mode)}）`,
        hint: "外观",
        run: () => {
          toggleTheme();
          onOpenChange(false);
        },
      },
    );

    const q = query.trim().toLowerCase();
    if (!q) {
      return list;
    }
    return list.filter(
      (item) => item.label.toLowerCase().includes(q) || item.hint.toLowerCase().includes(q),
    );
  }, [
    clusters,
    activeClusterId,
    setActiveClusterId,
    query,
    mode,
    toggleTheme,
    onNavigate,
    onOpenChange,
    setCreateModalOpen,
    setImportModalOpen,
  ]);

  useEffect(() => {
    setActiveIndex(0);
  }, [query]);

  const clusterGroup = actions.filter((a) => a.group === "cluster");
  const navGroup = actions.filter((a) => a.group === "nav");
  const actGroup = actions.filter((a) => a.group === "action");

  let cursor = -1;
  const renderSection = (heading: string, items: readonly PaletteAction[]) => {
    if (items.length === 0) {
      return null;
    }
    return (
      <div className="space-y-0.5">
        <div
          className="px-2.5 pt-2 pb-1 text-[11px] font-semibold select-none"
          style={{ color: "var(--text-muted)" }}
        >
          {heading}
        </div>
        {items.map((action) => {
          cursor += 1;
          const idx = cursor;
          const selected = idx === activeIndex;
          return (
            <button
              key={action.id}
              type="button"
              onMouseEnter={() => setActiveIndex(idx)}
              onClick={action.run}
              className="flex w-full items-center justify-between gap-2 rounded-md px-2.5 py-2 text-[13px] transition-colors cursor-pointer select-none text-left"
              style={
                selected
                  ? {
                      backgroundColor: "var(--xblue-soft)",
                      color: "var(--xblue)",
                      fontWeight: 500,
                    }
                  : {
                      backgroundColor: "transparent",
                      color: "var(--text)",
                    }
              }
            >
              <span className="inline-flex items-center gap-2 min-w-0 truncate">
                {action.group === "cluster" || action.id === "nav:clusters" ? (
                  <Server size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
                ) : action.id === "nav:cluster_overview" ? (
                  <Activity size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
                ) : action.id === "nav:cluster_nodes" ? (
                  <Network size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
                ) : action.id === "nav:cluster_config" ? (
                  <SlidersHorizontal size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
                ) : action.id === "nav:cluster_deploy" ? (
                  <Play size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
                ) : action.id === "nav:cluster_certs" ? (
                  <ShieldCheck size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
                ) : action.id === "nav:packages" ? (
                  <Package size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
                ) : action.id === "nav:images" ? (
                  <Layers size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
                ) : action.id === "nav:jobs" ? (
                  <History size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
                ) : action.id === "nav:sources" ? (
                  <Download size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
                ) : action.id === "nav:assets" ? (
                  <FileCode2 size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
                ) : action.id === "action:create" ? (
                  <Plus size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
                ) : action.id === "action:import" ? (
                  <FileUp size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
                ) : (
                  <SunMoon size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
                )}
                <span className="truncate">{action.label}</span>
                <span
                  className="font-mono-code text-[11px] truncate"
                  style={{ color: statusHintColor(action.clusterStatus) }}
                >
                  {action.hint}
                </span>
              </span>
              <ArrowRight size={13} className="opacity-60 shrink-0" />
            </button>
          );
        })}
      </div>
    );
  };

  return (
    <ArkDialog.Root
      open={open}
      onOpenChange={(details) => onOpenChange(details.open)}
      lazyMount
      unmountOnExit
    >
      <Portal>
        <ArkDialog.Backdrop
          className="fixed inset-0 rtkk-glass-backdrop rtkk-backdrop-enter"
          style={{ zIndex: 85 }}
        />
        <ArkDialog.Positioner
          className="fixed inset-0 flex items-start justify-center pt-[13vh] px-4"
          style={{ zIndex: 86 }}
        >
          <ArkDialog.Content
            onKeyDown={(e) => {
              if (actions.length === 0) {
                return;
              }
              if (e.key === "ArrowDown") {
                e.preventDefault();
                setActiveIndex((prev) => (prev + 1) % actions.length);
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                setActiveIndex((prev) => (prev - 1 + actions.length) % actions.length);
              } else if (e.key === "Enter") {
                e.preventDefault();
                const picked = actions[activeIndex] ?? actions[0];
                if (picked) {
                  picked.run();
                }
              }
            }}
            className="w-full max-w-[560px] overflow-hidden rounded-xl border rtkk-glass-popover rtkk-modal-enter"
            style={{ color: "var(--text)" }}
          >
            <ArkDialog.Title className="sr-only">快捷导航</ArkDialog.Title>
            <div
              className="flex items-center gap-2.5 border-b px-3.5 py-2.5"
              style={{ borderColor: "var(--border-subtle)" }}
            >
              <Search size={15} style={{ color: "var(--xblue)" }} className="shrink-0" />
              <input
                ref={inputRef}
                id="rtkk-cmdk-input"
                type="text"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                aria-label="快捷导航搜索"
                placeholder="搜索集群、页面或操作…"
                className="flex-1 bg-transparent text-[13px] focus:outline-none focus-visible:outline-none"
                style={{ color: "var(--text)" }}
              />
              <ArkDialog.CloseTrigger
                aria-label="关闭"
                className="inline-flex h-6 w-6 items-center justify-center rounded-md rtkk-btn-ghost cursor-pointer"
              >
                <X size={14} />
              </ArkDialog.CloseTrigger>
            </div>

            <div className="max-h-80 overflow-y-auto p-1.5 pb-2.5 space-y-1">
              {actions.length === 0 ? (
                <div className="py-8 text-center text-xs" style={{ color: "var(--text-muted)" }}>
                  无匹配项
                </div>
              ) : (
                <>
                  {renderSection("纳管集群", clusterGroup)}
                  {renderSection("主导航", navGroup)}
                  {renderSection("快捷动作", actGroup)}
                </>
              )}
            </div>

            <div
              className="flex items-center justify-between border-t px-3 py-1.5 text-[11px] select-none"
              style={{
                borderColor: "var(--border-subtle)",
                backgroundColor: "color-mix(in srgb, var(--muted) 35%, transparent)",
                color: "var(--text-muted)",
              }}
            >
              <div className="flex items-center gap-3">
                <span>
                  <kbd
                    className="rounded border px-1 py-0.5 font-mono-code text-[10px]"
                    style={{ backgroundColor: "var(--card)", borderColor: "var(--border)" }}
                  >
                    ↑↓
                  </kbd>{" "}
                  切换
                </span>
                <span>
                  <kbd
                    className="rounded border px-1 py-0.5 font-mono-code text-[10px]"
                    style={{ backgroundColor: "var(--card)", borderColor: "var(--border)" }}
                  >
                    ↵
                  </kbd>{" "}
                  打开
                </span>
              </div>
              <span>
                <kbd
                  className="rounded border px-1 py-0.5 font-mono-code text-[10px]"
                  style={{ backgroundColor: "var(--card)", borderColor: "var(--border)" }}
                >
                  Esc
                </kbd>{" "}
                关闭
              </span>
            </div>
          </ArkDialog.Content>
        </ArkDialog.Positioner>
      </Portal>
    </ArkDialog.Root>
  );
}
