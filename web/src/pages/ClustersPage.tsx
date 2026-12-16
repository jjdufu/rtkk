import {
  Activity,
  Clock,
  Copy,
  Download,
  FileUp,
  MoreHorizontal,
  Package,
  Plus,
  RefreshCw,
  Search,
  Server,
  Trash2,
} from "lucide-react";
import { useCallback, useEffect, useState, type ReactNode } from "react";
import { Button, IconButton } from "../components/primitives/Button";
import { DataTable, type DataTableColumn } from "../components/primitives/DataTable";
import { DropdownMenu } from "../components/primitives/DropdownMenu";
import { PageToolbar } from "../components/primitives/PageToolbar";
import { StateView } from "../components/primitives/StateView";
import { useActiveCluster } from "../hooks/useActiveCluster";
import { fetchSystemOverview, type SystemOverviewResponse } from "../lib/api/auth";
import { ApiClientError } from "../lib/api/client";
import { triggerClusterConfigExport, type ClusterRecord } from "../lib/api/clusters";
import { clusterStatusLabel } from "../lib/api/enums";
import { formatBytes, formatTimestampMs } from "../lib/format";
import { buildClusterPath } from "../modules/registry";

export interface ClustersPageProps {
  onNavigate: (path: string) => void;
}

function clusterStatusBadgeClass(status: ClusterRecord["status"]): string {
  switch (status) {
    case "healthy":
      return "park-badge park-badge-ok";
    case "degraded":
      return "park-badge park-badge-warn";
    case "error":
      return "park-badge park-badge-err";
    case "configured":
      return "park-badge park-badge-blue";
    default:
      return "park-badge";
  }
}

function KpiCard({
  label,
  value,
  unit,
  hint,
  icon,
  tone = "neutral",
}: {
  label: string;
  value: string;
  unit?: string;
  hint: string;
  icon: ReactNode;
  tone?: "primary" | "success" | "warning" | "neutral";
}) {
  const toneStyle =
    tone === "primary"
      ? { backgroundColor: "var(--xblue-soft)", color: "var(--xblue)" }
      : tone === "success"
        ? { backgroundColor: "var(--status-ok-bg)", color: "var(--status-ok-fg)" }
        : tone === "warning"
          ? { backgroundColor: "var(--status-warn-bg)", color: "var(--status-warn-fg)" }
          : { backgroundColor: "var(--muted)", color: "var(--text-muted)" };

  return (
    <div className="park-card p-3.5 flex flex-col justify-between gap-1.5 min-h-[92px] min-w-0">
      <div className="flex items-center justify-between gap-2">
        <span className="text-xs truncate" style={{ color: "var(--text-muted)" }}>
          {label}
        </span>
        <span
          className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-md"
          style={toneStyle}
        >
          {icon}
        </span>
      </div>
      <div className="flex items-baseline gap-1 min-w-0">
        <span className="text-xl font-semibold font-mono-code tabular-nums tracking-tight truncate">
          {value}
        </span>
        {unit ? (
          <span className="text-[11px] shrink-0" style={{ color: "var(--text-muted)" }}>
            {unit}
          </span>
        ) : null}
      </div>
      <div
        className="text-[11px] font-mono-code tabular-nums truncate"
        style={{ color: "var(--text-muted)" }}
        title={hint}
      >
        {hint}
      </div>
    </div>
  );
}

export function ClustersPage({ onNavigate }: ClustersPageProps) {
  const {
    clusters,
    setActiveClusterId,
    refreshClusters,
    setCreateModalOpen,
    setImportModalOpen,
    setCloneTarget,
    setDeleteTarget,
  } = useActiveCluster();

  const openCluster = (clusterId: string, tab: "overview" | "nodes" | "config" | "deploy" | "certs" = "overview") => {
    setActiveClusterId(clusterId);
    onNavigate(buildClusterPath(clusterId, tab));
  };

  const [data, setData] = useState<SystemOverviewResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");

  const loadOverview = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const res = await fetchSystemOverview();
      setData(res);
    } catch (err) {
      setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "集群列表读取失败");
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadOverview();
  }, [loadOverview, clusters.length]);

  const rows = (data?.clusters ?? clusters).filter((c) => {
    const q = query.trim().toLowerCase();
    if (!q) {
      return true;
    }
    return c.name.toLowerCase().includes(q) || c.description.toLowerCase().includes(q);
  });

  const columns: DataTableColumn<ClusterRecord>[] = [
    {
      key: "name",
      header: "集群名称",
      render: (cluster) => (
        <button
          type="button"
          onClick={() => openCluster(cluster.id)}
          className="text-left cursor-pointer group"
        >
          <div className="font-semibold text-xs group-hover:underline" style={{ color: "var(--xblue)" }}>
            {cluster.name}
          </div>
          {cluster.description ? (
            <div className="text-[11px] truncate max-w-[260px]" style={{ color: "var(--text-muted)" }}>
              {cluster.description}
            </div>
          ) : null}
        </button>
      ),
    },
    {
      key: "status",
      header: "状态",
      widthClass: "whitespace-nowrap",
      render: (cluster) => (
        <span className={clusterStatusBadgeClass(cluster.status)}>
          {clusterStatusLabel(cluster.status)}
        </span>
      ),
    },
    {
      key: "score",
      header: "健康评分",
      tabularNums: true,
      widthClass: "whitespace-nowrap",
      render: (cluster) => (
        <span className="font-mono-code text-xs">
          {cluster.health_score !== null ? `${cluster.health_score} 分` : "—"}
        </span>
      ),
    },
    {
      key: "revision",
      header: "配置状态",
      tabularNums: true,
      widthClass: "whitespace-nowrap",
      render: (cluster) => (
        <span className="font-mono-code text-xs" style={{ color: "var(--text-muted)" }}>
          r{cluster.current_revision} · {cluster.configured ? "就绪" : "待配置"}
        </span>
      ),
    },
    {
      key: "updated",
      header: "最近更新",
      tabularNums: true,
      widthClass: "whitespace-nowrap",
      render: (cluster) => (
        <span className="font-mono-code text-xs" style={{ color: "var(--text-muted)" }}>
          {formatTimestampMs(cluster.last_inspected_ms ?? cluster.updated_at_ms)}
        </span>
      ),
    },
    {
      key: "actions",
      header: "操作",
      align: "right",
      widthClass: "whitespace-nowrap",
      render: (cluster) => (
        <div className="inline-flex items-center justify-end gap-1">
          <button
            type="button"
            onClick={() => openCluster(cluster.id)}
            className="px-2.5 h-7 rounded-md text-xs font-medium cursor-pointer transition-colors rtkk-btn-ghost shrink-0"
            style={{ color: "var(--xblue)" }}
          >
            管理
          </button>
          <DropdownMenu
            trigger={
              <button
                type="button"
                aria-label={`${cluster.name} 更多操作`}
                className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md rtkk-btn-ghost cursor-pointer"
              >
                <MoreHorizontal size={14} />
              </button>
            }
            items={[
              {
                key: "nodes",
                label: "节点拓扑",
                onSelect: () => openCluster(cluster.id, "nodes"),
              },
              {
                key: "config",
                label: "集群参数",
                onSelect: () => openCluster(cluster.id, "config"),
              },
              {
                key: "deploy",
                label: "部署运维",
                onSelect: () => openCluster(cluster.id, "deploy"),
              },
              {
                key: "certs",
                label: "证书与备份",
                onSelect: () => openCluster(cluster.id, "certs"),
              },
              {
                key: "export",
                label: "导出配置",
                icon: <Download size={13} />,
                dividerBefore: true,
                onSelect: () => triggerClusterConfigExport(cluster.id, "yaml"),
              },
              {
                key: "clone",
                label: "克隆集群",
                icon: <Copy size={13} />,
                onSelect: () => setCloneTarget(cluster),
              },
              {
                key: "delete",
                label: "删除集群",
                icon: <Trash2 size={13} />,
                danger: true,
                dividerBefore: true,
                onSelect: () => setDeleteTarget(cluster),
              },
            ]}
          />
        </div>
      ),
    },
  ];

  const artifactsReady = data
    ? data.downloads.binaries_ready + data.downloads.archives_ready
    : 0;
  const artifactsTotal = data
    ? data.downloads.binaries_total + data.downloads.archives_total
    : 0;
  const activeJobs = data ? data.active_cluster_jobs + data.active_global_jobs : 0;
  const configuredClustersCount = data
    ? data.clusters.filter((c) => c.configured).length
    : 0;

  return (
    <div className="space-y-4 w-full min-w-0 flex-1 flex flex-col">
      <PageToolbar
        left={
          <div className="relative w-full sm:w-64">
            <Search
              size={13}
              className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2"
              style={{ color: "var(--text-muted)" }}
            />
            <input
              id="clusters-search-input"
              name="clusters_search"
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="prod-k8s-01"
              aria-label="搜索集群"
              className="park-input w-full pl-8"
            />
          </div>
        }
        right={
          <>
            <Button
              variant="secondary"
              size="md"
              icon={<FileUp size={13} />}
              onClick={() => setImportModalOpen(true)}
            >
              导入配置
            </Button>
            <Button
              variant="primary"
              size="md"
              icon={<Plus size={14} />}
              onClick={() => setCreateModalOpen(true)}
              data-testid="overview-create-cluster-btn"
            >
              新建集群
            </Button>
            <IconButton
              size="md"
              aria-label="刷新"
              title="刷新"
              onClick={() => {
                void loadOverview();
                void refreshClusters();
              }}
            >
              <RefreshCw size={14} />
            </IconButton>
          </>
        }
      />

      <StateView loading={loading} error={error} onRetry={() => void loadOverview()}>
        {data ? (
          <div className="space-y-5">
            <div className="grid grid-cols-2 lg:grid-cols-4 gap-3">
              <KpiCard
                label="纳管集群"
                value={String(data.clusters_total)}
                unit="个"
                hint={`已就绪 ${configuredClustersCount} · 草稿 ${data.status_counts.draft}`}
                icon={<Server size={14} />}
                tone="primary"
              />
              <KpiCard
                label="健康集群"
                value={String(data.status_counts.healthy)}
                unit="个"
                hint={`降级 ${data.status_counts.degraded} · 异常 ${data.status_counts.error}`}
                icon={<Activity size={14} />}
                tone={data.status_counts.error > 0 ? "warning" : "success"}
              />
              <KpiCard
                label="共享制品缓存"
                value={`${artifactsReady} / ${artifactsTotal}`}
                unit="项"
                hint={`镜像 ${data.downloads.images_ready} · ${formatBytes(data.downloads.total_bytes)}`}
                icon={<Package size={14} />}
                tone={data.artifacts_lock.writing ? "warning" : "primary"}
              />
              <KpiCard
                label="运行中任务"
                value={String(activeJobs)}
                unit="项"
                hint={`最近任务 ${data.recent_jobs.length} 条`}
                icon={<Clock size={14} />}
                tone={activeJobs > 0 ? "warning" : "primary"}
              />
            </div>

            <DataTable
              rows={rows}
              getRowKey={(c) => c.id}
              columns={columns}
              emptyText="暂无纳管集群"
            />
          </div>
        ) : null}
      </StateView>
    </div>
  );
}
