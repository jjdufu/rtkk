import {
  ArrowLeft,
  CheckCircle2,
  Circle,
  Clock,
  Loader2,
  RefreshCw,
  Server,
  XCircle,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { JobLogViewer } from "../components/JobLogViewer";
import { Button, IconButton } from "../components/primitives/Button";
import { PageToolbar } from "../components/primitives/PageToolbar";
import { StateView } from "../components/primitives/StateView";
import { useToast } from "../components/primitives/Toast";
import { useActiveCluster } from "../hooks/useActiveCluster";
import { ApiClientError } from "../lib/api/client";
import { isTerminalJobStatus, type JobStatus, type PlaybookName } from "../lib/api/enums";
import {
  cancelJobById,
  fetchJobDetail,
  fetchJobLogs,
  type FailedTaskLogItem,
  type JobDetail,
} from "../lib/api/jobs";
import { fetchPlaybookOutline, type PlaybookOutlineResponse } from "../lib/api/operations";
import { formatBytes, formatDurationMs, formatTimestampMs } from "../lib/format";
import { useJobEventsSse } from "../lib/sse";
import { buildClusterPath } from "../modules/registry";

export interface JobDetailPageProps {
  jobId: string;
  onNavigate: (path: string) => void;
}

const KNOWN_PLAYBOOKS: ReadonlySet<string> = new Set<PlaybookName>([
  "deploy",
  "harden",
  "scale-add",
  "scale-remove",
  "renew-certs",
  "cleanup",
  "download",
]);

function extractPlaybookName(kind: string): PlaybookName | null {
  if (kind.startsWith("playbook_")) {
    const candidate = kind.slice("playbook_".length);
    if (KNOWN_PLAYBOOKS.has(candidate)) {
      return candidate as PlaybookName;
    }
  }
  if (kind === "artifacts_download") {
    return "download";
  }
  return null;
}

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

function jobStatusBadgeClass(status: JobStatus): string {
  switch (status) {
    case "succeeded":
      return "park-badge park-badge-ok";
    case "failed":
      return "park-badge park-badge-err";
    case "running":
      return "park-badge park-badge-blue";
    case "queued":
      return "park-badge park-badge-warn";
    default:
      return "park-badge";
  }
}

type StageState = "done" | "active" | "failed" | "pending";

export function JobDetailPage({ jobId, onNavigate }: JobDetailPageProps) {
  const { pushToast } = useToast();
  const { clusters } = useActiveCluster();

  const [detail, setDetail] = useState<JobDetail | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [outline, setOutline] = useState<PlaybookOutlineResponse | null>(null);
  const [failedFallback, setFailedFallback] = useState<FailedTaskLogItem[]>([]);
  const [cancelling, setCancelling] = useState(false);
  const [nowMs, setNowMs] = useState(() => Date.now());

  const stream = useJobEventsSse(jobId);

  const loadDetail = useCallback(
    async (silent = false) => {
      if (!silent) {
        setLoading(true);
      }
      setError(null);
      try {
        const res = await fetchJobDetail(jobId);
        setDetail(res);
      } catch (err) {
        setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "任务详情读取失败");
      } finally {
        if (!silent) {
          setLoading(false);
        }
      }
    },
    [jobId],
  );

  useEffect(() => {
    void loadDetail();
    fetchJobLogs(jobId, { failed_only: true, limit: 50 })
      .then((res) => setFailedFallback(res.failed_tasks))
      .catch(() => setFailedFallback([]));
  }, [jobId, loadDetail]);

  useEffect(() => {
    if (stream.jobStatus && isTerminalJobStatus(stream.jobStatus)) {
      void loadDetail(true);
      fetchJobLogs(jobId, { failed_only: true, limit: 50 })
        .then((res) => setFailedFallback(res.failed_tasks))
        .catch(() => undefined);
    }
  }, [stream.jobStatus, jobId, loadDetail]);

  useEffect(() => {
    const pbName = detail ? extractPlaybookName(detail.kind) : null;
    if (!pbName) {
      setOutline(null);
      return;
    }
    fetchPlaybookOutline(pbName)
      .then((res) => setOutline(res))
      .catch(() => setOutline(null));
  }, [detail?.kind]);

  const effectiveStatus: JobStatus = stream.jobStatus ?? detail?.status ?? "queued";
  const isActive = !isTerminalJobStatus(effectiveStatus);

  useEffect(() => {
    if (!isActive) {
      return undefined;
    }
    const timer = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [isActive]);

  const elapsedMs = useMemo(() => {
    if (!detail) {
      return null;
    }
    const start = detail.started_at_ms ?? detail.created_at_ms;
    if (detail.finished_at_ms) {
      return Math.max(0, detail.finished_at_ms - start);
    }
    if (isActive) {
      return Math.max(0, nowMs - start);
    }
    return null;
  }, [detail, isActive, nowMs]);

  const { counts, artifactProgressList, stageSteps } = useMemo(() => {
    let ok = 0;
    let changed = 0;
    let skipped = 0;
    let failed = 0;
    const startedPlays: string[] = [];
    const startedSet = new Set<string>();
    const failedPlays = new Set<string>();
    let currentPlay = "";

    const artifactMap = new Map<
      string,
      { item: string; phase: string; bytesDone: number; bytesTotal: number | null }
    >();

    for (const frame of stream.frames) {
      const ev = frame.event;
      if (ev.kind === "play_started") {
        currentPlay = ev.play_name;
        if (!startedSet.has(ev.play_name)) {
          startedSet.add(ev.play_name);
          startedPlays.push(ev.play_name);
        }
      } else if (ev.kind === "task_finished") {
        if (ev.failed) {
          failed += 1;
          if (currentPlay) {
            failedPlays.add(currentPlay);
          }
        } else if (ev.skipped) {
          skipped += 1;
        } else if (ev.changed) {
          changed += 1;
        } else {
          ok += 1;
        }
      } else if (ev.kind === "artifact_progress") {
        artifactMap.set(ev.item, {
          item: ev.item,
          phase: ev.phase,
          bytesDone: ev.bytes_done,
          bytesTotal: ev.bytes_total,
        });
      }
    }

    const planNames =
      outline && outline.plays.length > 0
        ? outline.plays.map((p) => p.name)
        : startedPlays;

    const lastStartedIdx = planNames.reduce(
      (acc, name, idx) => (startedSet.has(name) ? idx : acc),
      -1,
    );

    const steps: Array<{ name: string; state: StageState }> = planNames.map((name, idx) => {
      if (failedPlays.has(name)) {
        return { name, state: "failed" };
      }
      if (effectiveStatus === "succeeded") {
        return { name, state: startedSet.has(name) || idx <= lastStartedIdx ? "done" : "done" };
      }
      if (idx < lastStartedIdx) {
        return { name, state: "done" };
      }
      if (idx === lastStartedIdx) {
        if (effectiveStatus === "failed") {
          return { name, state: "failed" };
        }
        return { name, state: isActive ? "active" : "done" };
      }
      return { name, state: "pending" };
    });

    return {
      counts: { ok, changed, skipped, failed },
      artifactProgressList: Array.from(artifactMap.values()),
      stageSteps: steps,
    };
  }, [stream.frames, outline, effectiveStatus, isActive]);

  const completedStages = stageSteps.filter((s) => s.state === "done").length;
  const stagePct =
    stageSteps.length > 0
      ? effectiveStatus === "succeeded"
        ? 100
        : Math.round((completedStages / stageSteps.length) * 100)
      : null;

  const clusterName = detail?.cluster_id
    ? (clusters.find((c) => c.id === detail.cluster_id)?.name ?? detail.cluster_id.slice(0, 8))
    : null;

  const handleCancel = async () => {
    setCancelling(true);
    try {
      await cancelJobById(jobId);
      pushToast("info", "已发送取消信号");
      await loadDetail(true);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "取消任务失败");
    } finally {
      setCancelling(false);
    }
  };

  const effectiveError = stream.jobError ?? detail?.error ?? null;
  const isTransferOnly = artifactProgressList.length > 0 && stageSteps.length === 0;

  return (
    <div className="space-y-4 w-full min-w-0 flex-1 flex flex-col">
      <PageToolbar
        left={
          <div className="flex flex-wrap items-center gap-2.5 min-w-0">
            <Button
              variant="ghost"
              size="sm"
              icon={<ArrowLeft size={14} />}
              onClick={() => onNavigate("/jobs")}
            >
              任务记录
            </Button>
            {detail ? (
              <>
                <span className="text-sm font-semibold truncate">
                  {detail.title || detail.kind}
                </span>
                <span className={jobStatusBadgeClass(effectiveStatus)} data-testid="job-detail-status">
                  {isActive ? <Loader2 size={11} className="animate-spin" /> : null}
                  <span>{jobStatusLabel(effectiveStatus)}</span>
                </span>
                <span
                  className="text-xs font-mono-code tabular-nums inline-flex items-center gap-1"
                  style={{ color: "var(--text-muted)" }}
                >
                  <Clock size={12} />
                  <span>{formatDurationMs(elapsedMs)}</span>
                </span>
              </>
            ) : null}
          </div>
        }
        right={
          <>
            {detail?.cluster_id && clusterName ? (
              <Button
                variant="secondary"
                size="sm"
                icon={<Server size={13} />}
                onClick={() => onNavigate(buildClusterPath(detail.cluster_id!))}
              >
                {clusterName}
              </Button>
            ) : null}
            {isActive ? (
              <Button
                variant="danger"
                size="sm"
                icon={<XCircle size={13} />}
                disabled={cancelling}
                onClick={() => void handleCancel()}
              >
                {cancelling ? "取消中…" : "取消任务"}
              </Button>
            ) : null}
            <IconButton
              size="sm"
              aria-label="刷新"
              title="刷新"
              onClick={() => void loadDetail(true)}
            >
              <RefreshCw size={13} />
            </IconButton>
          </>
        }
      />

      <StateView loading={loading && !detail} error={error} onRetry={() => void loadDetail()}>
        {detail ? (
          <div className="space-y-4 flex-1 flex flex-col min-h-0">
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs font-mono-code tabular-nums">
              <div className="flex flex-wrap items-center gap-3" style={{ color: "var(--text-muted)" }}>
                <span>ID {detail.id}</span>
                <span>创建 {formatTimestampMs(detail.created_at_ms)}</span>
                {detail.finished_at_ms ? (
                  <span>结束 {formatTimestampMs(detail.finished_at_ms)}</span>
                ) : null}
              </div>
              {!isTransferOnly ? (
                <div className="flex flex-wrap items-center gap-3" style={{ color: "var(--text-muted)" }}>
                  <span>成功 {counts.ok}</span>
                  <span>变更 {counts.changed}</span>
                  <span>跳过 {counts.skipped}</span>
                  <span style={{ color: counts.failed > 0 ? "var(--status-err-fg)" : undefined }}>
                    失败 {counts.failed}
                  </span>
                </div>
              ) : null}
            </div>

            {effectiveError ? (
              <div
                className="park-card px-3.5 py-2.5 text-xs font-mono-code break-words"
                style={{
                  borderColor: "var(--status-err-border)",
                  backgroundColor: "var(--status-err-bg)",
                  color: "var(--status-err-fg)",
                }}
              >
                {effectiveError}
              </div>
            ) : null}

            {stageSteps.length > 0 ? (
              <section className="park-card p-3.5 space-y-3" data-testid="job-stage-stepper">
                <div className="flex items-center justify-between gap-2 text-xs">
                  <span className="font-semibold">执行流程</span>
                  <span className="font-mono-code tabular-nums" style={{ color: "var(--text-muted)" }}>
                    {completedStages} / {stageSteps.length} 阶段
                    {stagePct !== null ? ` · ${stagePct}%` : ""}
                  </span>
                </div>
                <div
                  className="w-full h-1.5 rounded-full overflow-hidden"
                  style={{ backgroundColor: "var(--surface-2)" }}
                >
                  <div
                    className="h-full transition-[width] duration-300"
                    style={{
                      width: `${stagePct ?? 0}%`,
                      backgroundColor:
                        effectiveStatus === "failed" ? "var(--danger)" : "var(--accent)",
                    }}
                  />
                </div>
                <div className="flex flex-wrap gap-2">
                  {stageSteps.map((step, idx) => {
                    const isDone = step.state === "done";
                    const isRunning = step.state === "active";
                    const isFailed = step.state === "failed";
                    return (
                      <div
                        key={`${idx}-${step.name}`}
                        className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md border text-xs"
                        style={{
                          borderColor: isFailed
                            ? "var(--status-err-border)"
                            : isRunning
                              ? "color-mix(in srgb, var(--xblue) 50%, transparent)"
                              : isDone
                                ? "var(--status-ok-border)"
                                : "var(--border-subtle)",
                          backgroundColor: isFailed
                            ? "var(--status-err-bg)"
                            : isRunning
                              ? "var(--xblue-soft)"
                              : isDone
                                ? "var(--status-ok-bg)"
                                : "transparent",
                          color: isFailed
                            ? "var(--status-err-fg)"
                            : isRunning
                              ? "var(--xblue)"
                              : isDone
                                ? "var(--status-ok-fg)"
                                : "var(--text-muted)",
                        }}
                      >
                        {isDone ? (
                          <CheckCircle2 size={12} className="shrink-0" />
                        ) : isRunning ? (
                          <Loader2 size={12} className="shrink-0 animate-spin" />
                        ) : isFailed ? (
                          <XCircle size={12} className="shrink-0" />
                        ) : (
                          <Circle size={11} className="shrink-0 opacity-50" />
                        )}
                        <span className="font-mono-code tabular-nums text-[11px] opacity-75">
                          {idx + 1}.
                        </span>
                        <span className="font-medium">{step.name}</span>
                      </div>
                    );
                  })}
                </div>
              </section>
            ) : null}

            {artifactProgressList.length > 0 ? (
              <section className="space-y-2" data-testid="job-transfer-progress">
                <div className="text-xs font-semibold">传输进度 ({artifactProgressList.length})</div>
                <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-2.5">
                  {artifactProgressList.map((prog) => {
                    const pct =
                      prog.bytesTotal && prog.bytesTotal > 0
                        ? Math.min(100, Math.round((prog.bytesDone / prog.bytesTotal) * 100))
                        : null;
                    return (
                      <div key={prog.item} className="park-card p-3 space-y-2 text-xs">
                        <div className="flex items-center justify-between gap-2 font-mono-code">
                          <span className="font-medium truncate" title={prog.item}>
                            {prog.item}
                          </span>
                          <span
                            className="text-[11px] shrink-0"
                            style={{ color: "var(--text-muted)" }}
                          >
                            {prog.phase}
                          </span>
                        </div>
                        <div
                          className="flex items-center justify-between gap-2 text-[11px] font-mono-code tabular-nums"
                          style={{ color: "var(--text-muted)" }}
                        >
                          <span>
                            {formatBytes(prog.bytesDone)}
                            {prog.bytesTotal ? ` / ${formatBytes(prog.bytesTotal)}` : ""}
                          </span>
                          {pct !== null ? <span>{pct}%</span> : null}
                        </div>
                        {pct !== null ? (
                          <div
                            className="w-full h-1.5 rounded-full overflow-hidden"
                            style={{ backgroundColor: "var(--surface-2)" }}
                          >
                            <div
                              className="h-full transition-[width] duration-200"
                              style={{ width: `${pct}%`, backgroundColor: "var(--accent)" }}
                            />
                          </div>
                        ) : null}
                      </div>
                    );
                  })}
                </div>
              </section>
            ) : null}

            <JobLogViewer
              frames={stream.frames}
              failedTasksFallback={failedFallback}
              showMatrix={!isTransferOnly}
            />
          </div>
        ) : null}
      </StateView>
    </div>
  );
}
