import { RefreshCw, XCircle } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { Button, IconButton } from "../components/primitives/Button";
import { DataTable, type DataTableColumn } from "../components/primitives/DataTable";
import { PageToolbar } from "../components/primitives/PageToolbar";
import { Select, type SelectOption } from "../components/primitives/Select";
import { StateView } from "../components/primitives/StateView";
import { useToast } from "../components/primitives/Toast";
import { useActiveCluster } from "../hooks/useActiveCluster";
import { ApiClientError } from "../lib/api/client";
import { isTerminalJobStatus, type JobScope, type JobStatus } from "../lib/api/enums";
import { cancelJobById, fetchJobsList, type JobSummary } from "../lib/api/jobs";
import { formatDurationMs, formatTimestampMs } from "../lib/format";
import { buildClusterPath, buildJobPath } from "../modules/registry";

export interface JobsPageProps {
  onNavigate: (path: string) => void;
}

const SCOPE_OPTIONS: readonly SelectOption[] = [
  { value: "__all__", label: "全部作用域" },
  { value: "cluster", label: "集群任务" },
  { value: "global", label: "全局制品任务" },
];

const STATUS_OPTIONS: readonly SelectOption[] = [
  { value: "__all__", label: "全部状态" },
  { value: "running", label: "运行中" },
  { value: "queued", label: "排队中" },
  { value: "succeeded", label: "成功" },
  { value: "failed", label: "失败" },
  { value: "cancelled", label: "已取消" },
];

function jobStatusLabel(status: JobStatus): string {
  switch (status) {
    case "queued":
      return "排队中";
    case "running":
      return "运行中";
    case "succeeded":
      return "成功";
    case "failed":
      return "失败";
    case "cancelled":
      return "已取消";
  }
}

export function JobsPage({ onNavigate }: JobsPageProps) {
  const { pushToast } = useToast();
  const { clusters } = useActiveCluster();

  const [jobs, setJobs] = useState<JobSummary[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [scopeFilter, setScopeFilter] = useState("__all__");
  const [statusFilter, setStatusFilter] = useState("__all__");

  const clusterNameMap = useMemo(
    () => new Map(clusters.map((c) => [c.id, c.name])),
    [clusters],
  );

  const loadJobs = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const res = await fetchJobsList({
        scope: scopeFilter === "__all__" ? undefined : (scopeFilter as JobScope),
        status: statusFilter === "__all__" ? undefined : (statusFilter as JobStatus),
        limit: 50,
      });
      setJobs(res.items);
    } catch (err) {
      setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "任务列表读取失败");
    } finally {
      setLoading(false);
    }
  }, [scopeFilter, statusFilter]);

  useEffect(() => {
    void loadJobs();
  }, [loadJobs]);

  const handleCancel = async (jobId: string) => {
    try {
      await cancelJobById(jobId);
      pushToast("info", "已发送取消信号");
      await loadJobs();
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "取消任务失败");
    }
  };

  const columns: DataTableColumn<JobSummary>[] = [
    {
      key: "id",
      header: "任务 ID",
      tabularNums: true,
      render: (row) => (
        <button
          type="button"
          onClick={() => onNavigate(buildJobPath(row.id))}
          className="font-mono-code text-xs hover:underline cursor-pointer"
          style={{ color: "var(--xblue)" }}
        >
          {row.id}
        </button>
      ),
    },
    {
      key: "scope",
      header: "所属对象",
      render: (row) => {
        if (row.scope === "global") {
          return (
            <span className="text-xs" style={{ color: "var(--text-muted)" }}>
              全局制品
            </span>
          );
        }
        const name = row.cluster_id ? clusterNameMap.get(row.cluster_id) : undefined;
        return row.cluster_id ? (
          <button
            type="button"
            onClick={() => onNavigate(buildClusterPath(row.cluster_id!))}
            className="text-xs font-medium hover:underline cursor-pointer"
            style={{ color: "var(--text)" }}
          >
            {name ?? row.cluster_id.slice(0, 8)}
          </button>
        ) : (
          <span className="text-xs" style={{ color: "var(--text-muted)" }}>
            集群
          </span>
        );
      },
    },
    {
      key: "title",
      header: "任务名称",
      render: (row) => <span className="font-medium text-xs">{row.title || row.kind}</span>,
    },
    {
      key: "status",
      header: "状态",
      render: (row) => (
        <span
          className={`park-badge ${
            row.status === "failed"
              ? "park-badge-err"
              : row.status === "succeeded"
                ? "park-badge-ok"
                : row.status === "running"
                  ? "park-badge-blue"
                  : ""
          }`}
        >
          {jobStatusLabel(row.status)}
        </span>
      ),
    },
    {
      key: "created",
      header: "创建时间",
      tabularNums: true,
      render: (row) => (
        <span className="font-mono-code text-xs" style={{ color: "var(--text-muted)" }}>
          {formatTimestampMs(row.created_at_ms)}
        </span>
      ),
    },
    {
      key: "duration",
      header: "耗时",
      align: "right",
      tabularNums: true,
      render: (row) => {
        const dur =
          row.started_at_ms && row.finished_at_ms ? row.finished_at_ms - row.started_at_ms : null;
        return <span className="font-mono-code text-xs">{formatDurationMs(dur)}</span>;
      },
    },
    {
      key: "actions",
      header: "操作",
      align: "right",
      render: (row) => (
        <div className="inline-flex items-center justify-end gap-1">
          <button
            type="button"
            onClick={() => onNavigate(buildJobPath(row.id))}
            className="px-2 h-6 rounded-md text-xs font-medium cursor-pointer transition-colors rtkk-btn-ghost"
            style={{ color: "var(--xblue)" }}
          >
            详情
          </button>
          {!isTerminalJobStatus(row.status) ? (
            <Button
              variant="danger"
              size="sm"
              icon={<XCircle size={12} />}
              onClick={() => void handleCancel(row.id)}
            >
              取消
            </Button>
          ) : null}
        </div>
      ),
    },
  ];

  return (
    <div className="space-y-4 w-full min-w-0 flex-1 flex flex-col">
      <PageToolbar
        left={
          <div className="flex flex-wrap items-center gap-2">
            <div className="w-36">
              <Select
                ariaLabel="作用域筛选"
                value={scopeFilter}
                options={SCOPE_OPTIONS}
                onChange={setScopeFilter}
              />
            </div>
            <div className="w-32">
              <Select
                ariaLabel="状态筛选"
                value={statusFilter}
                options={STATUS_OPTIONS}
                onChange={setStatusFilter}
              />
            </div>
          </div>
        }
        right={
          <IconButton size="md" aria-label="刷新" title="刷新" onClick={() => void loadJobs()}>
            <RefreshCw size={14} />
          </IconButton>
        }
      />

      <StateView loading={loading} error={error} onRetry={() => void loadJobs()}>
        <DataTable
          rows={jobs}
          getRowKey={(row) => row.id}
          columns={columns}
          emptyText="暂无任务记录"
        />
      </StateView>
    </div>
  );
}
