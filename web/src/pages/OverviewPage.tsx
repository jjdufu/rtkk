import {
  Activity,
  CheckCircle2,
  Lock,
  Plus,
  RefreshCw,
  ShieldAlert,
  Wrench,
} from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { Button } from "../components/primitives/Button";
import { DataTable, type DataTableColumn } from "../components/primitives/DataTable";
import { StateView } from "../components/primitives/StateView";
import { Switch } from "../components/primitives/Switch";
import { useToast } from "../components/primitives/Toast";
import { useActiveCluster } from "../hooks/useActiveCluster";
import { fetchSystemOverview, type SystemOverviewResponse } from "../lib/api/auth";
import { ApiClientError } from "../lib/api/client";
import {
  fetchLatestInspection,
  patchClusterMonitoring,
  runClusterInspection,
  type InspectionRecord,
  type ProbeFinding,
} from "../lib/api/clusters";
import {
  clusterStatusBorderColor,
  clusterStatusLabel,
  type ProbeSeverity,
} from "../lib/api/enums";
import type { JobSummary } from "../lib/api/jobs";
import { formatBytes, formatDurationMs, formatTimestampMs } from "../lib/format";

export interface OverviewPageProps {
  onNavigate: (path: string) => void;
  onSelectJob: (jobId: string) => void;
  onTriggerHarden: (tags: string[]) => void;
}

function jobStatusLabel(status: JobSummary["status"]): string {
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

function severityLabel(severity: ProbeSeverity): string {
  switch (severity) {
    case "pass":
      return "正常";
    case "warn":
      return "告警";
    case "fail":
      return "异常";
  }
}

function severityBorder(severity: ProbeSeverity): string {
  switch (severity) {
    case "pass":
      return "var(--success)";
    case "warn":
      return "var(--warning)";
    case "fail":
      return "var(--danger)";
  }
}

export function OverviewPage({
  onNavigate,
  onSelectJob,
  onTriggerHarden,
}: OverviewPageProps) {
  const { pushToast } = useToast();
  const {
    activeClusterId,
    activeCluster,
    setActiveClusterId,
    refreshClusters,
    setCreateModalOpen,
  } = useActiveCluster();

  const [data, setData] = useState<SystemOverviewResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [inspection, setInspection] = useState<InspectionRecord | null>(null);
  const [loadingInspection, setLoadingInspection] = useState(false);
  const [inspectBusy, setInspectBusy] = useState(false);

  const [monitorEnabled, setMonitorEnabled] = useState(false);
  const [monitorInterval, setMonitorInterval] = useState("300");
  const [savingMonitor, setSavingMonitor] = useState(false);

  const loadOverview = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const res = await fetchSystemOverview();
      setData(res);
    } catch (err) {
      setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "总览读取失败");
    } finally {
      setLoading(false);
    }
  }, []);

  const loadLatestInspection = useCallback(async (cid: string | null) => {
    if (!cid) {
      setInspection(null);
      return;
    }
    setLoadingInspection(true);
    try {
      const res = await fetchLatestInspection(cid);
      setInspection(res.inspection);
    } catch {
      setInspection(null);
    } finally {
      setLoadingInspection(false);
    }
  }, []);

  useEffect(() => {
    void loadOverview();
  }, [loadOverview]);

  useEffect(() => {
    void loadLatestInspection(activeClusterId);
  }, [activeClusterId, loadLatestInspection]);

  useEffect(() => {
    if (activeCluster) {
      setMonitorEnabled(activeCluster.monitor_enabled);
      setMonitorInterval(String(Math.max(300, activeCluster.monitor_interval_s)));
    }
  }, [activeCluster]);

  const handleRunInspection = async () => {
    if (!activeClusterId) {
      return;
    }
    setInspectBusy(true);
    try {
      const rec = await runClusterInspection(activeClusterId);
      setInspection(rec);
      await Promise.all([loadOverview(), refreshClusters(activeClusterId)]);
      pushToast("success", `巡检完成 · ${rec.score} 分`);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "巡检执行失败");
    } finally {
      setInspectBusy(false);
    }
  };

  const handleSaveMonitoring = async (nextEnabled?: boolean) => {
    if (!activeClusterId) {
      return;
    }
    const parsed = Number.parseInt(monitorInterval.trim(), 10);
    if (!Number.isFinite(parsed) || parsed < 300) {
      pushToast("error", "巡检周期不能小于 300 秒");
      return;
    }
    setSavingMonitor(true);
    try {
      const enabledVal = nextEnabled ?? monitorEnabled;
      await patchClusterMonitoring(activeClusterId, {
        monitor_enabled: enabledVal,
        monitor_interval_s: parsed,
      });
      await Promise.all([loadOverview(), refreshClusters(activeClusterId)]);
      pushToast("success", "巡检策略已更新");
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "巡检策略保存失败");
    } finally {
      setSavingMonitor(false);
    }
  };

  const recommendedTags = inspection?.summary_json?.recommended_harden_tags ?? [];
  const findings: ProbeFinding[] = Array.isArray(inspection?.findings_json)
    ? inspection.findings_json
    : [];

  const jobColumns: DataTableColumn<JobSummary>[] = [
    {
      key: "id",
      header: "任务 ID",
      tabularNums: true,
      render: (row) => (
        <button
          type="button"
          onClick={() => {
            if (row.cluster_id) {
              setActiveClusterId(row.cluster_id);
            }
            onSelectJob(row.id);
            onNavigate("/operations");
          }}
          className="font-mono-code text-xs hover:underline cursor-pointer"
          style={{ color: "var(--xblue)" }}
        >
          {row.id}
        </button>
      ),
    },
    {
      key: "scope",
      header: "作用域",
      render: (row) => (
        <span className="park-badge font-mono-code">
          {row.scope === "global" ? "全局" : row.cluster_id ? row.cluster_id.slice(0, 8) : "集群"}
        </span>
      ),
    },
    {
      key: "title",
      header: "任务名称",
      render: (row) => <span className="font-medium">{row.title || row.kind}</span>,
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
  ];

  return (
    <div className="space-y-5 w-full min-w-0">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2 text-xs tabular-nums">
          {data ? (
            <>
              <span className="park-badge">集群 {data.clusters_total}</span>
              <span className="park-badge">
                共享制品 {data.downloads.binaries_ready}/{data.downloads.binaries_total} ·{" "}
                {data.downloads.archives_ready}/{data.downloads.archives_total} · 镜像{" "}
                {data.downloads.images_ready} · {formatBytes(data.downloads.total_bytes)}
              </span>
              <span
                className="park-badge font-mono-code"
                style={{
                  borderColor: data.artifacts_lock.writing ? "var(--warning)" : "var(--border)",
                }}
              >
                <Lock size={11} />
                <span>
                  {data.artifacts_lock.writing
                    ? "制品写入中"
                    : data.artifacts_lock.active_readers > 0
                      ? `制品只读 (${data.artifacts_lock.active_readers})`
                      : "制品锁空闲"}
                </span>
              </span>
            </>
          ) : null}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button variant="secondary" size="sm" onClick={() => onNavigate("/studio")}>
            集群配置
          </Button>
          <Button variant="secondary" size="sm" onClick={() => onNavigate("/artifacts")}>
            制品与私库
          </Button>
          <Button variant="primary" size="sm" onClick={() => onNavigate("/operations")}>
            部署与运维
          </Button>
          <Button
            variant="secondary"
            size="sm"
            icon={<RefreshCw size={13} />}
            onClick={() => {
              void loadOverview();
              void refreshClusters(activeClusterId ?? undefined);
              void loadLatestInspection(activeClusterId);
            }}
          >
            刷新
          </Button>
        </div>
      </div>

      <StateView loading={loading} error={error} onRetry={() => void loadOverview()}>
        {data ? (
          <div className="space-y-6">
            <section className="space-y-2.5">
              <div className="flex items-center justify-between gap-2">
                <h2 className="text-sm font-semibold m-0">全局多集群态势</h2>
                <div className="flex flex-wrap items-center gap-1.5 text-xs tabular-nums">
                  <span className="park-badge park-badge-ok">
                    健康 {data.status_counts.healthy}
                  </span>
                  <span className="park-badge park-badge-warn">
                    降级 {data.status_counts.degraded}
                  </span>
                  <span className="park-badge park-badge-err">
                    异常 {data.status_counts.error}
                  </span>
                  <span className="park-badge">
                    就绪 {data.status_counts.configured} / 草稿 {data.status_counts.draft}
                  </span>
                </div>
              </div>

              {data.clusters.length === 0 ? (
                <div
                  className="park-card p-6 flex flex-col sm:flex-row items-center justify-between gap-4"
                  data-testid="empty-clusters-card"
                >
                  <div className="text-sm font-medium" style={{ color: "var(--text-muted)" }}>
                    暂无集群
                  </div>
                  <Button
                    variant="primary"
                    size="sm"
                    icon={<Plus size={14} />}
                    onClick={() => setCreateModalOpen(true)}
                  >
                    新建集群
                  </Button>
                </div>
              ) : (
                <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3">
                  {data.clusters.map((cluster) => {
                    const isActive = cluster.id === activeClusterId;
                    return (
                      <button
                        key={cluster.id}
                        type="button"
                        onClick={() => setActiveClusterId(cluster.id)}
                        className="park-card park-card-interactive p-4 text-left space-y-2.5 cursor-pointer"
                        style={{
                          borderColor: isActive
                            ? "color-mix(in srgb, var(--xblue) 60%, transparent)"
                            : undefined,
                          boxShadow: isActive
                            ? "0 0 0 3px color-mix(in srgb, var(--xblue) 12%, transparent)"
                            : undefined,
                        }}
                      >
                        <div className="flex items-center justify-between gap-2">
                          <span className="font-semibold text-sm truncate">{cluster.name}</span>
                          <span
                            className="park-badge text-[11px] shrink-0"
                            style={{ borderColor: clusterStatusBorderColor(cluster.status) }}
                          >
                            {clusterStatusLabel(cluster.status)}
                          </span>
                        </div>
                        <div className="flex items-center justify-between gap-2 text-xs tabular-nums">
                          <span className="font-mono-code font-semibold text-base">
                            {cluster.health_score !== null ? `${cluster.health_score} 分` : "未巡检"}
                          </span>
                          <span className="font-mono-code" style={{ color: "var(--text-muted)" }}>
                            r{cluster.current_revision} · {cluster.configured ? "已就绪" : "待配置"}
                          </span>
                        </div>
                        <div
                          className="text-[11px] font-mono-code tabular-nums truncate"
                          style={{ color: "var(--text-muted)" }}
                        >
                          {cluster.last_inspected_ms
                            ? `巡检 ${formatTimestampMs(cluster.last_inspected_ms)}`
                            : `更新 ${formatTimestampMs(cluster.updated_at_ms)}`}
                        </div>
                      </button>
                    );
                  })}
                </div>
              )}
            </section>

            {activeCluster ? (
              <section className="space-y-3" data-testid="cluster-inspection-section">
                <div className="park-card p-4 flex flex-wrap items-center justify-between gap-3">
                  <div className="flex flex-wrap items-center gap-2.5">
                    <h2 className="text-sm font-semibold m-0 inline-flex items-center gap-1.5">
                      <Activity size={15} />
                      <span>{activeCluster.name}</span>
                    </h2>
                    <span className="park-badge tabular-nums font-mono-code">
                      {inspection ? `${inspection.score} 分` : "未巡检"}
                    </span>
                    {inspection ? (
                      <span className="text-xs tabular-nums font-mono-code" style={{ color: "var(--text-muted)" }}>
                        通过 {inspection.summary_json.passed} · 告警 {inspection.summary_json.warned} · 异常{" "}
                        {inspection.summary_json.failed} · {formatDurationMs(inspection.duration_ms)}
                      </span>
                    ) : null}
                  </div>

                  <div className="flex flex-wrap items-center gap-2.5">
                    <Switch
                      checked={monitorEnabled}
                      disabled={savingMonitor}
                      label="定时巡检"
                      onChange={(next) => {
                        setMonitorEnabled(next);
                        void handleSaveMonitoring(next);
                      }}
                    />
                    <div className="flex items-center gap-1">
                      <input
                        type="number"
                        min={300}
                        step={60}
                        aria-label="巡检周期秒数"
                        value={monitorInterval}
                        onChange={(e) => setMonitorInterval(e.target.value)}
                        placeholder="300"
                        className="park-input w-20 tabular-nums font-mono-code"
                      />
                      <Button
                        variant="secondary"
                        size="sm"
                        disabled={savingMonitor}
                        onClick={() => void handleSaveMonitoring()}
                      >
                        保存
                      </Button>
                    </div>
                    <Button
                      variant="primary"
                      size="sm"
                      icon={<Activity size={13} />}
                      disabled={inspectBusy}
                      onClick={() => void handleRunInspection()}
                    >
                      {inspectBusy ? "巡检中…" : "立即巡检"}
                    </Button>
                    <Button
                      variant="secondary"
                      size="sm"
                      icon={<Wrench size={13} />}
                      disabled={recommendedTags.length === 0}
                      onClick={() => onTriggerHarden(recommendedTags)}
                    >
                      优化加固{recommendedTags.length > 0 ? ` (${recommendedTags.length})` : ""}
                    </Button>
                  </div>
                </div>

                {loadingInspection ? (
                  <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3">
                    {Array.from({ length: 6 }).map((_, idx) => (
                      <div key={idx} className="park-skeleton h-28" />
                    ))}
                  </div>
                ) : findings.length === 0 ? (
                  <div className="park-card p-6 flex flex-col sm:flex-row items-center justify-between gap-3">
                    <span className="text-xs" style={{ color: "var(--text-muted)" }}>
                      暂无基础设施探针报告
                    </span>
                    <Button
                      variant="primary"
                      size="sm"
                      disabled={inspectBusy}
                      onClick={() => void handleRunInspection()}
                    >
                      立即巡检
                    </Button>
                  </div>
                ) : (
                  <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3">
                    {findings.map((probe) => (
                      <div
                        key={probe.code}
                        className="park-panel p-3.5 space-y-2 flex flex-col justify-between"
                        style={{ borderColor: severityBorder(probe.severity) }}
                      >
                        <div className="space-y-1.5">
                          <div className="flex items-start justify-between gap-2">
                            <div className="min-w-0">
                              <div className="text-xs font-semibold truncate">{probe.title}</div>
                              <div
                                className="text-[10px] font-mono-code truncate"
                                style={{ color: "var(--text-muted)" }}
                              >
                                {probe.code}
                              </div>
                            </div>
                            <span
                              className="park-badge text-[11px] shrink-0"
                              style={{ borderColor: severityBorder(probe.severity) }}
                            >
                              {probe.severity === "pass" ? (
                                <CheckCircle2 size={11} />
                              ) : (
                                <ShieldAlert size={11} />
                              )}
                              <span>{severityLabel(probe.severity)}</span>
                            </span>
                          </div>

                          <div className="grid grid-cols-2 gap-1.5 text-[11px] font-mono-code">
                            <div className="park-card px-2 py-1 min-w-0">
                              <div style={{ color: "var(--text-muted)" }}>实测</div>
                              <div className="truncate" title={probe.actual}>
                                {probe.actual || "—"}
                              </div>
                            </div>
                            <div className="park-card px-2 py-1 min-w-0">
                              <div style={{ color: "var(--text-muted)" }}>基线</div>
                              <div className="truncate" title={probe.expected}>
                                {probe.expected || "—"}
                              </div>
                            </div>
                          </div>

                          {probe.detail ? (
                            <div
                              className="text-[11px] break-words leading-snug"
                              style={{ color: "var(--text-muted)" }}
                            >
                              {probe.detail}
                            </div>
                          ) : null}
                        </div>

                        <div className="flex flex-wrap items-center justify-between gap-1.5 pt-1 text-[11px] tabular-nums font-mono-code">
                          <div className="flex flex-wrap items-center gap-1">
                            {probe.severity !== "pass" && probe.fix_kind === "harden_tags" ? (
                              probe.fix_target.map((tag) => (
                                <span key={tag} className="park-badge text-[10px]">
                                  {tag}
                                </span>
                              ))
                            ) : probe.severity !== "pass" ? (
                              <span className="park-badge text-[10px]">{probe.fix_kind}</span>
                            ) : null}
                          </div>
                          <span style={{ color: "var(--text-muted)" }}>
                            {probe.penalty > 0 && probe.severity !== "pass" ? `-${probe.penalty} · ` : ""}
                            {formatDurationMs(probe.duration_ms)}
                          </span>
                        </div>
                      </div>
                    ))}
                  </div>
                )}
              </section>
            ) : null}

            <section className="space-y-2.5">
              <h2 className="text-sm font-semibold m-0">最近任务</h2>
              <DataTable
                rows={data.recent_jobs}
                getRowKey={(row) => row.id}
                columns={jobColumns}
                emptyText="暂无任务记录"
                emptyAction={
                  <Button variant="primary" size="sm" onClick={() => onNavigate("/studio")}>
                    集群配置
                  </Button>
                }
              />
            </section>
          </div>
        ) : null}
      </StateView>
    </div>
  );
}
