import { CheckCircle2, Clock, Loader2, Package, RefreshCw, Server, XCircle } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { Button, IconButton } from "../components/primitives/Button";
import { DataTable, type DataTableColumn } from "../components/primitives/DataTable";
import { PageToolbar } from "../components/primitives/PageToolbar";
import { Select, type SelectOption } from "../components/primitives/Select";
import { StateView } from "../components/primitives/StateView";
import { useToast } from "../components/primitives/Toast";
import { useActiveCluster } from "../hooks/useActiveCluster";
import { ApiClientError } from "../lib/api/client";
import { isTerminalJobStatus, type JobStatus } from "../lib/api/enums";
import { cancelJobById, fetchJobsList, type JobSummary } from "../lib/api/jobs";
import { formatDurationMs, formatTimestampMs } from "../lib/format";
import {
  classifyJobCategory,
  formatJobTitle,
  formatShortJobId,
  jobCategoryLabel,
  jobStatusBadgeClass,
  jobStatusLabel,
  type JobCategory,
} from "../lib/jobLabels";
import { buildClusterPath, buildJobPath } from "../modules/registry";

export interface JobsPageProps {
  onNavigate: (path: string) => void;
}

const CATEGORY_OPTIONS: readonly SelectOption[] = [
  { value: "__all__", label: "全部类型" },
  { value: "cluster", label: "集群编排" },
  { value: "artifacts", label: "制品镜像" },
  { value: "certs", label: "证书维护" },
];

const QUICK_STATUS_FILTERS: ReadonlyArray<{ value: string; label: string }> = [
  { value: "__all__", label: "全部" },
  { value: "running", label: "运行中" },
  { value: "failed", label: "失败" },
  { value: "succeeded", label: "成功" },
  { value: "cancelled", label: "已取消" },
];

function StatusIcon({ status }: { status: JobStatus }) {
  if (status === "succeeded") {
    return <CheckCircle2 size={12} className="shrink-0" />;
  }
  if (status === "failed") {
    return <XCircle size={12} className="shrink-0" />;
  }
  if (status === "running") {
    return <Loader2 size={12} className="shrink-0 animate-spin" />;
  }
  return <Clock size={12} className="shrink-0" />;
}

export function JobsPage({ onNavigate }: JobsPageProps) {
  const { pushToast } = useToast();
  const { clusters } = useActiveCluster();

  const [jobs, setJobs] = useState<JobSummary[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [loadingMore, setLoadingMore] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [categoryFilter, setCategoryFilter] = useState<string>("__all__");
  const [targetFilter, setTargetFilter] = useState<string>("__all__");
  const [statusFilter, setStatusFilter] = useState<string>("__all__");
  const [nowMs, setNowMs] = useState(() => Date.now());

  const clusterNameMap = useMemo(
    () => new Map(clusters.map((c) => [c.id, c.name])),
    [clusters],
  );

  const targetOptions = useMemo<SelectOption[]>(
    () => [
      { value: "__all__", label: "全部对象" },
      { value: "__global__", label: "全局制品" },
      ...clusters.map((c) => ({ value: c.id, label: c.name })),
    ],
    [clusters],
  );

  const buildQueryParams = useCallback(
    (cursor?: string) => ({
      scope: targetFilter === "__global__" ? ("global" as const) : undefined,
      cluster_id:
        targetFilter !== "__all__" && targetFilter !== "__global__" ? targetFilter : undefined,
      status: statusFilter === "__all__" ? undefined : (statusFilter as JobStatus),
      limit: 100,
      cursor,
    }),
    [targetFilter, statusFilter],
  );

  const loadJobs = useCallback(
    async (silent = false) => {
      if (!silent) {
        setLoading(true);
      }
      setError(null);
      try {
        const res = await fetchJobsList(buildQueryParams());
        setJobs(res.items);
        setNextCursor(res.next_cursor);
      } catch (err) {
        setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "任务列表读取失败");
      } finally {
        if (!silent) {
          setLoading(false);
        }
      }
    },
    [buildQueryParams],
  );

  const handleLoadMore = async () => {
    if (!nextCursor || loadingMore) {
      return;
    }
    setLoadingMore(true);
    try {
      const res = await fetchJobsList(buildQueryParams(nextCursor));
      setJobs((prev) => {
        const seen = new Set(prev.map((j) => j.id));
        const extra = res.items.filter((j) => !seen.has(j.id));
        return [...prev, ...extra];
      });
      setNextCursor(res.next_cursor);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "加载更多失败");
    } finally {
      setLoadingMore(false);
    }
  };

  useEffect(() => {
    void loadJobs();
  }, [loadJobs]);

  const visibleJobs = useMemo(() => {
    if (categoryFilter === "__all__") {
      return jobs;
    }
    return jobs.filter((j) => classifyJobCategory(j.kind) === (categoryFilter as JobCategory));
  }, [jobs, categoryFilter]);

  const hasActiveJobs = useMemo(
    () => jobs.some((j) => !isTerminalJobStatus(j.status)),
    [jobs],
  );

  useEffect(() => {
    if (!hasActiveJobs) {
      return undefined;
    }
    const tick = window.setInterval(() => setNowMs(Date.now()), 1000);
    const poll = window.setInterval(() => void loadJobs(true), 3000);
    return () => {
      window.clearInterval(tick);
      window.clearInterval(poll);
    };
  }, [hasActiveJobs, loadJobs]);

  const handleCancel = async (jobId: string) => {
    try {
      await cancelJobById(jobId);
      pushToast("info", "已发送取消信号");
      await loadJobs(true);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "取消任务失败");
    }
  };

  const columns: DataTableColumn<JobSummary>[] = [
    {
      key: "title",
      header: "任务",
      render: (row) => {
        const cat = classifyJobCategory(row.kind);
        return (
          <div className="min-w-0 py-0.5">
            <div className="flex items-center gap-2 min-w-0">
              <button
                type="button"
                onClick={() => onNavigate(buildJobPath(row.id))}
                className="text-xs font-semibold hover:underline cursor-pointer text-left truncate"
                style={{ color: "var(--text)" }}
              >
                {formatJobTitle(row.kind, row.title)}
              </button>
              <span
                className="text-[10px] px-1.5 py-0.5 rounded shrink-0"
                style={{
                  backgroundColor: "var(--muted)",
                  color: "var(--text-muted)",
                }}
              >
                {jobCategoryLabel(cat)}
              </span>
              <span
                className="text-[11px] font-mono-code tabular-nums shrink-0"
                style={{ color: "var(--text-muted)" }}
                title={row.id}
              >
                #{formatShortJobId(row.id)}
              </span>
            </div>
            {row.status === "failed" && row.error ? (
              <div
                className="text-[11px] truncate max-w-md mt-0.5"
                style={{ color: "var(--status-err-fg)" }}
                title={row.error}
              >
                {row.error}
              </div>
            ) : null}
          </div>
        );
      },
    },
    {
      key: "scope",
      header: "对象",
      widthClass: "whitespace-nowrap",
      render: (row) => {
        if (row.scope === "global" || !row.cluster_id) {
          return (
            <span
              className="inline-flex items-center gap-1.5 text-xs"
              style={{ color: "var(--text-muted)" }}
            >
              <Package size={12} className="shrink-0 opacity-75" />
              <span>全局制品</span>
            </span>
          );
        }
        const name = clusterNameMap.get(row.cluster_id);
        return (
          <button
            type="button"
            onClick={() => onNavigate(buildClusterPath(row.cluster_id!))}
            className="inline-flex items-center gap-1.5 text-xs font-medium hover:underline cursor-pointer"
            style={{ color: "var(--text)" }}
          >
            <Server size={12} className="shrink-0 opacity-75" />
            <span>{name ?? row.cluster_id.slice(0, 8)}</span>
          </button>
        );
      },
    },
    {
      key: "status",
      header: "状态",
      widthClass: "whitespace-nowrap",
      render: (row) => (
        <span className={jobStatusBadgeClass(row.status)}>
          <StatusIcon status={row.status} />
          <span>{jobStatusLabel(row.status)}</span>
        </span>
      ),
    },
    {
      key: "created",
      header: "开始时间",
      tabularNums: true,
      widthClass: "whitespace-nowrap",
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
      widthClass: "whitespace-nowrap",
      render: (row) => {
        const start = row.started_at_ms ?? row.created_at_ms;
        const dur = row.finished_at_ms
          ? Math.max(0, row.finished_at_ms - start)
          : !isTerminalJobStatus(row.status)
            ? Math.max(0, nowMs - start)
            : null;
        return (
          <span className="font-mono-code text-xs" style={{ color: "var(--text-muted)" }}>
            {formatDurationMs(dur)}
          </span>
        );
      },
    },
    {
      key: "actions",
      header: "操作",
      align: "right",
      widthClass: "whitespace-nowrap",
      render: (row) => (
        <div className="inline-flex items-center justify-end gap-1">
          <button
            type="button"
            onClick={() => onNavigate(buildJobPath(row.id))}
            className="px-2.5 h-7 rounded-md text-xs font-medium cursor-pointer transition-colors rtkk-btn-ghost"
            style={{ color: "var(--xblue)" }}
          >
            查看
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
    <div className="space-y-3 w-full min-w-0 flex-1 flex flex-col">
      <PageToolbar
        left={
          <div className="flex flex-wrap items-center gap-2">
            <div className="flex flex-wrap items-center gap-1">
              {QUICK_STATUS_FILTERS.map((opt) => (
                <button
                  key={opt.value}
                  type="button"
                  data-active={statusFilter === opt.value ? "true" : "false"}
                  onClick={() => setStatusFilter(opt.value)}
                  className="rtkk-chip h-7 px-2.5 text-xs"
                >
                  {opt.label}
                </button>
              ))}
            </div>
            <div className="w-28">
              <Select
                ariaLabel="类型筛选"
                value={categoryFilter}
                options={CATEGORY_OPTIONS}
                onChange={setCategoryFilter}
              />
            </div>
            <div className="w-40">
              <Select
                ariaLabel="对象筛选"
                value={targetFilter}
                options={targetOptions}
                onChange={setTargetFilter}
              />
            </div>
          </div>
        }
        right={
          <>
            <span
              className="text-xs font-mono-code tabular-nums mr-1"
              style={{ color: "var(--text-muted)" }}
            >
              共 {visibleJobs.length} 条
            </span>
            <IconButton
              size="sm"
              aria-label="刷新"
              title="刷新"
              onClick={() => void loadJobs()}
            >
              <RefreshCw size={13} />
            </IconButton>
          </>
        }
      />

      <StateView loading={loading} error={error} onRetry={() => void loadJobs()}>
        <DataTable
          rows={visibleJobs}
          getRowKey={(r) => r.id}
          columns={columns}
          emptyText="暂无任务记录"
        />
        {nextCursor ? (
          <div className="flex justify-center pt-1">
            <Button
              variant="secondary"
              size="sm"
              disabled={loadingMore}
              onClick={() => void handleLoadMore()}
            >
              {loadingMore ? "加载中…" : "加载更多"}
            </Button>
          </div>
        ) : null}
      </StateView>
    </div>
  );
}
