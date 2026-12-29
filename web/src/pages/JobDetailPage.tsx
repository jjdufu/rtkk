import {
  AlertTriangle,
  ArrowLeft,
  ChevronDown,
  ChevronUp,
  Clock,
  Copy,
  Loader2,
  Server,
  XCircle,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  JobLogViewer,
  type JobTransferData,
  type PipelineStagePlan,
  type TransferItemLog,
  type TransferItemView,
} from "../components/JobLogViewer";
import { Button } from "../components/primitives/Button";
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
import { copyTextToClipboard } from "../lib/clipboard";
import { formatBytes, formatDurationMs, formatTimestampMs } from "../lib/format";
import {
  extractErrorHeadline,
  formatJobTitle,
  formatPlayName,
  formatShortJobId,
  jobStatusBadgeClass,
  jobStatusLabel,
} from "../lib/jobLabels";
import { useJobEventsSse } from "../lib/sse";
import { useTopBarSlot } from "../lib/topbarContext";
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

function isLayerTransferItem(item: string, phase: string): boolean {
  if (phase === "pull_image" || phase === "push_image") {
    return false;
  }
  return (
    item.startsWith("Pull layer-") ||
    item.startsWith("Pull config ") ||
    item.startsWith("Push Blob ") ||
    item.startsWith("Push Manifest ")
  );
}

function transferPhaseLabel(item: string, phase: string): string {
  if (phase === "pull_image" || phase === "push_image") {
    return phase === "push_image" ? "推送镜像" : "拉取镜像";
  }
  if (phase === "pull_blob") {
    return isLayerTransferItem(item, phase) ? "拉取层" : "拉取镜像";
  }
  if (phase === "push_blob") {
    return isLayerTransferItem(item, phase) ? "推送层" : "推送镜像";
  }
  if (phase === "download_file" || phase === "task_download") {
    return "下载文件";
  }
  return phase;
}

export function JobDetailPage({ jobId, onNavigate }: JobDetailPageProps) {
  const { pushToast } = useToast();
  const { clusters } = useActiveCluster();

  const [detail, setDetail] = useState<JobDetail | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [outline, setOutline] = useState<PlaybookOutlineResponse | null>(null);
  const [failedFallback, setFailedFallback] = useState<FailedTaskLogItem[]>([]);
  const [cancelling, setCancelling] = useState(false);
  const [showFullError, setShowFullError] = useState(false);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const detailStatusRef = useRef<JobStatus | null>(null);
  detailStatusRef.current = detail?.status ?? null;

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
    setShowFullError(false);
    void loadDetail();
    fetchJobLogs(jobId, { failed_only: true, limit: 20 })
      .then((res) => setFailedFallback(res.failed_tasks))
      .catch(() => setFailedFallback([]));
  }, [jobId, loadDetail]);

  useEffect(() => {
    if (stream.jobStatus && isTerminalJobStatus(stream.jobStatus)) {
      window.dispatchEvent(new Event("rtkk:refresh-overview"));
      if (detailStatusRef.current !== stream.jobStatus) {
        void loadDetail(true);
        fetchJobLogs(jobId, { failed_only: true, limit: 20 })
          .then((res) => setFailedFallback(res.failed_tasks))
          .catch(() => undefined);
      }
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

  const {
    stagePlans,
    completedTaskCount,
    observedTaskCount,
    observedHostCount,
    streamFailedTasks,
    activeTaskName,
  } = useMemo(() => {
    const startedPlays: string[] = [];
    const startedSet = new Set<string>();
    const failedPlays = new Set<string>();
    const startedTaskNames = new Set<string>();
    const finishedTaskNames = new Set<string>();
    const hostsSet = new Set<string>();
    const liveFailed: Array<FailedTaskLogItem & { playName: string }> = [];
    let currentPlay = "";
    let latestTask = "";

    for (const frame of stream.frames) {
      const ev = frame.event;
      if (ev.kind === "play_started") {
        currentPlay = ev.play_name;
        if (!startedSet.has(ev.play_name)) {
          startedSet.add(ev.play_name);
          startedPlays.push(ev.play_name);
        }
        for (const h of ev.hosts) {
          hostsSet.add(h);
        }
      } else if (ev.kind === "task_started") {
        currentPlay = ev.play_name || currentPlay;
        latestTask = ev.task_name;
        startedTaskNames.add(ev.task_name);
        hostsSet.add(ev.host);
      } else if (ev.kind === "task_finished") {
        startedTaskNames.add(ev.task_name);
        finishedTaskNames.add(ev.task_name);
        hostsSet.add(ev.host);
        if (ev.failed) {
          if (currentPlay) {
            failedPlays.add(currentPlay);
          }
          liveFailed.push({
            seq: frame.seq,
            host: ev.host,
            task_name: ev.task_name,
            stdout: ev.stdout,
            stderr: ev.stderr,
            playName: currentPlay,
          });
        }
      }
    }

    const planNames =
      outline && outline.plays.length > 0 ? outline.plays.map((p) => p.name) : startedPlays;

    const lastStartedIdx = planNames.reduce(
      (acc, name, idx) => (startedSet.has(name) ? idx : acc),
      -1,
    );

    const plans: PipelineStagePlan[] = planNames.map((rawName, idx) => {
      const label = formatPlayName(rawName);
      if (failedPlays.has(rawName)) {
        return { rawName, label, state: "failed" };
      }
      if (effectiveStatus === "succeeded") {
        return { rawName, label, state: "done" };
      }
      if (idx < lastStartedIdx) {
        return { rawName, label, state: "done" };
      }
      if (idx === lastStartedIdx) {
        if (effectiveStatus === "failed") {
          return { rawName, label, state: "failed" };
        }
        return { rawName, label, state: isActive ? "active" : "done" };
      }
      return { rawName, label, state: "pending" };
    });

    return {
      stagePlans: plans,
      completedTaskCount: finishedTaskNames.size,
      observedTaskCount: startedTaskNames.size,
      observedHostCount: hostsSet.size,
      streamFailedTasks: liveFailed,
      activeTaskName: latestTask,
    };
  }, [stream.frames, outline, effectiveStatus, isActive]);

  const transferState = useMemo<JobTransferData>(() => {
    const allLogLines: TransferItemLog[] = [];
    const lastProgressTsByItem = new Map<string, number>();

    for (const frame of stream.frames) {
      const ev = frame.event;
      if (ev.kind === "log_line") {
        allLogLines.push({
          tsMs: frame.ts_ms,
          level: ev.level,
          message: ev.message,
        });
      } else if (ev.kind === "artifact_progress") {
        lastProgressTsByItem.set(ev.item, frame.ts_ms);
      }
    }

    const matchLogsForItem = (itemName: string): TransferItemLog[] => {
      const needle = itemName.toLowerCase();
      return allLogLines.filter((entry) => entry.message.toLowerCase().includes(needle));
    };

    const primaryItems: TransferItemView[] = [];
    const layerItems: TransferItemView[] = [];

    for (const prog of stream.artifactProgress.values()) {
      const pct =
        prog.bytesTotal && prog.bytesTotal > 0
          ? Math.min(100, Math.round((prog.bytesDone / prog.bytesTotal) * 100))
          : null;
      const done = pct === 100 || (!isActive && prog.bytesDone > 0);
      const isLayer = isLayerTransferItem(prog.item, prog.phase);
      const logs = matchLogsForItem(prog.item);
      const lastLog = logs[logs.length - 1];
      const cachedSkip = logs.some((l) =>
        /skipping|skip existing|already cached|already exists|up to date/i.test(l.message),
      );
      const failed = logs.some((l) => l.level === "error" || /\bfailed\b|error:/i.test(l.message));
      const sizeText = formatBytes(prog.bytesDone);
      const detailText = `${sizeText}${prog.bytesTotal ? ` / ${formatBytes(prog.bytesTotal)}` : ""}`;
      const view: TransferItemView = {
        key: `artifact:${prog.item}`,
        label: prog.item,
        phaseLabel: transferPhaseLabel(prog.item, prog.phase),
        sizeText,
        detailText,
        pct,
        done,
        cachedSkip,
        failed,
        lastTsMs: lastLog?.tsMs ?? lastProgressTsByItem.get(prog.item) ?? null,
        summaryLine: lastLog?.message ?? "",
        logs,
      };
      if (isLayer) {
        layerItems.push(view);
      } else {
        primaryItems.push(view);
      }
    }

    const activeCount = primaryItems.filter((i) => !i.done && !i.failed).length;
    const completedCount = primaryItems.filter((i) => i.done && !i.failed).length;
    const skippedCount = primaryItems.filter((i) => i.cachedSkip).length;

    return {
      primaryItems,
      layerItems,
      activeCount,
      completedCount,
      skippedCount,
      totalCount: primaryItems.length + layerItems.length,
    };
  }, [stream.frames, stream.artifactProgress, isActive]);

  const transferProgressBar = useMemo(() => {
    const total = transferState.primaryItems.length;
    if (total === 0) {
      return null;
    }
    const activeItem = transferState.primaryItems.find((i) => !i.done && !i.failed);
    const failedItem = transferState.primaryItems.find((i) => i.failed);
    let headline = "等待传输";
    if (effectiveStatus === "succeeded") {
      headline = "传输完成";
    } else if (failedItem || effectiveStatus === "failed") {
      headline = failedItem ? `传输失败：${failedItem.label}` : "传输失败";
    } else if (effectiveStatus === "cancelled") {
      headline = "任务已取消";
    } else if (activeItem) {
      headline = `${activeItem.phaseLabel}：${activeItem.label}`;
    } else {
      headline = "传输中";
    }
    const pct =
      effectiveStatus === "succeeded"
        ? 100
        : Math.round(
            (transferState.primaryItems.reduce(
              (acc, item) => acc + (item.done ? 100 : (item.pct ?? 0)),
              0,
            ) /
              (total * 100)) *
              100,
          );
    return {
      headline,
      counterText: `${transferState.completedCount} / ${total} 项`,
      pct: Math.min(100, Math.max(0, pct)),
    };
  }, [transferState, effectiveStatus]);

  const completedStages = stagePlans.filter(
    (s) => s.state === "done" || s.state === "skipped",
  ).length;
  const singlePlayTaskTotal = useMemo(() => {
    if (stagePlans.length !== 1) {
      return 0;
    }
    const outlineTasks = outline?.plays[0]?.tasks.length ?? 0;
    return Math.max(outlineTasks, observedTaskCount);
  }, [stagePlans.length, outline, observedTaskCount]);

  const activeTaskFraction = useMemo(() => {
    if (!isActive || stream.taskProgress.size === 0) {
      return 0;
    }
    let frac = 0;
    for (const tp of stream.taskProgress.values()) {
      frac += Math.min(100, Math.max(0, tp.percent)) / 100;
    }
    return frac;
  }, [isActive, stream.taskProgress]);

  const { stagePct, stageCounterText, stageHeadline } = useMemo(() => {
    if (stagePlans.length === 0) {
      return { stagePct: null, stageCounterText: "", stageHeadline: "" };
    }
    const failedStage = stagePlans.find((s) => s.state === "failed");
    const activeStage = stagePlans.find((s) => s.state === "active");

    let headline = "等待执行";
    if (effectiveStatus === "succeeded") {
      headline = "全部阶段已完成";
    } else if (failedStage) {
      headline = `中断于：${failedStage.label}`;
    } else if (effectiveStatus === "cancelled") {
      headline = "任务已取消";
    } else if (activeStage) {
      headline =
        stagePlans.length === 1 && activeTaskName
          ? `正在执行：${activeTaskName}`
          : `正在执行：${activeStage.label}`;
    }

    if (stagePlans.length === 1 && singlePlayTaskTotal > 0) {
      if (effectiveStatus === "succeeded") {
        const doneCount = Math.max(completedTaskCount, observedTaskCount);
        const totalDisplay = doneCount > 0 ? doneCount : singlePlayTaskTotal;
        return {
          stagePct: 100,
          stageCounterText: `${totalDisplay} / ${totalDisplay} 步骤`,
          stageHeadline: headline,
        };
      }
      const rawPct = Math.round(
        ((completedTaskCount + activeTaskFraction) / singlePlayTaskTotal) * 100,
      );
      return {
        stagePct: Math.min(99, Math.max(0, rawPct)),
        stageCounterText: `${completedTaskCount} / ${singlePlayTaskTotal} 步骤`,
        stageHeadline: headline,
      };
    }

    const pct =
      effectiveStatus === "succeeded"
        ? 100
        : Math.round((completedStages / stagePlans.length) * 100);
    return {
      stagePct: pct,
      stageCounterText: `${completedStages} / ${stagePlans.length} 阶段`,
      stageHeadline: headline,
    };
  }, [
    stagePlans,
    effectiveStatus,
    activeTaskName,
    singlePlayTaskTotal,
    completedTaskCount,
    observedTaskCount,
    activeTaskFraction,
    completedStages,
  ]);

  const clusterName = detail?.cluster_id
    ? (clusters.find((c) => c.id === detail.cluster_id)?.name ?? detail.cluster_id.slice(0, 8))
    : null;

  const handleCancel = useCallback(async () => {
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
  }, [jobId, loadDetail, pushToast]);

  const topBarSlot = useMemo(
    () => ({
      left: (
        <div className="flex items-center gap-2 min-w-0">
          <button
            type="button"
            onClick={() => onNavigate("/jobs")}
            aria-label="返回任务记录"
            title="任务记录"
            className="inline-flex h-7 w-7 items-center justify-center rounded-md rtkk-btn-ghost shrink-0 cursor-pointer"
          >
            <ArrowLeft size={15} />
          </button>
          <button
            type="button"
            onClick={() => onNavigate("/jobs")}
            className="hidden sm:inline text-xs font-medium hover:underline cursor-pointer shrink-0"
            style={{ color: "var(--text-muted)" }}
          >
            任务记录
          </button>
          <span
            aria-hidden="true"
            className="hidden sm:inline text-xs shrink-0"
            style={{ color: "var(--text-muted)" }}
          >
            /
          </span>
          <h1
            className="text-[15px] font-semibold tracking-tight truncate m-0"
            style={{ color: "var(--text)" }}
          >
            {detail ? formatJobTitle(detail.kind, detail.title) : "任务详情"}
          </h1>
          {detail ? (
            <>
              <span
                className={`${jobStatusBadgeClass(effectiveStatus)} shrink-0`}
                data-testid="job-detail-status"
              >
                {isActive ? <Loader2 size={11} className="animate-spin" /> : null}
                <span>{jobStatusLabel(effectiveStatus)}</span>
              </span>
              <span
                className="hidden sm:inline-flex items-center gap-1 text-xs font-mono-code tabular-nums shrink-0"
                style={{ color: "var(--text-muted)" }}
              >
                <Clock size={12} />
                <span>{formatDurationMs(elapsedMs)}</span>
              </span>
            </>
          ) : null}
        </div>
      ),
      right: detail ? (
        <>
          {detail.cluster_id && clusterName ? (
            <Button
              variant="secondary"
              size="sm"
              icon={<Server size={13} />}
              className="hidden sm:inline-flex"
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
              {cancelling ? "取消中…" : "取消"}
            </Button>
          ) : null}
        </>
      ) : null,
    }),
    [detail, effectiveStatus, isActive, elapsedMs, clusterName, cancelling, onNavigate, handleCancel],
  );

  useTopBarSlot(topBarSlot);

  const primaryFailure = useMemo(() => {
    if (streamFailedTasks.length > 0) {
      const f = streamFailedTasks[streamFailedTasks.length - 1]!;
      return {
        host: f.host,
        taskName: f.task_name,
        stageLabel: f.playName ? formatPlayName(f.playName) : null,
        headline: extractErrorHeadline(f.stderr, f.stdout),
        fullOutput: [f.stdout.trim(), f.stderr.trim()].filter(Boolean).join("\n"),
      };
    }
    if (failedFallback.length > 0) {
      const f = failedFallback[failedFallback.length - 1]!;
      return {
        host: f.host,
        taskName: f.task_name,
        stageLabel: null,
        headline: extractErrorHeadline(f.stderr, f.stdout),
        fullOutput: [f.stdout.trim(), f.stderr.trim()].filter(Boolean).join("\n"),
      };
    }
    return null;
  }, [streamFailedTasks, failedFallback]);

  const effectiveError = stream.jobError ?? detail?.error ?? null;
  const isTransferOnly =
    detail?.kind === "registry_pull" ||
    detail?.kind === "registry_push" ||
    detail?.kind === "harbor_mirror_import" ||
    (stream.artifactProgress.size > 0 && stagePlans.length === 0);

  return (
    <div className="space-y-3 w-full min-w-0 flex-1 flex flex-col">
      <StateView loading={loading && !detail} error={error} onRetry={() => void loadDetail()}>
        {detail ? (
          <div className="space-y-3 flex-1 flex flex-col min-h-0">
            {stagePlans.length > 0 || transferProgressBar ? (
              <section
                className="park-card px-3.5 py-2 space-y-1.5 shrink-0"
                data-testid="job-stage-stepper"
              >
                <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                  <div className="flex items-center gap-2 min-w-0">
                    <span className="font-semibold truncate">
                      {stagePlans.length > 0 ? stageHeadline : transferProgressBar?.headline}
                    </span>
                    {stagePlans.length > 0 && observedHostCount > 1 ? (
                      <span
                        className="font-mono-code tabular-nums shrink-0"
                        style={{ color: "var(--text-muted)" }}
                      >
                        · {observedHostCount} 节点
                      </span>
                    ) : null}
                  </div>
                  <div
                    className="flex flex-wrap items-center gap-x-2 gap-y-0.5 font-mono-code tabular-nums text-[11px]"
                    style={{ color: "var(--text-muted)" }}
                  >
                    <span>
                      {stagePlans.length > 0
                        ? `${stageCounterText}${stagePct !== null ? ` · ${stagePct}%` : ""}`
                        : `${transferProgressBar?.counterText ?? ""} · ${transferProgressBar?.pct ?? 0}%`}
                    </span>
                    <span className="hidden sm:inline" aria-hidden="true">
                      ·
                    </span>
                    <span>
                      {formatTimestampMs(detail.created_at_ms).slice(5)}
                      {detail.finished_at_ms
                        ? ` → ${formatTimestampMs(detail.finished_at_ms).slice(11)}`
                        : ""}
                    </span>
                    <span className="hidden sm:inline" aria-hidden="true">
                      ·
                    </span>
                    <button
                      type="button"
                      onClick={() =>
                        void copyTextToClipboard(detail.id).then((ok) =>
                          pushToast(ok ? "success" : "error", ok ? "已复制任务 ID" : "复制失败"),
                        )
                      }
                      className="hover:underline cursor-pointer"
                      title={detail.id}
                    >
                      #{formatShortJobId(detail.id)}
                    </button>
                  </div>
                </div>
                <div
                  className="w-full h-1 rounded-full overflow-hidden"
                  style={{ backgroundColor: "var(--surface-2)" }}
                >
                  <div
                    className="h-full transition-[width] duration-300"
                    style={{
                      width: `${stagePlans.length > 0 ? (stagePct ?? 0) : (transferProgressBar?.pct ?? 0)}%`,
                      backgroundColor:
                        effectiveStatus === "failed" ? "var(--danger)" : "var(--accent)",
                    }}
                  />
                </div>
              </section>
            ) : (
              <div
                className="flex flex-wrap items-center justify-between gap-2 text-xs font-mono-code tabular-nums px-0.5"
                style={{ color: "var(--text-muted)" }}
              >
                <span>
                  开始 {formatTimestampMs(detail.created_at_ms)}
                  {detail.finished_at_ms
                    ? ` · 结束 ${formatTimestampMs(detail.finished_at_ms).slice(11)}`
                    : ""}
                </span>
                <button
                  type="button"
                  onClick={() =>
                    void copyTextToClipboard(detail.id).then((ok) =>
                      pushToast(ok ? "success" : "error", ok ? "已复制任务 ID" : "复制失败"),
                    )
                  }
                  className="hover:underline cursor-pointer"
                  title={detail.id}
                >
                  #{formatShortJobId(detail.id)}
                </button>
              </div>
            )}

            {primaryFailure || effectiveError ? (
              <section
                className="park-card px-3.5 py-2.5 space-y-2 shrink-0"
                style={{
                  borderColor: "var(--status-err-border)",
                  backgroundColor: "var(--status-err-bg)",
                }}
                data-testid="failed-task-locator"
              >
                <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-2">
                  <div
                    className="flex items-start gap-2 text-xs min-w-0 flex-1"
                    style={{ color: "var(--status-err-fg)" }}
                  >
                    <AlertTriangle size={14} className="shrink-0 mt-0.5" />
                    <div className="flex flex-wrap items-center gap-1.5 min-w-0">
                      <span className="font-semibold break-words">
                        {primaryFailure
                          ? `${primaryFailure.stageLabel ? `${primaryFailure.stageLabel} / ` : ""}${primaryFailure.taskName}`
                          : "执行失败"}
                      </span>
                      {primaryFailure ? (
                        <span
                          className="px-1.5 py-0.5 rounded font-mono-code text-[11px] border shrink-0"
                          style={{
                            borderColor: "var(--status-err-border)",
                            backgroundColor: "var(--bg)",
                          }}
                        >
                          {primaryFailure.host}
                        </span>
                      ) : null}
                    </div>
                  </div>
                  <div className="flex items-center justify-end gap-1 shrink-0">
                    {primaryFailure?.fullOutput ? (
                      <Button
                        variant="ghost"
                        size="sm"
                        icon={showFullError ? <ChevronUp size={12} /> : <ChevronDown size={12} />}
                        onClick={() => setShowFullError((prev) => !prev)}
                      >
                        {showFullError ? "收起输出" : "展开输出"}
                      </Button>
                    ) : null}
                    <Button
                      variant="ghost"
                      size="sm"
                      icon={<Copy size={12} />}
                      onClick={() =>
                        void copyTextToClipboard(
                          primaryFailure?.fullOutput || effectiveError || "",
                        ).then((ok) =>
                          pushToast(ok ? "success" : "error", ok ? "已复制诊断" : "复制失败"),
                        )
                      }
                    >
                      复制诊断
                    </Button>
                  </div>
                </div>
                <pre
                  className="m-0 p-2.5 rounded-md text-xs font-mono-code whitespace-pre-wrap break-words"
                  style={{
                    backgroundColor: "var(--bg)",
                    color: "var(--status-err-fg)",
                  }}
                >
                  {primaryFailure ? primaryFailure.headline : effectiveError}
                </pre>
                {showFullError && primaryFailure?.fullOutput ? (
                  <pre
                    className="m-0 p-2.5 rounded-md max-h-64 overflow-auto text-[11px] font-mono-code whitespace-pre"
                    style={{
                      backgroundColor: "var(--bg)",
                      color: "var(--text)",
                    }}
                  >
                    {primaryFailure.fullOutput}
                  </pre>
                ) : null}
              </section>
            ) : null}

            <JobLogViewer
              frames={stream.frames}
              stages={stagePlans}
              taskProgress={stream.taskProgress}
              transfers={transferState}
              showPipeline={!isTransferOnly}
              jobActive={isActive}
              jobId={detail.id}
            />
          </div>
        ) : null}
      </StateView>
    </div>
  );
}
