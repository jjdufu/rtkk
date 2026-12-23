import {
  Copy,
  Download,
  FileUp,
  MoreHorizontal,
  Plus,
  Trash2,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { Button } from "../components/primitives/Button";
import { ConfirmModal } from "../components/primitives/ConfirmModal";
import { DataTable, type DataTableColumn } from "../components/primitives/DataTable";
import { DropdownMenu } from "../components/primitives/DropdownMenu";
import { StateView } from "../components/primitives/StateView";
import { useToast } from "../components/primitives/Toast";
import { useActiveCluster } from "../hooks/useActiveCluster";
import { fetchSystemOverview, type SystemOverviewResponse } from "../lib/api/auth";
import { ApiClientError } from "../lib/api/client";
import {
  deleteCluster,
  triggerClusterConfigExport,
  type ClusterRecord,
} from "../lib/api/clusters";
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

export function ClustersPage({ onNavigate }: ClustersPageProps) {
  const { pushToast } = useToast();
  const {
    clusters,
    setActiveClusterId,
    refreshClusters,
    setCreateModalOpen,
    setImportModalOpen,
    setCloneTarget,
    setDeleteTarget,
  } = useActiveCluster();

  const openCluster = (clusterId: string) => {
    setActiveClusterId(clusterId);
    onNavigate(buildClusterPath(clusterId));
  };

  const [data, setData] = useState<SystemOverviewResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [batchDeleteOpen, setBatchDeleteOpen] = useState(false);
  const [batchDeleting, setBatchDeleting] = useState(false);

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

  const allClusters = useMemo(() => data?.clusters ?? clusters, [data, clusters]);

  useEffect(() => {
    const validIds = new Set(allClusters.map((c) => c.id));
    setSelectedIds((prev) => {
      if (prev.size === 0) {
        return prev;
      }
      let changed = false;
      const next = new Set<string>();
      for (const id of prev) {
        if (validIds.has(id)) {
          next.add(id);
        } else {
          changed = true;
        }
      }
      return changed ? next : prev;
    });
  }, [allClusters]);

  const rows = allClusters;

  const selectedClusters = useMemo(
    () => allClusters.filter((c) => selectedIds.has(c.id)),
    [allClusters, selectedIds],
  );

  const handleBatchExport = () => {
    if (selectedClusters.length === 0) {
      return;
    }
    selectedClusters.forEach((cluster, idx) => {
      if (idx === 0) {
        triggerClusterConfigExport(cluster.id, "yaml");
      } else {
        window.setTimeout(() => triggerClusterConfigExport(cluster.id, "yaml"), idx * 180);
      }
    });
    if (selectedClusters.length > 1) {
      pushToast("info", `已触发导出 ${selectedClusters.length} 份集群配置`);
    }
  };

  const handleBatchClone = () => {
    const target = selectedClusters[0];
    if (selectedClusters.length !== 1 || !target) {
      return;
    }
    setCloneTarget(target);
  };

  const handleHeaderDelete = () => {
    if (selectedClusters.length === 0) {
      return;
    }
    if (selectedClusters.length === 1 && selectedClusters[0]) {
      setDeleteTarget(selectedClusters[0]);
      return;
    }
    setBatchDeleteOpen(true);
  };

  const handleConfirmBatchDelete = async () => {
    if (selectedClusters.length === 0) {
      return;
    }
    setBatchDeleting(true);
    let deletedCount = 0;
    const failedNames: string[] = [];
    try {
      for (const cluster of selectedClusters) {
        try {
          await deleteCluster(cluster.id);
          deletedCount += 1;
        } catch {
          failedNames.push(cluster.name);
        }
      }
      setBatchDeleteOpen(false);
      setSelectedIds(new Set());
      await Promise.all([refreshClusters(), loadOverview()]);
      if (failedNames.length > 0) {
        pushToast(
          "error",
          `已删除 ${deletedCount} 个，失败 ${failedNames.length} 个（${failedNames.join(", ")}）`,
        );
      } else {
        pushToast("success", `已删除 ${deletedCount} 个集群`);
      }
    } finally {
      setBatchDeleting(false);
    }
  };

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
                key: "export",
                label: "导出配置",
                icon: <Download size={13} />,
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
      <StateView loading={loading} error={error} onRetry={() => void loadOverview()}>
        {data ? (
          <div className="space-y-4">
            <section
              aria-label="平台概览指标"
              className="park-card grid grid-cols-2 lg:grid-cols-4 overflow-hidden"
            >
              <div
                className="px-4 py-3.5 flex flex-col justify-between gap-1.5 min-w-0 border-b border-r lg:border-b-0"
                style={{ borderColor: "var(--border-subtle)" }}
              >
                <div className="text-[11px] font-medium" style={{ color: "var(--text-muted)" }}>
                  纳管集群
                </div>
                <div className="min-h-[26px] flex items-baseline gap-1 font-mono-code tabular-nums">
                  <span className="text-[20px] leading-none font-semibold tracking-tight">
                    {data.clusters_total}
                  </span>
                  <span className="text-xs" style={{ color: "var(--text-muted)" }}>
                    个
                  </span>
                </div>
                <div
                  className="text-[11px] font-mono-code tabular-nums truncate"
                  style={{ color: "var(--text-muted)" }}
                >
                  已就绪 {configuredClustersCount} · 草稿 {data.status_counts.draft}
                </div>
              </div>

              <div
                className="px-4 py-3.5 flex flex-col justify-between gap-1.5 min-w-0 border-b lg:border-b-0 lg:border-r"
                style={{ borderColor: "var(--border-subtle)" }}
              >
                <div className="text-[11px] font-medium" style={{ color: "var(--text-muted)" }}>
                  健康集群
                </div>
                <div className="min-h-[26px] flex items-baseline gap-1 font-mono-code tabular-nums">
                  <span
                    className="text-[20px] leading-none font-semibold tracking-tight"
                    style={{
                      color:
                        data.status_counts.error > 0
                          ? "var(--status-err-fg)"
                          : data.status_counts.healthy > 0
                            ? "var(--status-ok-fg)"
                            : "var(--text)",
                    }}
                  >
                    {data.status_counts.healthy}
                  </span>
                  <span className="text-xs" style={{ color: "var(--text-muted)" }}>
                    个
                  </span>
                </div>
                <div
                  className="text-[11px] font-mono-code tabular-nums truncate"
                  style={{ color: "var(--text-muted)" }}
                >
                  降级 {data.status_counts.degraded} · 异常 {data.status_counts.error}
                </div>
              </div>

              <div
                className="px-4 py-3.5 flex flex-col justify-between gap-1.5 min-w-0 border-r"
                style={{ borderColor: "var(--border-subtle)" }}
              >
                <div className="text-[11px] font-medium" style={{ color: "var(--text-muted)" }}>
                  共享制品缓存
                </div>
                <div className="min-h-[26px] flex items-baseline gap-1 font-mono-code tabular-nums">
                  <span className="text-[20px] leading-none font-semibold tracking-tight">
                    {artifactsReady} / {artifactsTotal}
                  </span>
                  <span className="text-xs" style={{ color: "var(--text-muted)" }}>
                    项
                  </span>
                </div>
                <div
                  className="text-[11px] font-mono-code tabular-nums truncate"
                  style={{ color: "var(--text-muted)" }}
                >
                  镜像 {data.downloads.images_ready} · {formatBytes(data.downloads.total_bytes)}
                </div>
              </div>

              <div className="px-4 py-3.5 flex flex-col justify-between gap-1.5 min-w-0">
                <div className="text-[11px] font-medium" style={{ color: "var(--text-muted)" }}>
                  运行中任务
                </div>
                <div className="min-h-[26px] flex items-baseline gap-1 font-mono-code tabular-nums">
                  <span
                    className="text-[20px] leading-none font-semibold tracking-tight"
                    style={{ color: activeJobs > 0 ? "var(--status-warn-fg)" : "var(--text)" }}
                  >
                    {activeJobs}
                  </span>
                  <span className="text-xs" style={{ color: "var(--text-muted)" }}>
                    项
                  </span>
                </div>
                <div
                  className="text-[11px] font-mono-code tabular-nums truncate"
                  style={{ color: "var(--text-muted)" }}
                >
                  最近任务 {data.recent_jobs.length} 条
                </div>
              </div>
            </section>

            <section aria-label="集群列表" className="space-y-2.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span
                  className="text-xs font-mono-code tabular-nums shrink-0"
                  style={{ color: "var(--text-muted)" }}
                >
                  共 {rows.length} 个集群
                  {selectedClusters.length > 0 ? (
                    <span style={{ color: "var(--xblue)" }}>
                      {" "}
                      · 已选 {selectedClusters.length}
                    </span>
                  ) : null}
                </span>
                <div className="flex flex-wrap items-center gap-1.5 shrink-0">
                  <Button
                    variant="secondary"
                    size="sm"
                    icon={<Download size={13} />}
                    disabled={selectedClusters.length === 0}
                    onClick={handleBatchExport}
                    data-testid="clusters-batch-export-btn"
                  >
                    {selectedClusters.length > 1
                      ? `导出配置 (${selectedClusters.length})`
                      : "导出配置"}
                  </Button>
                  <Button
                    variant="secondary"
                    size="sm"
                    icon={<Copy size={13} />}
                    disabled={selectedClusters.length !== 1}
                    onClick={handleBatchClone}
                    data-testid="clusters-batch-clone-btn"
                  >
                    克隆集群
                  </Button>
                  <Button
                    variant="danger"
                    size="sm"
                    icon={<Trash2 size={13} />}
                    disabled={selectedClusters.length === 0}
                    onClick={handleHeaderDelete}
                    data-testid="clusters-batch-delete-btn"
                  >
                    {selectedClusters.length > 1
                      ? `删除集群 (${selectedClusters.length})`
                      : "删除集群"}
                  </Button>
                  <span
                    aria-hidden="true"
                    className="hidden sm:block h-4 w-px mx-0.5 shrink-0"
                    style={{ backgroundColor: "var(--border)" }}
                  />
                  <Button
                    variant="secondary"
                    size="sm"
                    icon={<FileUp size={13} />}
                    onClick={() => setImportModalOpen(true)}
                  >
                    导入配置
                  </Button>
                  <Button
                    variant="primary"
                    size="sm"
                    icon={<Plus size={13} />}
                    onClick={() => setCreateModalOpen(true)}
                    data-testid="overview-create-cluster-btn"
                  >
                    新建集群
                  </Button>
                </div>
              </div>

              <DataTable
                rows={rows}
                getRowKey={(c) => c.id}
                columns={columns}
                selection={{
                  selectedKeys: selectedIds,
                  onChangeSelectedKeys: setSelectedIds,
                }}
                emptyText="暂无纳管集群"
              />
            </section>
          </div>
        ) : null}
      </StateView>

      <ConfirmModal
        open={batchDeleteOpen}
        onOpenChange={setBatchDeleteOpen}
        title={`批量删除集群 (${selectedClusters.length})`}
        consequence={
          <div className="space-y-2">
            <div>将从数据库永久移除以下集群的配置修订、加密凭据、证书与备份记录，操作不可恢复：</div>
            <div className="flex flex-wrap gap-1.5">
              {selectedClusters.map((c) => (
                <span key={c.id} className="park-badge font-mono-code">
                  {c.name}
                </span>
              ))}
            </div>
          </div>
        }
        confirmLabel="删除"
        cancelLabel="取消"
        danger
        busy={batchDeleting}
        onConfirm={() => void handleConfirmBatchDelete()}
      />
    </div>
  );
}
