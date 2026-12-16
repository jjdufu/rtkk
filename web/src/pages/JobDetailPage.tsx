import {
  AlertTriangle,
  ArrowLeft,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  ChevronsDownUp,
  ChevronsUpDown,
  Clock,
  Copy,
  Loader2,
  RefreshCw,
  Search,
  Server,
  XCircle,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { JobLogViewer, type PipelineStagePlan } from "../components/JobLogViewer";
import { Button, IconButton } from "../components/primitives/Button";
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

interface TransferItemLog {
  tsMs: number;
  level: string;
  message: string;
}

interface TransferItemView {
  key: string;
  label: string;
  phaseLabel: string;
  sizeText: string;
  detailText: string;
  pct: number | null;
  done: boolean;
  cachedSkip: boolean;
  failed: boolean;
  lastTsMs: number | null;
  summaryLine: string;
  logs: TransferItemLog[];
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
  const [showCompletedLayers, setShowCompletedLayers] = useState(false);
  const [showFullError, setShowFullError] = useState(false);
  const [transferSearch, setTransferSearch] = useState("");
  const [expandedTransfers, setExpandedTransfers] = useState<Readonly<Record<string, boolean>>>({});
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
    setExpandedTransfers({});
    setTransferSearch("");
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

  const transferState = useMemo(() => {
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

    if (isActive) {
      for (const tp of stream.taskProgress.values()) {
        if (stream.artifactProgress.has(tp.taskName) || tp.percent >= 100) {
          continue;
        }
        primaryItems.push({
          key: `task:${tp.host}:${tp.taskName}`,
          label: tp.taskName,
          phaseLabel: "下载",
          sizeText: `${tp.percent}%`,
          detailText: tp.detail || `${tp.percent}%`,
          pct: tp.percent,
          done: false,
          cachedSkip: false,
          failed: false,
          lastTsMs: null,
          summaryLine: tp.detail || "",
          logs: [],
        });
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
  }, [stream.frames, stream.artifactProgress, stream.taskProgress, isActive]);

  const filteredPrimaryTransfers = useMemo(() => {
    const q = transferSearch.trim().toLowerCase();
    if (!q) {
      return transferState.primaryItems;
    }
    return transferState.primaryItems.filter(
      (item) =>
        item.label.toLowerCase().includes(q) ||
        item.summaryLine.toLowerCase().includes(q) ||
        item.phaseLabel.toLowerCase().includes(q),
    );
  }, [transferState.primaryItems, transferSearch]);

  const allTransfersExpanded =
    filteredPrimaryTransfers.length > 0 &&
    filteredPrimaryTransfers.every((item) => Boolean(expandedTransfers[item.key]));

  const toggleAllTransfers = () => {
    const nextVal = !allTransfersExpanded;
    setExpandedTransfers((prev) => {
      const next = { ...prev };
      for (const item of filteredPrimaryTransfers) {
        next[item.key] = nextVal;
      }
      return next;
    });
  };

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
          <IconButton
            size="sm"
            aria-label="刷新"
            title="刷新"
            onClick={() => void loadDetail(true)}
          >
            <RefreshCw size={13} />
          </IconButton>
        </>
      ) : null,
    }),
    [detail, effectiveStatus, isActive, elapsedMs, clusterName, cancelling, onNavigate, handleCancel, loadDetail],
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
            {stagePlans.length > 0 ? (
              <section
                className="park-card px-3.5 py-2 space-y-1.5 shrink-0"
                data-testid="job-stage-stepper"
              >
                <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                  <div className="flex items-center gap-2 min-w-0">
                    <span className="font-semibold truncate">{stageHeadline}</span>
                    {observedHostCount > 1 ? (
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
                      {stageCounterText}
                      {stagePct !== null ? ` · ${stagePct}%` : ""}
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
                      width: `${stagePct ?? 0}%`,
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

            {transferState.totalCount > 0 ? (
              <section
                className="park-panel overflow-hidden shrink-0"
                data-testid="job-transfer-progress"
              >
                <div
                  className="px-3 py-2 border-b flex flex-wrap items-center justify-between gap-2 text-xs"
                  style={{
                    backgroundColor: "var(--surface)",
                    borderColor: "var(--border-subtle)",
                  }}
                >
                  <div className="flex flex-wrap items-center gap-2 min-w-0">
                    <span className="font-semibold">传输清单</span>
                    <span
                      className="font-mono-code tabular-nums text-[11px]"
                      style={{ color: "var(--text-muted)" }}
                    >
                      共 {transferState.primaryItems.length} 项
                      {transferState.activeCount > 0 ? ` · 进行中 ${transferState.activeCount}` : ""}
                      {transferState.completedCount > 0
                        ? ` · 已完成 ${transferState.completedCount}`
                        : ""}
                      {transferState.skippedCount > 0
                        ? ` (缓存跳过 ${transferState.skippedCount})`
                        : ""}
                    </span>
                  </div>

                  <div className="flex flex-wrap items-center gap-1.5">
                    {transferState.primaryItems.length > 3 ? (
                      <div className="relative w-40">
                        <Search
                          size={12}
                          className="pointer-events-none absolute left-2 top-1/2 -translate-y-1/2"
                          style={{ color: "var(--text-muted)" }}
                        />
                        <input
                          type="search"
                          value={transferSearch}
                          onChange={(e) => setTransferSearch(e.target.value)}
                          placeholder="kube-apiserver / cilium"
                          aria-label="筛选传输项"
                          className="park-input w-full h-7 text-xs pl-7"
                        />
                      </div>
                    ) : null}
                    {filteredPrimaryTransfers.length > 0 ? (
                      <button
                        type="button"
                        onClick={toggleAllTransfers}
                        className="inline-flex h-7 px-2 items-center gap-1 rounded-md border text-xs cursor-pointer transition-colors"
                        style={{
                          borderColor: "var(--control-border)",
                          backgroundColor: "var(--control-bg)",
                          color: "var(--text-muted)",
                        }}
                      >
                        {allTransfersExpanded ? (
                          <ChevronsDownUp size={13} />
                        ) : (
                          <ChevronsUpDown size={13} />
                        )}
                        <span>{allTransfersExpanded ? "收起全部" : "展开全部"}</span>
                      </button>
                    ) : null}
                    {transferState.layerItems.length > 0 ? (
                      <Button
                        variant="ghost"
                        size="sm"
                        icon={
                          showCompletedLayers ? <ChevronUp size={13} /> : <ChevronDown size={13} />
                        }
                        onClick={() => setShowCompletedLayers((prev) => !prev)}
                      >
                        层明细 ({transferState.layerItems.length})
                      </Button>
                    ) : null}
                  </div>
                </div>

                {filteredPrimaryTransfers.length > 0 ? (
                  <div
                    className="max-h-80 overflow-y-auto divide-y"
                    style={{
                      backgroundColor: "var(--bg)",
                      borderColor: "var(--border-subtle)",
                    }}
                  >
                    {filteredPrimaryTransfers.map((item) => {
                      const expanded = Boolean(expandedTransfers[item.key]);
                      return (
                        <div
                          key={item.key}
                          data-transfer-row={item.label}
                          style={{ borderColor: "var(--border-subtle)" }}
                        >
                          <button
                            type="button"
                            aria-expanded={expanded}
                            onClick={() =>
                              setExpandedTransfers((prev) => ({
                                ...prev,
                                [item.key]: !expanded,
                              }))
                            }
                            className="w-full px-3 py-2 flex items-center justify-between gap-2 text-left cursor-pointer hover:bg-[color-mix(in_srgb,var(--muted)_60%,transparent)] transition-colors"
                          >
                            <div className="flex items-center gap-2 min-w-0 flex-1">
                              <span
                                className="shrink-0 opacity-70"
                                style={{ color: "var(--text-muted)" }}
                              >
                                {expanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
                              </span>
                              {item.failed ? (
                                <XCircle
                                  size={13}
                                  className="shrink-0"
                                  style={{ color: "var(--status-err-fg)" }}
                                />
                              ) : item.done ? (
                                <CheckCircle2
                                  size={13}
                                  className="shrink-0"
                                  style={{ color: "var(--status-ok-fg)" }}
                                />
                              ) : (
                                <Loader2
                                  size={13}
                                  className="shrink-0 animate-spin"
                                  style={{ color: "var(--xblue)" }}
                                />
                              )}
                              <span
                                className="text-xs font-mono-code font-medium truncate shrink-0 max-w-[200px] sm:max-w-[260px]"
                                style={{ color: "var(--text)" }}
                                title={item.label}
                              >
                                {item.label}
                              </span>
                              <span
                                className="text-[10px] px-1.5 py-0.5 rounded shrink-0"
                                style={{
                                  backgroundColor: "var(--muted)",
                                  color: "var(--text-muted)",
                                }}
                              >
                                {item.phaseLabel}
                              </span>
                              {item.summaryLine ? (
                                <span
                                  className="hidden lg:inline text-[11px] font-mono-code truncate flex-1 min-w-0"
                                  style={{ color: "var(--text-muted)" }}
                                  title={item.summaryLine}
                                >
                                  {item.summaryLine}
                                </span>
                              ) : null}
                            </div>

                            <div className="flex items-center gap-2.5 shrink-0 text-[11px] font-mono-code tabular-nums">
                              {!item.done && item.pct !== null ? (
                                <div
                                  className="w-16 h-1.5 rounded-full overflow-hidden hidden sm:block"
                                  style={{ backgroundColor: "var(--surface-2)" }}
                                >
                                  <div
                                    className="h-full transition-[width] duration-200"
                                    style={{
                                      width: `${item.pct}%`,
                                      backgroundColor: "var(--accent)",
                                    }}
                                  />
                                </div>
                              ) : null}
                              <span style={{ color: "var(--text-muted)" }}>{item.sizeText}</span>
                              <span
                                className={`park-badge ${
                                  item.failed
                                    ? "park-badge-err"
                                    : item.done
                                      ? "park-badge-ok"
                                      : "park-badge-blue"
                                }`}
                              >
                                {item.failed
                                  ? "失败"
                                  : item.cachedSkip
                                    ? "缓存命中"
                                    : item.done
                                      ? "完成"
                                      : item.pct !== null
                                        ? `${item.pct}%`
                                        : "进行中"}
                              </span>
                            </div>
                          </button>

                          {expanded ? (
                            <div
                              className="px-3.5 py-2.5 border-t space-y-2"
                              style={{
                                borderColor: "var(--border-subtle)",
                                backgroundColor: "var(--surface)",
                              }}
                            >
                              <div
                                className="flex flex-wrap items-center justify-between gap-2 text-[11px] font-mono-code tabular-nums"
                                style={{ color: "var(--text-muted)" }}
                              >
                                <div className="flex flex-wrap items-center gap-2.5">
                                  <span>阶段: {item.phaseLabel}</span>
                                  <span>传输量: {item.detailText}</span>
                                  {item.pct !== null ? <span>进度: {item.pct}%</span> : null}
                                  {item.lastTsMs ? (
                                    <span>时间: {formatTimestampMs(item.lastTsMs).slice(11)}</span>
                                  ) : null}
                                </div>
                                {item.logs.length > 0 ? (
                                  <button
                                    type="button"
                                    onClick={() =>
                                      void copyTextToClipboard(
                                        item.logs.map((l) => l.message).join("\n"),
                                      ).then((ok) =>
                                        pushToast(
                                          ok ? "success" : "error",
                                          ok ? "已复制详情" : "复制失败",
                                        ),
                                      )
                                    }
                                    className="inline-flex items-center gap-1 hover:underline cursor-pointer"
                                    style={{ color: "var(--xblue)" }}
                                  >
                                    <Copy size={11} />
                                    <span>复制</span>
                                  </button>
                                ) : null}
                              </div>

                              {item.logs.length > 0 ? (
                                <pre
                                  className="m-0 px-2.5 py-2 rounded border text-[11px] leading-[1.45] font-mono-code whitespace-pre overflow-x-auto max-h-48 overflow-y-auto"
                                  style={{
                                    backgroundColor: "var(--bg)",
                                    borderColor: "var(--border-subtle)",
                                    color: "var(--text)",
                                  }}
                                >
                                  {item.logs
                                    .map(
                                      (l) =>
                                        `[${formatTimestampMs(l.tsMs).slice(11)}] ${l.message}`,
                                    )
                                    .join("\n")}
                                </pre>
                              ) : (
                                <div
                                  className="px-2.5 py-1.5 rounded border text-[11px] font-mono-code"
                                  style={{
                                    backgroundColor: "var(--bg)",
                                    borderColor: "var(--border-subtle)",
                                    color: "var(--text-muted)",
                                  }}
                                >
                                  无额外日志输出（传输量 {item.detailText}）
                                </div>
                              )}
                            </div>
                          ) : null}
                        </div>
                      );
                    })}
                  </div>
                ) : (
                  <div
                    className="py-6 text-center text-xs"
                    style={{ color: "var(--text-muted)", backgroundColor: "var(--bg)" }}
                  >
                    无匹配传输项
                  </div>
                )}

                {showCompletedLayers && transferState.layerItems.length > 0 ? (
                  <div
                    className="max-h-48 overflow-y-auto border-t divide-y text-[11px] font-mono-code tabular-nums"
                    style={{
                      borderColor: "var(--border-subtle)",
                      backgroundColor: "var(--surface)",
                    }}
                  >
                    {transferState.layerItems.map((layer) => (
                      <div
                        key={layer.key}
                        className="px-3 py-1.5 flex items-center justify-between gap-2"
                        style={{ borderColor: "var(--border-subtle)" }}
                      >
                        <span className="truncate" title={layer.label}>
                          {layer.label}
                        </span>
                        <span className="shrink-0" style={{ color: "var(--text-muted)" }}>
                          {layer.detailText}
                        </span>
                      </div>
                    ))}
                  </div>
                ) : null}
              </section>
            ) : null}

            <JobLogViewer
              frames={stream.frames}
              stages={stagePlans}
              taskProgress={stream.taskProgress}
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
