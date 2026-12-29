import {
  ArrowDown,
  ArrowUpDown,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  ChevronsDownUp,
  ChevronsUpDown,
  Circle,
  Copy,
  Download,
  Layers,
  Loader2,
  MinusCircle,
  Server,
  Terminal,
  WrapText,
  XCircle,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import type { SseExecutionFrame } from "../lib/api/jobs";
import { copyTextToClipboard } from "../lib/clipboard";
import { formatDurationMs, formatTimestampMs } from "../lib/format";
import { formatPlayName } from "../lib/jobLabels";
import { type LiveTaskProgress, taskProgressKey } from "../lib/sse";
import { Button } from "./primitives/Button";
import { Select, type SelectOption } from "./primitives/Select";
import { useToast } from "./primitives/Toast";

export type StageVisualState = "done" | "skipped" | "active" | "failed" | "pending";

export interface PipelineStagePlan {
  rawName: string;
  label: string;
  state: StageVisualState;
}

interface HostExecution {
  host: string;
  state: "running" | "ok" | "changed" | "failed" | "skipped";
  durationMs?: number;
  stdout: string;
  stderr: string;
  percent?: number;
  finishedTsMs?: number;
}

interface PipelineStep {
  key: string;
  playName: string;
  taskName: string;
  hosts: Map<string, HostExecution>;
}

export interface TransferItemLog {
  tsMs: number;
  level: string;
  message: string;
}

export interface TransferItemView {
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

export interface JobTransferData {
  primaryItems: readonly TransferItemView[];
  layerItems: readonly TransferItemView[];
  activeCount: number;
  completedCount: number;
  skippedCount: number;
  totalCount: number;
}

export interface JobLogViewerProps {
  frames: readonly SseExecutionFrame[];
  stages?: readonly PipelineStagePlan[];
  taskProgress?: ReadonlyMap<string, LiveTaskProgress>;
  transfers?: JobTransferData;
  showPipeline?: boolean;
  jobActive?: boolean;
  jobId?: string;
}

type WorkspaceTab = "pipeline" | "nodes" | "transfers" | "logs";
type StepFilterMode = "all" | "active_only" | "failed_only";

const ALL_STAGES_KEY = "__all__";
const EMPTY_PROGRESS_MAP: ReadonlyMap<string, LiveTaskProgress> = new Map();
const EMPTY_STAGES: readonly PipelineStagePlan[] = [];

function compareHostNames(a: string, b: string): number {
  return a.localeCompare(b, undefined, { numeric: true, sensitivity: "base" });
}

function hostPriority(state: HostExecution["state"]): number {
  if (state === "failed") {
    return 0;
  }
  if (state === "running") {
    return 1;
  }
  if (state === "changed") {
    return 2;
  }
  if (state === "ok") {
    return 3;
  }
  return 4;
}

function isBoilerplateEngineLog(message: string): boolean {
  const trimmed = message.trim();
  return (
    trimmed === "ok" ||
    trimmed === "changed" ||
    trimmed.startsWith("PLAY [") ||
    trimmed.startsWith("TASK [") ||
    trimmed.startsWith("Target hosts: [") ||
    trimmed.startsWith("ok: [") ||
    trimmed.startsWith("changed: [") ||
    trimmed.startsWith("fatal:")
  );
}

function hostStateLabel(state: HostExecution["state"]): string {
  switch (state) {
    case "ok":
      return "完成";
    case "changed":
      return "变更";
    case "skipped":
      return "跳过";
    case "failed":
      return "失败";
    case "running":
      return "运行中";
  }
}

function summarizeStep(step: PipelineStep) {
  let ok = 0;
  let changed = 0;
  let skipped = 0;
  let failed = 0;
  let running = 0;
  let maxDurationMs = 0;
  let hasOutput = false;

  for (const h of step.hosts.values()) {
    if (h.state === "failed") {
      failed += 1;
    } else if (h.state === "running") {
      running += 1;
    } else if (h.state === "changed") {
      changed += 1;
    } else if (h.state === "skipped") {
      skipped += 1;
    } else {
      ok += 1;
    }
    if (h.durationMs !== undefined && h.durationMs > maxDurationMs) {
      maxDurationMs = h.durationMs;
    }
    const trimmedOut = h.stdout.trim();
    const trimmedErr = h.stderr.trim();
    const meaningfulOut =
      trimmedErr.length > 0 ||
      (trimmedOut.length > 0 && !(h.state === "skipped" && trimmedOut.toLowerCase() === "skipped"));
    if (meaningfulOut) {
      hasOutput = true;
    }
  }

  const total = step.hosts.size;
  const doneCount = ok + changed;
  const overall: HostExecution["state"] =
    failed > 0
      ? "failed"
      : running > 0
        ? "running"
        : doneCount > 0
          ? changed > 0
            ? "changed"
            : "ok"
          : "skipped";

  let text = "";
  if (total === 1) {
    text = hostStateLabel(overall);
  } else if (failed > 0) {
    text = skipped > 0 ? `${failed} 失败 · ${skipped} 跳过` : `${failed} 失败 / ${total}`;
  } else if (running > 0) {
    text = `${running}/${total} 运行中`;
  } else if (doneCount === total) {
    text = changed > 0 ? `${total} 节点变更` : `${total} 节点完成`;
  } else if (skipped === total) {
    text = `${total} 节点跳过`;
  } else {
    text = `${doneCount} 完成 · ${skipped} 跳过`;
  }

  return {
    ok,
    changed,
    failed,
    running,
    doneCount,
    skipped,
    total,
    maxDurationMs,
    hasOutput,
    overall,
    text,
  };
}

function filterStepHosts(step: PipelineStep, hostFilter: string): HostExecution[] {
  return Array.from(step.hosts.values())
    .filter((h) => hostFilter === "__all__" || h.host === hostFilter)
    .sort(
      (a, b) =>
        hostPriority(a.state) - hostPriority(b.state) || compareHostNames(a.host, b.host),
    );
}

function hostChipStyle(state: HostExecution["state"], selected: boolean) {
  if (state === "failed") {
    return {
      backgroundColor: "var(--status-err-bg)",
      color: "var(--status-err-fg)",
      boxShadow: selected
        ? "inset 0 0 0 1px color-mix(in srgb, var(--danger) 55%, transparent)"
        : undefined,
    };
  }
  if (state === "running") {
    return {
      backgroundColor: "var(--xblue-soft)",
      color: "var(--xblue)",
      boxShadow: selected
        ? "inset 0 0 0 1px color-mix(in srgb, var(--xblue) 50%, transparent)"
        : undefined,
    };
  }
  if (state === "changed") {
    return {
      backgroundColor: selected ? "var(--xblue-soft)" : "var(--status-warn-bg)",
      color: selected ? "var(--xblue)" : "var(--status-warn-fg)",
      boxShadow: selected
        ? "inset 0 0 0 1px color-mix(in srgb, var(--xblue) 45%, transparent)"
        : undefined,
    };
  }
  if (state === "ok") {
    return {
      backgroundColor: selected ? "var(--xblue-soft)" : "var(--status-ok-bg)",
      color: selected ? "var(--xblue)" : "var(--status-ok-fg)",
      boxShadow: selected
        ? "inset 0 0 0 1px color-mix(in srgb, var(--xblue) 45%, transparent)"
        : undefined,
    };
  }
  return {
    backgroundColor: selected
      ? "var(--xblue-soft)"
      : "color-mix(in srgb, var(--muted) 75%, transparent)",
    color: selected ? "var(--xblue)" : "var(--text-muted)",
    boxShadow: selected
      ? "inset 0 0 0 1px color-mix(in srgb, var(--xblue) 45%, transparent)"
      : undefined,
  };
}

function StageStatusIcon({ state }: { state: StageVisualState }) {
  if (state === "done") {
    return <CheckCircle2 size={13} className="shrink-0" style={{ color: "var(--status-ok-fg)" }} />;
  }
  if (state === "failed") {
    return <XCircle size={13} className="shrink-0" style={{ color: "var(--status-err-fg)" }} />;
  }
  if (state === "active") {
    return (
      <Loader2
        size={13}
        className="shrink-0 animate-spin"
        style={{ color: "var(--xblue)" }}
      />
    );
  }
  if (state === "skipped") {
    return <MinusCircle size={13} className="shrink-0" style={{ color: "var(--text-muted)" }} />;
  }
  return (
    <Circle
      size={12}
      className="shrink-0 opacity-45"
      style={{ color: "var(--text-muted)" }}
    />
  );
}

function StepStatusIcon({ state }: { state: HostExecution["state"] }) {
  if (state === "ok") {
    return <CheckCircle2 size={13} className="shrink-0" style={{ color: "var(--status-ok-fg)" }} />;
  }
  if (state === "changed") {
    return (
      <CheckCircle2 size={13} className="shrink-0" style={{ color: "var(--status-warn-fg)" }} />
    );
  }
  if (state === "failed") {
    return <XCircle size={13} className="shrink-0" style={{ color: "var(--status-err-fg)" }} />;
  }
  if (state === "running") {
    return (
      <Loader2
        size={13}
        className="shrink-0 animate-spin"
        style={{ color: "var(--xblue)" }}
      />
    );
  }
  return <MinusCircle size={13} className="shrink-0" style={{ color: "var(--text-muted)" }} />;
}

interface RawLogEntry {
  key: string;
  tsMs: number;
  kind: "play" | "task_start" | "task_done" | "skipped_group" | "log";
  tag: string;
  tone: "ok" | "changed" | "err" | "warn" | "info" | "muted";
  title: string;
  host?: string;
  durationMs?: number;
  stdout?: string;
  stderr?: string;
  skipCount?: number;
}

function downloadTextFile(filename: string, content: string): void {
  const blob = new Blob([content], { type: "text/plain;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = filename;
  document.body.appendChild(link);
  link.click();
  document.body.removeChild(link);
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export function JobLogViewer({
  frames,
  stages = EMPTY_STAGES,
  taskProgress = EMPTY_PROGRESS_MAP,
  transfers,
  showPipeline = true,
  jobActive = false,
  jobId,
}: JobLogViewerProps) {
  const { pushToast } = useToast();
  const hasTransfers = (transfers?.totalCount ?? 0) > 0;
  const [activeTab, setActiveTab] = useState<WorkspaceTab>(
    showPipeline ? "pipeline" : hasTransfers ? "transfers" : "logs",
  );
  const [userPickedTab, setUserPickedTab] = useState(false);
  const [selectedStageName, setSelectedStageName] = useState<string>(ALL_STAGES_KEY);
  const [userPickedStage, setUserPickedStage] = useState(false);
  const [selectedHost, setSelectedHost] = useState<string | null>(null);
  const [stepExpandedOverrides, setStepExpandedOverrides] = useState<
    Readonly<Record<string, boolean>>
  >({});
  const [nodeStepExpanded, setNodeStepExpanded] = useState<Readonly<Record<string, boolean>>>({});
  const [rawExpanded, setRawExpanded] = useState<Readonly<Record<string, boolean>>>({});
  const [selectedStepHost, setSelectedStepHost] = useState<Readonly<Record<string, string>>>({});
  const [expandedTransfers, setExpandedTransfers] = useState<Readonly<Record<string, boolean>>>({});
  const [showCompletedLayers, setShowCompletedLayers] = useState(false);
  const [hostFilter, setHostFilter] = useState("__all__");
  const [stepFilter, setStepFilter] = useState<StepFilterMode>(
    showPipeline ? "active_only" : "all",
  );
  const [wrapLines, setWrapLines] = useState(false);
  const [pinnedToBottom, setPinnedToBottom] = useState(true);
  const [pipelinePinned, setPipelinePinned] = useState(true);
  const logContainerRef = useRef<HTMLDivElement | null>(null);
  const nodeStepsRef = useRef<HTMLDivElement | null>(null);
  const pipelineScrollRef = useRef<HTMLDivElement | null>(null);
  const stageSidebarRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    setUserPickedTab(false);
    setUserPickedStage(false);
    setStepExpandedOverrides({});
    setPipelinePinned(true);
    setExpandedTransfers({});
    setShowCompletedLayers(false);
  }, [jobId]);

  useEffect(() => {
    if (!showPipeline) {
      if (activeTab === "pipeline" || activeTab === "nodes") {
        setActiveTab(hasTransfers ? "transfers" : "logs");
      } else if (!userPickedTab && hasTransfers && activeTab !== "transfers") {
        setActiveTab("transfers");
      } else if (!hasTransfers && activeTab === "transfers") {
        setActiveTab("logs");
      }
      return;
    }
    if (!hasTransfers && activeTab === "transfers") {
      setActiveTab("pipeline");
    }
  }, [showPipeline, hasTransfers, activeTab, userPickedTab]);

  const primaryTransfers = transfers?.primaryItems ?? [];
  const layerTransfers = transfers?.layerItems ?? [];
  const allTransfersExpanded =
    primaryTransfers.length > 0 &&
    primaryTransfers.every((item) => Boolean(expandedTransfers[item.key]));

  const toggleAllTransfers = () => {
    const nextVal = !allTransfersExpanded;
    setExpandedTransfers((prev) => {
      const next = { ...prev };
      for (const item of primaryTransfers) {
        next[item.key] = nextVal;
      }
      return next;
    });
  };

  const { stepsByPlay, allSteps, observedHosts, hasStructuredTasks, hostSummaries } = useMemo(() => {
    const stepsList: PipelineStep[] = [];
    const stepIndex = new Map<string, PipelineStep>();
    const playStepsMap = new Map<string, PipelineStep[]>();
    const hostsSet = new Set<string>();
    let currentPlay = "默认阶段";
    let structured = false;

    const ensureStep = (playName: string, taskName: string): PipelineStep => {
      const key = `${playName}::${taskName}`;
      const existing = stepIndex.get(key);
      if (existing) {
        return existing;
      }
      const created: PipelineStep = {
        key,
        playName,
        taskName,
        hosts: new Map(),
      };
      stepIndex.set(key, created);
      stepsList.push(created);
      const list = playStepsMap.get(playName) ?? [];
      list.push(created);
      playStepsMap.set(playName, list);
      return created;
    };

    for (const frame of frames) {
      const ev = frame.event;
      if (ev.kind === "play_started") {
        structured = true;
        currentPlay = ev.play_name;
        for (const h of ev.hosts) {
          hostsSet.add(h);
        }
      } else if (ev.kind === "task_started") {
        structured = true;
        currentPlay = ev.play_name || currentPlay;
        hostsSet.add(ev.host);
        const step = ensureStep(currentPlay, ev.task_name);
        if (!step.hosts.has(ev.host)) {
          step.hosts.set(ev.host, {
            host: ev.host,
            state: jobActive ? "running" : "skipped",
            stdout: "",
            stderr: "",
          });
        }
      } else if (ev.kind === "task_finished") {
        structured = true;
        hostsSet.add(ev.host);
        const step = ensureStep(currentPlay, ev.task_name);
        step.hosts.set(ev.host, {
          host: ev.host,
          state: ev.failed ? "failed" : ev.skipped ? "skipped" : ev.changed ? "changed" : "ok",
          durationMs: ev.duration_ms,
          stdout: ev.stdout,
          stderr: ev.stderr,
          finishedTsMs: frame.ts_ms,
        });
      }
    }

    const sortedHosts = Array.from(hostsSet).sort(compareHostNames);
    const summaries = sortedHosts.map((host) => {
      let done = 0;
      let changed = 0;
      let skipped = 0;
      let failed = 0;
      let running = 0;
      for (const step of stepsList) {
        const exec = step.hosts.get(host);
        if (!exec) {
          continue;
        }
        if (exec.state === "failed") {
          failed += 1;
        } else if (exec.state === "running") {
          running += 1;
        } else if (exec.state === "skipped") {
          skipped += 1;
        } else if (exec.state === "changed") {
          changed += 1;
          done += 1;
        } else {
          done += 1;
        }
      }
      const overall: HostExecution["state"] =
        failed > 0
          ? "failed"
          : running > 0
            ? "running"
            : done > 0
              ? changed > 0
                ? "changed"
                : "ok"
              : "skipped";
      return {
        host,
        done,
        changed,
        skipped,
        failed,
        running,
        total: done + skipped + failed + running,
        overall,
      };
    });

    return {
      stepsByPlay: playStepsMap,
      allSteps: stepsList,
      observedHosts: sortedHosts,
      hasStructuredTasks: structured,
      hostSummaries: summaries,
    };
  }, [frames, jobActive]);

  const effectiveStages = useMemo<
    Array<PipelineStagePlan & { stepCount: number; totalDurationMs: number }>
  >(() => {
    const base: PipelineStagePlan[] =
      stages.length > 0
        ? stages.map((st) => {
            const steps = stepsByPlay.get(st.rawName) ?? [];
            if (st.state === "done" && steps.length > 0) {
              const allSkipped = steps.every((s) => summarizeStep(s).overall === "skipped");
              if (allSkipped) {
                return { ...st, state: "skipped" };
              }
            }
            return st;
          })
        : Array.from(stepsByPlay.keys()).map((rawName) => {
            const steps = stepsByPlay.get(rawName) ?? [];
            let state: StageVisualState = "done";
            if (steps.some((s) => summarizeStep(s).failed > 0)) {
              state = "failed";
            } else if (steps.some((s) => summarizeStep(s).running > 0)) {
              state = "active";
            } else if (
              steps.length > 0 &&
              steps.every((s) => summarizeStep(s).overall === "skipped")
            ) {
              state = "skipped";
            }
            return { rawName, label: formatPlayName(rawName), state };
          });

    return base.map((st) => {
      const steps = stepsByPlay.get(st.rawName) ?? [];
      let totalDurationMs = 0;
      for (const s of steps) {
        totalDurationMs += summarizeStep(s).maxDurationMs;
      }
      return {
        ...st,
        stepCount: steps.length,
        totalDurationMs,
      };
    });
  }, [stages, stepsByPlay]);

  useEffect(() => {
    if (userPickedStage || effectiveStages.length === 0) {
      return;
    }
    const failedStage = effectiveStages.find((s) => s.state === "failed");
    const activeStage = effectiveStages.find((s) => s.state === "active");
    const nextStage = failedStage
      ? failedStage.rawName
      : activeStage
        ? activeStage.rawName
        : effectiveStages.length > 1
          ? ALL_STAGES_KEY
          : (effectiveStages[0]?.rawName ?? ALL_STAGES_KEY);
    if (nextStage !== selectedStageName) {
      setSelectedStageName(nextStage);
      if (jobActive && activeStage && nextStage === activeStage.rawName) {
        setPipelinePinned(true);
      }
    }
  }, [effectiveStages, userPickedStage, selectedStageName, jobActive]);

  useEffect(() => {
    if (selectedHost && observedHosts.includes(selectedHost)) {
      return;
    }
    const failedHost = hostSummaries.find((h) => h.failed > 0);
    setSelectedHost(failedHost?.host ?? observedHosts[0] ?? null);
  }, [observedHosts, hostSummaries, selectedHost]);

  const skippedStageCount = useMemo(
    () => effectiveStages.filter((s) => s.state === "skipped").length,
    [effectiveStages],
  );

  const sidebarStages = useMemo(() => {
    if (stepFilter === "active_only") {
      const active = effectiveStages.filter((s) => s.state !== "skipped");
      return active.length > 0 ? active : effectiveStages;
    }
    if (stepFilter === "failed_only") {
      const failed = effectiveStages.filter((s) => s.state === "failed");
      return failed.length > 0 ? failed : effectiveStages;
    }
    return effectiveStages;
  }, [effectiveStages, stepFilter]);

  const isMultiHost = observedHosts.length > 1;
  const isMultiStage = effectiveStages.length > 1;

  const hostFilterOptions = useMemo<SelectOption[]>(() => {
    const base: SelectOption[] = [{ value: "__all__", label: "全部节点" }];
    for (const h of observedHosts) {
      base.push({ value: h, label: h });
    }
    return base;
  }, [observedHosts]);

  const matchesStepQuery = (step: PipelineStep): boolean => {
    const summary = summarizeStep(step);
    if (stepFilter === "failed_only" && summary.failed === 0) {
      return false;
    }
    if (stepFilter === "active_only" && summary.overall === "skipped") {
      return false;
    }
    if (hostFilter !== "__all__" && !step.hosts.has(hostFilter)) {
      return false;
    }
    return true;
  };

  const visibleStageGroups = useMemo(() => {
    const targetStages =
      selectedStageName === ALL_STAGES_KEY
        ? effectiveStages
        : effectiveStages.filter((s) => s.rawName === selectedStageName);

    if (targetStages.length === 0 && allSteps.length > 0) {
      return [
        {
          stage: {
            rawName: "默认阶段",
            label: "执行步骤",
            state: "done" as StageVisualState,
            stepCount: allSteps.length,
            totalDurationMs: 0,
          },
          steps: allSteps.filter(matchesStepQuery),
          index: 0,
        },
      ];
    }

    return targetStages
      .map((stage) => {
        const stageIdx = effectiveStages.findIndex((s) => s.rawName === stage.rawName);
        const rawSteps = stepsByPlay.get(stage.rawName) ?? [];
        const filtered = rawSteps.filter(matchesStepQuery);
        return { stage, steps: filtered, index: stageIdx };
      })
      .filter((group) => {
        if (selectedStageName !== ALL_STAGES_KEY) {
          return true;
        }
        if (stepFilter !== "all" || hostFilter !== "__all__") {
          return group.steps.length > 0;
        }
        return group.steps.length > 0 || group.stage.state === "active" || group.stage.state === "failed";
      });
  }, [
    effectiveStages,
    selectedStageName,
    stepsByPlay,
    allSteps,
    stepFilter,
    hostFilter,
  ]);

  const visibleStepKeys = useMemo(
    () => visibleStageGroups.flatMap((g) => g.steps.map((s) => s.key)),
    [visibleStageGroups],
  );

  const canExpandStep = (step: PipelineStep): boolean => {
    const hostList = filterStepHosts(step, hostFilter);
    const hasActiveTransfers = hostList.some(
      (h) => h.state === "running" && taskProgress.has(taskProgressKey(h.host, step.taskName)),
    );
    const hasVisibleOutput = hostList.some(
      (h) => h.stdout.trim().length > 0 || h.stderr.trim().length > 0,
    );
    return hostList.length > 1 || hasVisibleOutput || hasActiveTransfers;
  };

  const expandableStepKeys = useMemo(
    () => visibleStageGroups.flatMap((g) => g.steps.filter(canExpandStep).map((s) => s.key)),
    [visibleStageGroups, hostFilter, taskProgress],
  );

  const firstFailedStepKey = useMemo(() => {
    for (const group of visibleStageGroups) {
      for (const step of group.steps) {
        if (summarizeStep(step).failed > 0) {
          return step.key;
        }
      }
    }
    return null;
  }, [visibleStageGroups]);

  const isStepExpanded = (step: PipelineStep): boolean => {
    if (!canExpandStep(step)) {
      return false;
    }
    const override = stepExpandedOverrides[step.key];
    if (override !== undefined) {
      return override;
    }
    const summary = summarizeStep(step);
    return summary.failed > 0 || (jobActive && summary.running > 0);
  };

  const allVisibleExpanded =
    expandableStepKeys.length > 0 &&
    visibleStageGroups.every((g) =>
      g.steps.every((s) => !canExpandStep(s) || isStepExpanded(s)),
    );

  const handleToggleExpandAll = () => {
    const nextVal = !allVisibleExpanded;
    setStepExpandedOverrides((prev) => {
      const next = { ...prev };
      for (const key of expandableStepKeys) {
        next[key] = nextVal;
      }
      return next;
    });
  };

  const toggleStep = (stepKey: string, currentlyExpanded: boolean) => {
    setStepExpandedOverrides((prev) => ({
      ...prev,
      [stepKey]: !currentlyExpanded,
    }));
  };

  const rawLogEntries = useMemo<RawLogEntry[]>(() => {
    const out: RawLogEntry[] = [];
    let lastTaskStartKey = "";

    for (const f of frames) {
      const ev = f.event;
      if (ev.kind === "task_progress" || ev.kind === "artifact_progress") {
        continue;
      }
      if (ev.kind === "log_line" && hasStructuredTasks && isBoilerplateEngineLog(ev.message)) {
        continue;
      }

      if (hostFilter !== "__all__") {
        if (ev.kind === "task_started" || ev.kind === "task_finished") {
          if (ev.host !== hostFilter) {
            continue;
          }
        } else if (ev.kind === "play_started" && !ev.hosts.includes(hostFilter)) {
          continue;
        }
      }

      if (ev.kind === "play_started") {
        lastTaskStartKey = "";
        if (stepFilter === "failed_only") {
          continue;
        }
        const label = formatPlayName(ev.play_name);
        out.push({
          key: `play:${f.seq}`,
          tsMs: f.ts_ms,
          kind: "play",
          tag: "STAGE",
          tone: "info",
          title: `${label}${ev.hosts.length > 0 ? ` (${ev.hosts.length} 节点)` : ""}`,
        });
        continue;
      }

      if (ev.kind === "task_started") {
        if (
          !showPipeline &&
          (ev.task_name.startsWith("Pull layer-") ||
            ev.task_name.startsWith("Pull config ") ||
            ev.task_name.startsWith("Push Blob ") ||
            ev.task_name.startsWith("Push Manifest "))
        ) {
          continue;
        }
        if (stepFilter === "failed_only") {
          continue;
        }
        const tk = `${ev.play_name}::${ev.task_name}`;
        if (tk === lastTaskStartKey) {
          continue;
        }
        lastTaskStartKey = tk;
        out.push({
          key: `start:${f.seq}`,
          tsMs: f.ts_ms,
          kind: "task_start",
          tag: "TASK",
          tone: "muted",
          title: ev.task_name,
        });
        continue;
      }

      if (ev.kind === "task_finished") {
        if (stepFilter === "failed_only" && !ev.failed) {
          continue;
        }
        if (stepFilter === "active_only" && ev.skipped) {
          continue;
        }
        if (ev.skipped && hostFilter === "__all__") {
          const prev = out[out.length - 1];
          if (prev && prev.kind === "skipped_group" && prev.title === ev.task_name) {
            prev.skipCount = (prev.skipCount ?? 1) + 1;
            continue;
          }
          out.push({
            key: `skip:${f.seq}`,
            tsMs: f.ts_ms,
            kind: "skipped_group",
            tag: "SKIP",
            tone: "muted",
            title: ev.task_name,
            skipCount: 1,
          });
          continue;
        }

        out.push({
          key: `done:${f.seq}`,
          tsMs: f.ts_ms,
          kind: "task_done",
          tag: ev.failed ? "FAIL" : ev.skipped ? "SKIP" : ev.changed ? "CHG" : "OK",
          tone: ev.failed ? "err" : ev.skipped ? "muted" : ev.changed ? "changed" : "ok",
          title: ev.task_name,
          host: ev.host,
          durationMs: ev.duration_ms,
          stdout: ev.stdout.trim(),
          stderr: ev.stderr.trim(),
        });
        continue;
      }

      if (ev.kind === "log_line") {
        if (stepFilter === "failed_only" && ev.level !== "error") {
          continue;
        }
        out.push({
          key: `log:${f.seq}`,
          tsMs: f.ts_ms,
          kind: "log",
          tag: ev.level.toUpperCase().slice(0, 4),
          tone: ev.level === "error" ? "err" : ev.level === "warn" ? "warn" : "muted",
          title: ev.message,
        });
      }
    }

    return out;
  }, [frames, hostFilter, stepFilter, hasStructuredTasks, showPipeline]);

  useEffect(() => {
    if (activeTab !== "pipeline" || !isMultiStage) {
      return undefined;
    }
    const rafId = window.requestAnimationFrame(() => {
      const activeEl = stageSidebarRef.current?.querySelector<HTMLElement>(
        '[data-stage-selected="true"]',
      );
      if (activeEl) {
        activeEl.scrollIntoView({ block: "nearest" });
      }
    });
    return () => window.cancelAnimationFrame(rafId);
  }, [activeTab, isMultiStage, selectedStageName]);

  useEffect(() => {
    if (activeTab !== "pipeline" || !firstFailedStepKey) {
      return undefined;
    }
    const rafId = window.requestAnimationFrame(() => {
      const el = pipelineScrollRef.current?.querySelector<HTMLElement>(
        '[data-step-failed="true"]',
      );
      if (el) {
        el.scrollIntoView({ block: "center" });
      }
    });
    return () => window.cancelAnimationFrame(rafId);
  }, [activeTab, firstFailedStepKey]);

  useEffect(() => {
    if (activeTab !== "pipeline" || !jobActive || !pipelinePinned || firstFailedStepKey) {
      return undefined;
    }
    const rafId = window.requestAnimationFrame(() => {
      const el = pipelineScrollRef.current;
      if (el) {
        el.scrollTop = el.scrollHeight;
      }
    });
    return () => window.cancelAnimationFrame(rafId);
  }, [
    activeTab,
    jobActive,
    pipelinePinned,
    firstFailedStepKey,
    selectedStageName,
    visibleStepKeys.length,
    frames.length,
    taskProgress.size,
  ]);

  const handlePipelineScroll = () => {
    const el = pipelineScrollRef.current;
    if (!el) {
      return;
    }
    setPipelinePinned(el.scrollHeight - el.scrollTop - el.clientHeight < 48);
  };

  const scrollPipelineToBottom = () => {
    const el = pipelineScrollRef.current;
    if (el) {
      el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
    }
    setPipelinePinned(true);
  };

  useEffect(() => {
    if (activeTab !== "logs" || !pinnedToBottom) {
      return undefined;
    }
    const rafId = window.requestAnimationFrame(() => {
      const el = logContainerRef.current;
      if (el) {
        el.scrollTop = el.scrollHeight;
      }
    });
    return () => window.cancelAnimationFrame(rafId);
  }, [activeTab, rawLogEntries.length, pinnedToBottom]);

  const handleLogScroll = () => {
    const el = logContainerRef.current;
    if (!el) {
      return;
    }
    setPinnedToBottom(el.scrollHeight - el.scrollTop - el.clientHeight < 40);
  };

  const scrollToBottom = () => {
    const el = logContainerRef.current;
    if (el) {
      el.scrollTop = el.scrollHeight;
    }
    setPinnedToBottom(true);
  };

  const buildPlainTextLog = (): string =>
    rawLogEntries
      .map((entry) => {
        const ts = formatTimestampMs(entry.tsMs).slice(11);
        if (entry.kind === "skipped_group") {
          return `[${ts}] SKIP [${entry.title}] (${entry.skipCount ?? 1} 节点跳过)`;
        }
        const hostPart = entry.host ? ` @ ${entry.host}` : "";
        const durPart =
          entry.durationMs !== undefined ? ` (${formatDurationMs(entry.durationMs)})` : "";
        const head = `[${ts}] ${entry.tag.padEnd(5)} ${entry.title}${hostPart}${durPart}`;
        const body = [entry.stdout, entry.stderr].filter(Boolean).join("\n");
        return body ? `${head}\n${body}` : head;
      })
      .join("\n");

  const handleCopyLogs = () => {
    void copyTextToClipboard(buildPlainTextLog()).then((ok) =>
      pushToast(ok ? "success" : "error", ok ? "已复制日志" : "复制失败"),
    );
  };

  const handleDownloadLogs = () => {
    const text = buildPlainTextLog();
    if (!text) {
      pushToast("info", "暂无可下载日志");
      return;
    }
    downloadTextFile(`${jobId ?? "rtkk-job"}.log`, `${text}\n`);
  };

  const selectedHostSteps = useMemo(() => {
    if (!selectedHost) {
      return [];
    }
    return allSteps
      .map((step) => {
        const exec = step.hosts.get(selectedHost);
        return exec ? { step, exec } : null;
      })
      .filter((x): x is { step: PipelineStep; exec: HostExecution } => {
        if (!x) {
          return false;
        }
        if (stepFilter === "failed_only" && x.exec.state !== "failed") {
          return false;
        }
        if (stepFilter === "active_only" && x.exec.state === "skipped") {
          return false;
        }
        return true;
      });
  }, [allSteps, selectedHost, stepFilter]);

  useEffect(() => {
    if (activeTab !== "nodes") {
      return undefined;
    }
    const raf = window.requestAnimationFrame(() => {
      const container = nodeStepsRef.current;
      const failedEl = container?.querySelector<HTMLElement>('[data-node-step-failed="true"]');
      if (failedEl) {
        failedEl.scrollIntoView({ block: "center" });
      }
    });
    return () => window.cancelAnimationFrame(raf);
  }, [activeTab, selectedHost, selectedHostSteps.length]);

  const preWrapClass = wrapLines
    ? "whitespace-pre-wrap break-words"
    : "whitespace-pre overflow-x-auto";

  const panelHeightClass = "flex-1 min-h-[380px] max-h-[calc(100vh-190px)]";

  return (
    <section
      className="park-panel flex flex-col overflow-hidden flex-1 min-h-[420px]"
      data-testid="job-log-viewer"
    >
      <div
        className="min-h-10 py-1.5 px-3 border-b flex flex-wrap items-center justify-between gap-2 shrink-0"
        style={{
          backgroundColor: "color-mix(in srgb, var(--surface) 45%, transparent)",
          borderColor: "var(--border-subtle)",
        }}
      >
        <div className="flex flex-wrap items-center gap-1 min-w-0">
          {showPipeline ? (
            <>
              <button
                type="button"
                onClick={() => {
                  setUserPickedTab(true);
                  setActiveTab("pipeline");
                }}
                className="inline-flex items-center gap-1.5 px-2.5 h-7 rounded-md text-xs font-medium whitespace-nowrap shrink-0 cursor-pointer transition-colors"
                style={
                  activeTab === "pipeline"
                    ? { backgroundColor: "var(--xblue-soft)", color: "var(--xblue)" }
                    : { backgroundColor: "transparent", color: "var(--text-muted)" }
                }
              >
                <Layers size={13} />
                <span>步骤流</span>
                {allSteps.length > 0 ? (
                  <span className="font-mono-code text-[11px] tabular-nums opacity-80">
                    {allSteps.length}
                  </span>
                ) : null}
              </button>

              {isMultiHost ? (
                <button
                  type="button"
                  onClick={() => {
                    setUserPickedTab(true);
                    setActiveTab("nodes");
                  }}
                  className="inline-flex items-center gap-1.5 px-2.5 h-7 rounded-md text-xs font-medium whitespace-nowrap shrink-0 cursor-pointer transition-colors"
                  style={
                    activeTab === "nodes"
                      ? { backgroundColor: "var(--xblue-soft)", color: "var(--xblue)" }
                      : { backgroundColor: "transparent", color: "var(--text-muted)" }
                  }
                >
                  <Server size={13} />
                  <span>节点视角</span>
                  <span className="font-mono-code text-[11px] tabular-nums opacity-80">
                    {observedHosts.length}
                  </span>
                </button>
              ) : null}

              {hasTransfers ? (
                <button
                  type="button"
                  onClick={() => {
                    setUserPickedTab(true);
                    setActiveTab("transfers");
                  }}
                  className="inline-flex items-center gap-1.5 px-2.5 h-7 rounded-md text-xs font-medium whitespace-nowrap shrink-0 cursor-pointer transition-colors"
                  style={
                    activeTab === "transfers"
                      ? { backgroundColor: "var(--xblue-soft)", color: "var(--xblue)" }
                      : { backgroundColor: "transparent", color: "var(--text-muted)" }
                  }
                >
                  <ArrowUpDown size={13} />
                  <span>传输清单</span>
                  <span className="font-mono-code text-[11px] tabular-nums opacity-80">
                    {primaryTransfers.length}
                  </span>
                </button>
              ) : null}

              <button
                type="button"
                onClick={() => {
                  setUserPickedTab(true);
                  setActiveTab("logs");
                }}
                className="inline-flex items-center gap-1.5 px-2.5 h-7 rounded-md text-xs font-medium whitespace-nowrap shrink-0 cursor-pointer transition-colors"
                style={
                  activeTab === "logs"
                    ? { backgroundColor: "var(--xblue-soft)", color: "var(--xblue)" }
                    : { backgroundColor: "transparent", color: "var(--text-muted)" }
                }
              >
                <Terminal size={13} />
                <span>原始日志</span>
                <span className="font-mono-code text-[11px] tabular-nums opacity-80">
                  {rawLogEntries.length}
                </span>
              </button>
            </>
          ) : hasTransfers ? (
            <>
              <button
                type="button"
                onClick={() => {
                  setUserPickedTab(true);
                  setActiveTab("transfers");
                }}
                className="inline-flex items-center gap-1.5 px-2.5 h-7 rounded-md text-xs font-medium whitespace-nowrap shrink-0 cursor-pointer transition-colors"
                style={
                  activeTab === "transfers"
                    ? { backgroundColor: "var(--xblue-soft)", color: "var(--xblue)" }
                    : { backgroundColor: "transparent", color: "var(--text-muted)" }
                }
              >
                <ArrowUpDown size={13} />
                <span>传输清单</span>
                <span className="font-mono-code text-[11px] tabular-nums opacity-80">
                  {primaryTransfers.length}
                </span>
              </button>

              <button
                type="button"
                onClick={() => {
                  setUserPickedTab(true);
                  setActiveTab("logs");
                }}
                className="inline-flex items-center gap-1.5 px-2.5 h-7 rounded-md text-xs font-medium whitespace-nowrap shrink-0 cursor-pointer transition-colors"
                style={
                  activeTab === "logs"
                    ? { backgroundColor: "var(--xblue-soft)", color: "var(--xblue)" }
                    : { backgroundColor: "transparent", color: "var(--text-muted)" }
                }
              >
                <Terminal size={13} />
                <span>原始日志</span>
                <span className="font-mono-code text-[11px] tabular-nums opacity-80">
                  {rawLogEntries.length}
                </span>
              </button>
            </>
          ) : (
            <div className="inline-flex items-center gap-1.5 text-xs font-semibold">
              <Terminal size={13} style={{ color: "var(--text-muted)" }} />
              <span>原始日志</span>
              <span
                className="font-mono-code text-[11px] font-normal tabular-nums"
                style={{ color: "var(--text-muted)" }}
              >
                {rawLogEntries.length}
              </span>
            </div>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1.5 min-w-0">
          {isMultiHost && activeTab !== "nodes" && activeTab !== "transfers" ? (
            <div className="w-32">
              <Select
                size="sm"
                ariaLabel="按节点筛选"
                value={hostFilter}
                options={hostFilterOptions}
                onChange={setHostFilter}
              />
            </div>
          ) : null}

          {activeTab !== "transfers" ? (
            <div className="rtkk-segmented" role="group" aria-label="日志筛选">
              {(showPipeline
                ? ([
                    { value: "active_only", label: "有效步骤" },
                    { value: "all", label: "全部" },
                    { value: "failed_only", label: "仅失败" },
                  ] as const)
                : ([
                    { value: "all", label: "全部" },
                    { value: "failed_only", label: "仅失败" },
                  ] as const)
              ).map((opt) => (
                <button
                  key={opt.value}
                  type="button"
                  data-active={stepFilter === opt.value ? "true" : "false"}
                  onClick={() => setStepFilter(opt.value)}
                  className="rtkk-segmented-item"
                >
                  {opt.label}
                </button>
              ))}
            </div>
          ) : null}

          {activeTab === "transfers" ? (
            <>
              {layerTransfers.length > 0 ? (
                <Button
                  variant="ghost"
                  size="sm"
                  icon={
                    showCompletedLayers ? <ChevronUp size={13} /> : <ChevronDown size={13} />
                  }
                  onClick={() => setShowCompletedLayers((prev) => !prev)}
                >
                  层明细 ({layerTransfers.length})
                </Button>
              ) : null}
              {primaryTransfers.length > 0 ? (
                <Button
                  variant="secondary"
                  size="sm"
                  icon={
                    allTransfersExpanded ? (
                      <ChevronsDownUp size={13} />
                    ) : (
                      <ChevronsUpDown size={13} />
                    )
                  }
                  onClick={toggleAllTransfers}
                >
                  {allTransfersExpanded ? "收起" : "展开"}
                </Button>
              ) : null}
            </>
          ) : null}

          {activeTab === "pipeline" && expandableStepKeys.length > 0 ? (
            <Button
              variant="secondary"
              size="sm"
              icon={allVisibleExpanded ? <ChevronsDownUp size={13} /> : <ChevronsUpDown size={13} />}
              onClick={handleToggleExpandAll}
              title={allVisibleExpanded ? "全部收起" : "全部展开"}
            >
              {allVisibleExpanded ? "收起" : "展开"}
            </Button>
          ) : null}

          {activeTab === "logs" ? (
            <>
              <button
                type="button"
                data-testid="job-log-wrap-toggle"
                data-active={wrapLines ? "true" : "false"}
                onClick={() => setWrapLines((prev) => !prev)}
                title="自动换行"
                className="rtkk-chip"
              >
                <WrapText size={13} />
                <span className="hidden sm:inline">换行</span>
              </button>
              <Button
                variant="secondary"
                size="sm"
                icon={<Copy size={12} />}
                onClick={handleCopyLogs}
                title="复制日志"
                aria-label="复制日志"
              >
                复制
              </Button>
              <Button
                variant="secondary"
                size="sm"
                icon={<Download size={12} />}
                onClick={handleDownloadLogs}
                title="下载日志"
                aria-label="下载日志"
              >
                下载
              </Button>
            </>
          ) : null}
        </div>
      </div>

      {activeTab === "pipeline" && showPipeline ? (
        <div
          className={`grid grid-cols-1 ${
            isMultiStage ? "lg:grid-cols-12" : ""
          } min-h-0 ${panelHeightClass}`}
        >
          {isMultiStage ? (
            <aside
              ref={stageSidebarRef}
              aria-label="执行阶段"
              className="lg:col-span-3 border-b lg:border-b-0 lg:border-r overflow-y-auto p-2 space-y-0.5 max-h-52 lg:max-h-none"
              style={{
                borderColor: "var(--border-subtle)",
                backgroundColor: "color-mix(in srgb, var(--surface) 38%, transparent)",
              }}
            >
              <button
                type="button"
                data-stage-selected={selectedStageName === ALL_STAGES_KEY ? "true" : undefined}
                onClick={() => {
                  setUserPickedStage(true);
                  setSelectedStageName(ALL_STAGES_KEY);
                }}
                className="w-full text-left px-2.5 py-1.5 rounded-lg transition-colors cursor-pointer flex items-center justify-between gap-2 text-xs"
                style={
                  selectedStageName === ALL_STAGES_KEY
                    ? {
                        backgroundColor: "var(--xblue-soft)",
                        color: "var(--xblue)",
                        fontWeight: 600,
                      }
                    : {
                        backgroundColor: "transparent",
                        color: "var(--text)",
                      }
                }
              >
                <span className="truncate">全部阶段</span>
                <span className="font-mono-code text-[11px] tabular-nums opacity-75 shrink-0">
                  {sidebarStages.length}
                </span>
              </button>

              {sidebarStages.map((st, idx) => {
                const selected = selectedStageName === st.rawName;
                return (
                  <button
                    key={st.rawName}
                    type="button"
                    data-stage-selected={selected ? "true" : undefined}
                    onClick={() => {
                      setUserPickedStage(true);
                      setSelectedStageName(st.rawName);
                    }}
                    className="w-full text-left px-2.5 py-1.5 rounded-lg transition-colors cursor-pointer flex items-center gap-2"
                    style={
                      selected
                        ? { backgroundColor: "var(--xblue-soft)" }
                        : { backgroundColor: "transparent" }
                    }
                  >
                    <StageStatusIcon state={st.state} />
                    <span
                      className="text-[11px] font-mono-code tabular-nums shrink-0"
                      style={{ color: "var(--text-muted)" }}
                    >
                      {String(idx + 1).padStart(2, "0")}
                    </span>
                    <span
                      className="text-xs truncate flex-1 min-w-0"
                      style={{
                        color:
                          st.state === "failed"
                            ? "var(--status-err-fg)"
                            : selected
                              ? "var(--xblue)"
                              : st.state === "pending" || st.state === "skipped"
                                ? "var(--text-muted)"
                                : "var(--text)",
                        fontWeight: selected ? 600 : 500,
                      }}
                      title={st.label}
                    >
                      {st.label}
                    </span>
                    {st.totalDurationMs > 0 ? (
                      <span
                        className="text-[10px] font-mono-code tabular-nums shrink-0"
                        style={{ color: "var(--text-muted)" }}
                      >
                        {formatDurationMs(st.totalDurationMs)}
                      </span>
                    ) : st.stepCount > 0 ? (
                      <span
                        className="text-[10px] font-mono-code tabular-nums shrink-0"
                        style={{ color: "var(--text-muted)" }}
                      >
                        {st.stepCount} 步
                      </span>
                    ) : null}
                  </button>
                );
              })}

              {stepFilter === "active_only" && skippedStageCount > 0 && sidebarStages.length < effectiveStages.length ? (
                <div
                  className="mt-1.5 pt-1.5 px-2.5 border-t flex items-center justify-between gap-2 text-[11px]"
                  style={{ borderColor: "var(--border-subtle)", color: "var(--text-muted)" }}
                >
                  <span className="truncate">{skippedStageCount} 个未触发阶段</span>
                  <button
                    type="button"
                    onClick={() => setStepFilter("all")}
                    className="shrink-0 font-medium hover:underline cursor-pointer"
                    style={{ color: "var(--xblue)" }}
                  >
                    显示
                  </button>
                </div>
              ) : null}
            </aside>
          ) : null}

          <div
            className={`${isMultiStage ? "lg:col-span-9" : ""} relative min-w-0 min-h-0 flex flex-col`}
          >
            <div
              ref={pipelineScrollRef}
              onScroll={handlePipelineScroll}
              className="flex-1 overflow-y-auto p-3 space-y-3 min-w-0"
            >
            {visibleStageGroups.length === 0 ? (
              <div
                className="py-12 text-center text-xs"
                style={{ color: "var(--text-muted)" }}
              >
                {allSteps.length === 0
                  ? jobActive
                    ? "等待执行…"
                    : "暂无步骤"
                  : "无匹配步骤"}
              </div>
            ) : (
              visibleStageGroups.map(({ stage, steps, index }) => (
                <div key={stage.rawName} className="space-y-1">
                  {isMultiStage && selectedStageName === ALL_STAGES_KEY ? (
                    <div className="flex items-center justify-between gap-2 px-1.5 pt-2 pb-1 text-xs">
                      <div className="flex items-center gap-2 min-w-0">
                        <StageStatusIcon state={stage.state} />
                        <span
                          className="font-mono-code text-[11px] tabular-nums shrink-0"
                          style={{ color: "var(--text-muted)" }}
                        >
                          {String(index + 1).padStart(2, "0")}
                        </span>
                        <span className="font-semibold truncate">{stage.label}</span>
                      </div>
                      <span
                        className="text-[11px] font-mono-code tabular-nums shrink-0"
                        style={{ color: "var(--text-muted)" }}
                      >
                        {steps.length} 步
                        {stage.totalDurationMs > 0
                          ? ` · ${formatDurationMs(stage.totalDurationMs)}`
                          : ""}
                      </span>
                    </div>
                  ) : null}

                  {steps.length === 0 ? (
                    <div
                      className="py-8 text-xs text-center"
                      style={{ color: "var(--text-muted)" }}
                    >
                      {stage.state === "pending"
                        ? "等待执行…"
                        : stage.state === "skipped"
                          ? "已跳过"
                          : "无匹配步骤"}
                    </div>
                  ) : (
                    <div className="space-y-0.5">
                      {steps.map((step) => {
                        const summary = summarizeStep(step);
                        const hostList = filterStepHosts(step, hostFilter);
                        const defaultHost =
                          hostList.find((h) => h.state === "failed")?.host ??
                          hostList.find(
                            (h) => h.stdout.trim().length > 0 || h.stderr.trim().length > 0,
                          )?.host ??
                          hostList[0]?.host;
                        const activeHostKey = selectedStepHost[step.key];
                        const activeHost =
                          hostList.find((h) => h.host === activeHostKey) ??
                          hostList.find((h) => h.host === defaultHost) ??
                          hostList[0] ??
                          null;

                        const activeStepTransfers = hostList
                          .filter((h) => h.state === "running")
                          .map((h) => {
                            const tp = taskProgress.get(taskProgressKey(h.host, step.taskName));
                            return tp
                              ? {
                                  host: h.host,
                                  percent: Math.min(100, Math.max(0, tp.percent)),
                                  detail: tp.detail,
                                }
                              : null;
                          })
                          .filter(
                            (x): x is { host: string; percent: number; detail: string } =>
                              x !== null,
                          );

                        const hasVisibleOutput = hostList.some(
                          (h) => h.stdout.trim().length > 0 || h.stderr.trim().length > 0,
                        );
                        const canExpand =
                          hostList.length > 1 || hasVisibleOutput || activeStepTransfers.length > 0;
                        const expanded = canExpand && isStepExpanded(step);

                        const avgTransferPct =
                          activeStepTransfers.length > 0
                            ? Math.round(
                                activeStepTransfers.reduce((acc, item) => acc + item.percent, 0) /
                                  activeStepTransfers.length,
                              )
                            : null;

                        const activeHostHasOutput = Boolean(
                          activeHost &&
                            (activeHost.stdout.trim().length > 0 ||
                              activeHost.stderr.trim().length > 0),
                        );

                        const rowHeaderInner = (
                          <>
                            <div className="flex items-center gap-1.5 min-w-0 flex-1">
                              {canExpand ? (
                                <span
                                  className="shrink-0 opacity-70"
                                  style={{ color: "var(--text-muted)" }}
                                >
                                  {expanded ? (
                                    <ChevronDown size={13} />
                                  ) : (
                                    <ChevronRight size={13} />
                                  )}
                                </span>
                              ) : (
                                <span className="w-[13px] shrink-0" aria-hidden="true" />
                              )}
                              <StepStatusIcon state={summary.overall} />
                              <span
                                className="text-xs truncate"
                                style={{
                                  color:
                                    summary.failed > 0
                                      ? "var(--status-err-fg)"
                                      : summary.overall === "skipped"
                                        ? "var(--text-muted)"
                                        : "var(--text)",
                                  fontWeight:
                                    summary.failed > 0 || summary.overall === "changed" ? 600 : 500,
                                }}
                                title={step.taskName}
                              >
                                {step.taskName}
                              </span>
                            </div>

                            <div
                              className="flex items-center gap-2 shrink-0 text-[11px] font-mono-code tabular-nums"
                              style={{ color: "var(--text-muted)" }}
                            >
                              {avgTransferPct !== null ? (
                                <div className="hidden sm:flex items-center gap-1.5">
                                  <div
                                    className="w-16 h-1.5 rounded-full overflow-hidden"
                                    style={{ backgroundColor: "var(--surface-2)" }}
                                  >
                                    <div
                                      className="h-full transition-[width] duration-200"
                                      style={{
                                        width: `${avgTransferPct}%`,
                                        backgroundColor: "var(--accent)",
                                      }}
                                    />
                                  </div>
                                  <span style={{ color: "var(--xblue)" }}>
                                    {avgTransferPct}%
                                  </span>
                                </div>
                              ) : null}
                              {summary.hasOutput ? (
                                <span
                                  className="hidden sm:inline px-1.5 py-0.5 rounded text-[10px]"
                                  style={{
                                    backgroundColor: "var(--muted)",
                                    color: "var(--text-muted)",
                                  }}
                                >
                                  输出
                                </span>
                              ) : null}
                              <span
                                style={{
                                  color:
                                    summary.failed > 0
                                      ? "var(--status-err-fg)"
                                      : summary.overall === "changed"
                                        ? "var(--status-warn-fg)"
                                        : summary.overall === "ok"
                                          ? "var(--status-ok-fg)"
                                          : "var(--text-muted)",
                                }}
                              >
                                {summary.text}
                              </span>
                              <span className="w-12 text-right">
                                {summary.maxDurationMs > 0
                                  ? formatDurationMs(summary.maxDurationMs)
                                  : "—"}
                              </span>
                            </div>
                          </>
                        );

                        return (
                          <div
                            key={step.key}
                            data-step-row={step.taskName}
                            data-step-failed={summary.failed > 0 ? "true" : undefined}
                            className="rounded-lg overflow-hidden"
                            style={
                              expanded
                                ? {
                                    backgroundColor:
                                      "color-mix(in srgb, var(--surface) 58%, transparent)",
                                  }
                                : undefined
                            }
                          >
                            {canExpand ? (
                              <button
                                type="button"
                                aria-expanded={expanded}
                                onClick={() => toggleStep(step.key, expanded)}
                                className="w-full px-2.5 py-1.5 flex items-center justify-between gap-2 text-left cursor-pointer hover:bg-[color-mix(in_srgb,var(--muted)_65%,transparent)] transition-colors"
                                style={
                                  summary.failed > 0
                                    ? { backgroundColor: "var(--status-err-bg)" }
                                    : undefined
                                }
                              >
                                {rowHeaderInner}
                              </button>
                            ) : (
                              <div
                                className="w-full px-2.5 py-1.5 flex items-center justify-between gap-2 text-left"
                                style={
                                  summary.failed > 0
                                    ? { backgroundColor: "var(--status-err-bg)" }
                                    : undefined
                                }
                              >
                                {rowHeaderInner}
                              </div>
                            )}

                            {expanded ? (
                              <div className="px-3 pb-2.5 pt-1.5 space-y-2">
                                {hostList.length > 1 ? (
                                  <div className="flex flex-wrap items-center gap-1">
                                    {hostList.map((h) => {
                                      const isSelected = activeHost?.host === h.host;
                                      const hasHostOut =
                                        h.stdout.trim().length > 0 || h.stderr.trim().length > 0;
                                      const hostProg =
                                        h.state === "running"
                                          ? taskProgress.get(taskProgressKey(h.host, step.taskName))
                                          : undefined;
                                      return (
                                        <button
                                          key={h.host}
                                          type="button"
                                          onClick={() =>
                                            setSelectedStepHost((prev) => ({
                                              ...prev,
                                              [step.key]: h.host,
                                            }))
                                          }
                                          className="inline-flex items-center gap-1 px-2 py-0.5 rounded text-[11px] font-mono-code tabular-nums cursor-pointer transition-colors"
                                          style={hostChipStyle(h.state, isSelected)}
                                        >
                                          <span className={isSelected ? "font-semibold" : ""}>
                                            {h.host}
                                          </span>
                                          {hostProg ? (
                                            <span className="opacity-85">
                                              {Math.min(100, Math.max(0, hostProg.percent))}%
                                            </span>
                                          ) : h.durationMs !== undefined && h.durationMs > 0 ? (
                                            <span className="opacity-75">
                                              {formatDurationMs(h.durationMs)}
                                            </span>
                                          ) : null}
                                          {hasHostOut ? (
                                            <span aria-hidden="true" className="opacity-75">
                                              •
                                            </span>
                                          ) : null}
                                        </button>
                                      );
                                    })}
                                  </div>
                                ) : null}

                                {activeStepTransfers.length > 0 ? (
                                  <div
                                    className="rounded-md overflow-hidden"
                                    data-testid="step-transfer-list"
                                    style={{
                                      backgroundColor:
                                        "color-mix(in srgb, var(--bg) 55%, transparent)",
                                    }}
                                  >
                                    <div className="px-2.5 pt-1.5 pb-1 flex items-center justify-between gap-2 text-[11px]">
                                      <span className="font-medium" style={{ color: "var(--text)" }}>
                                        节点传输
                                      </span>
                                      <span
                                        className="font-mono-code tabular-nums"
                                        style={{ color: "var(--xblue)" }}
                                      >
                                        {activeStepTransfers.length} 节点 · {avgTransferPct ?? 0}%
                                      </span>
                                    </div>
                                    <div className="max-h-48 overflow-y-auto px-2.5 pb-1.5 space-y-1">
                                      {activeStepTransfers.map((tr) => (
                                        <div
                                          key={tr.host}
                                          className="py-1 flex items-center gap-2.5 text-[11px] font-mono-code tabular-nums"
                                        >
                                          <span
                                            className="w-24 sm:w-28 truncate shrink-0 font-medium"
                                            style={{ color: "var(--text)" }}
                                            title={tr.host}
                                          >
                                            {tr.host}
                                          </span>
                                          <div
                                            className="flex-1 h-1.5 rounded-full overflow-hidden min-w-[60px]"
                                            style={{ backgroundColor: "var(--surface-2)" }}
                                          >
                                            <div
                                              className="h-full transition-[width] duration-200"
                                              style={{
                                                width: `${tr.percent}%`,
                                                backgroundColor: "var(--accent)",
                                              }}
                                            />
                                          </div>
                                          {tr.detail ? (
                                            <span
                                              className="hidden md:inline max-w-[200px] truncate shrink-0"
                                              style={{ color: "var(--text-muted)" }}
                                              title={tr.detail}
                                            >
                                              {tr.detail}
                                            </span>
                                          ) : null}
                                          <span
                                            className="w-9 text-right shrink-0"
                                            style={{ color: "var(--xblue)" }}
                                          >
                                            {tr.percent}%
                                          </span>
                                        </div>
                                      ))}
                                    </div>
                                  </div>
                                ) : null}

                                {activeHost && activeHostHasOutput ? (
                                  <div className="space-y-1.5">
                                    <div
                                      className="flex flex-wrap items-center justify-between gap-2 text-[11px] font-mono-code tabular-nums"
                                      style={{ color: "var(--text-muted)" }}
                                    >
                                      <div className="flex flex-wrap items-center gap-2">
                                        <span className="font-medium" style={{ color: "var(--text)" }}>
                                          {activeHost.host}
                                        </span>
                                        <span>· {hostStateLabel(activeHost.state)}</span>
                                        {activeHost.durationMs !== undefined ? (
                                          <span>· {formatDurationMs(activeHost.durationMs)}</span>
                                        ) : null}
                                        {activeHost.finishedTsMs ? (
                                          <span>
                                            · {formatTimestampMs(activeHost.finishedTsMs).slice(11)}
                                          </span>
                                        ) : null}
                                      </div>
                                      <button
                                        type="button"
                                        onClick={() =>
                                          void copyTextToClipboard(
                                            [activeHost.stdout.trim(), activeHost.stderr.trim()]
                                              .filter(Boolean)
                                              .join("\n"),
                                          ).then((ok) =>
                                            pushToast(
                                              ok ? "success" : "error",
                                              ok ? "已复制输出" : "复制失败",
                                            ),
                                          )
                                        }
                                        className="inline-flex items-center gap-1 hover:underline cursor-pointer"
                                        style={{ color: "var(--xblue)" }}
                                      >
                                        <Copy size={11} />
                                        <span>复制输出</span>
                                      </button>
                                    </div>

                                    {activeHost.stdout.trim().length > 0 ? (
                                      <pre
                                        className={`m-0 px-2.5 py-2 rounded-md text-[11.5px] leading-[1.45] font-mono-code max-h-80 overflow-y-auto ${preWrapClass}`}
                                        style={{
                                          backgroundColor:
                                            "color-mix(in srgb, var(--bg) 72%, transparent)",
                                          color: "var(--text)",
                                        }}
                                      >
                                        {activeHost.stdout.trim()}
                                      </pre>
                                    ) : null}

                                    {activeHost.stderr.trim().length > 0 ? (
                                      <pre
                                        className={`m-0 px-2.5 py-2 rounded-md text-[11.5px] leading-[1.45] font-mono-code max-h-80 overflow-y-auto ${preWrapClass}`}
                                        style={{
                                          backgroundColor: "var(--status-err-bg)",
                                          color: "var(--status-err-fg)",
                                        }}
                                      >
                                        {activeHost.stderr.trim()}
                                      </pre>
                                    ) : null}
                                  </div>
                                ) : null}
                              </div>
                            ) : null}
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              ))
            )}
            </div>

            {!pipelinePinned && visibleStepKeys.length > 0 ? (
              <button
                type="button"
                onClick={scrollPipelineToBottom}
                className="absolute bottom-3 right-4 inline-flex items-center gap-1 px-2.5 h-7 rounded-full text-xs font-medium shadow-md cursor-pointer"
                style={{
                  backgroundColor: "var(--accent)",
                  color: "var(--accent-fg)",
                }}
              >
                <ArrowDown size={12} />
                <span>最新进度</span>
              </button>
            ) : null}
          </div>
        </div>
      ) : activeTab === "nodes" && showPipeline ? (
        <div className={`grid grid-cols-1 lg:grid-cols-12 min-h-0 ${panelHeightClass}`}>
          <aside
            aria-label="节点列表"
            className="lg:col-span-3 border-b lg:border-b-0 lg:border-r overflow-y-auto p-2 space-y-0.5 max-h-52 lg:max-h-none"
            style={{
              borderColor: "var(--border-subtle)",
              backgroundColor: "color-mix(in srgb, var(--surface) 38%, transparent)",
            }}
          >
            {hostSummaries.map((hs) => {
              const selected = hs.host === selectedHost;
              return (
                <button
                  key={hs.host}
                  type="button"
                  onClick={() => setSelectedHost(hs.host)}
                  className="w-full text-left px-2.5 py-1.5 rounded-lg transition-colors cursor-pointer flex items-center justify-between gap-2"
                  style={
                    selected
                      ? { backgroundColor: "var(--xblue-soft)" }
                      : { backgroundColor: "transparent" }
                  }
                >
                  <div className="flex items-center gap-2 min-w-0">
                    <StepStatusIcon state={hs.overall} />
                    <span
                      className="text-xs font-mono-code truncate"
                      style={{
                        color: hs.failed > 0 ? "var(--status-err-fg)" : "var(--text)",
                        fontWeight: selected ? 600 : 500,
                      }}
                    >
                      {hs.host}
                    </span>
                  </div>
                  <span
                    className="text-[11px] font-mono-code tabular-nums shrink-0"
                    style={{
                      color: hs.failed > 0 ? "var(--status-err-fg)" : "var(--text-muted)",
                    }}
                  >
                    {hs.failed > 0 ? `${hs.failed} 失败` : `${hs.done}/${hs.total}`}
                  </span>
                </button>
              );
            })}
          </aside>

          <div
            ref={nodeStepsRef}
            className="lg:col-span-9 overflow-y-auto p-3 space-y-1.5 min-w-0"
          >
            {selectedHostSteps.length === 0 ? (
              <div className="py-12 text-center text-xs" style={{ color: "var(--text-muted)" }}>
                无匹配步骤
              </div>
            ) : (
              <div className="space-y-0.5">
                {selectedHostSteps.map(({ step, exec }) => {
                  const rowKey = `${selectedHost ?? ""}::${step.key}`;
                  const hasOut = exec.stdout.trim().length > 0 || exec.stderr.trim().length > 0;
                  const expanded = hasOut && (nodeStepExpanded[rowKey] ?? exec.state === "failed");
                  const rowHeaderInner = (
                    <>
                      <div className="flex items-center gap-1.5 min-w-0 flex-1">
                        {hasOut ? (
                          <span
                            className="shrink-0 opacity-70"
                            style={{ color: "var(--text-muted)" }}
                          >
                            {expanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
                          </span>
                        ) : (
                          <span className="w-[13px] shrink-0" aria-hidden="true" />
                        )}
                        <StepStatusIcon state={exec.state} />
                        <span
                          className="text-xs truncate"
                          style={{
                            color:
                              exec.state === "failed"
                                ? "var(--status-err-fg)"
                                : exec.state === "skipped"
                                  ? "var(--text-muted)"
                                  : "var(--text)",
                            fontWeight: exec.state === "failed" ? 600 : 500,
                          }}
                        >
                          {step.taskName}
                        </span>
                        <span
                          className="hidden md:inline text-[11px] truncate shrink-0 max-w-[160px]"
                          style={{ color: "var(--text-muted)" }}
                        >
                          · {formatPlayName(step.playName)}
                        </span>
                      </div>
                      <div
                        className="flex items-center gap-2 shrink-0 text-[11px] font-mono-code tabular-nums"
                        style={{ color: "var(--text-muted)" }}
                      >
                        {hasOut ? (
                          <span
                            className="hidden sm:inline px-1.5 py-0.5 rounded text-[10px]"
                            style={{ backgroundColor: "var(--muted)" }}
                          >
                            输出
                          </span>
                        ) : null}
                        <span>{hostStateLabel(exec.state)}</span>
                        {exec.durationMs !== undefined && exec.durationMs > 0 ? (
                          <span className="w-12 text-right">
                            {formatDurationMs(exec.durationMs)}
                          </span>
                        ) : null}
                      </div>
                    </>
                  );

                  return (
                    <div
                      key={rowKey}
                      data-node-step-failed={exec.state === "failed" ? "true" : undefined}
                      className="rounded-lg overflow-hidden"
                      style={
                        expanded
                          ? {
                              backgroundColor:
                                "color-mix(in srgb, var(--surface) 58%, transparent)",
                            }
                          : undefined
                      }
                    >
                      {hasOut ? (
                        <button
                          type="button"
                          aria-expanded={expanded}
                          onClick={() =>
                            setNodeStepExpanded((prev) => ({ ...prev, [rowKey]: !expanded }))
                          }
                          className="w-full px-2.5 py-1.5 flex items-center justify-between gap-2 text-left cursor-pointer hover:bg-[color-mix(in_srgb,var(--muted)_65%,transparent)] transition-colors"
                          style={
                            exec.state === "failed"
                              ? { backgroundColor: "var(--status-err-bg)" }
                              : undefined
                          }
                        >
                          {rowHeaderInner}
                        </button>
                      ) : (
                        <div
                          className="w-full px-2.5 py-1.5 flex items-center justify-between gap-2 text-left"
                          style={
                            exec.state === "failed"
                              ? { backgroundColor: "var(--status-err-bg)" }
                              : undefined
                          }
                        >
                          {rowHeaderInner}
                        </div>
                      )}

                      {expanded ? (
                        <div className="px-3 pb-2.5 pt-1.5 space-y-1.5">
                          {exec.stdout.trim().length > 0 ? (
                            <pre
                              className={`m-0 px-2.5 py-2 rounded-md text-[11.5px] leading-[1.45] font-mono-code max-h-72 overflow-y-auto ${preWrapClass}`}
                              style={{
                                backgroundColor:
                                  "color-mix(in srgb, var(--bg) 72%, transparent)",
                                color: "var(--text)",
                              }}
                            >
                              {exec.stdout.trim()}
                            </pre>
                          ) : null}
                          {exec.stderr.trim().length > 0 ? (
                            <pre
                              className={`m-0 px-2.5 py-2 rounded-md text-[11.5px] leading-[1.45] font-mono-code max-h-72 overflow-y-auto ${preWrapClass}`}
                              style={{
                                backgroundColor: "var(--status-err-bg)",
                                color: "var(--status-err-fg)",
                              }}
                            >
                              {exec.stderr.trim()}
                            </pre>
                          ) : null}
                        </div>
                      ) : null}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </div>
      ) : activeTab === "transfers" && hasTransfers ? (
        <div
          className={`flex flex-col min-h-0 ${panelHeightClass}`}
          data-testid="job-transfer-progress"
        >
          <div
            className="px-3 py-1.5 border-b flex flex-wrap items-center justify-between gap-2 text-[11px] font-mono-code tabular-nums shrink-0"
            style={{
              backgroundColor: "color-mix(in srgb, var(--surface) 38%, transparent)",
              borderColor: "var(--border-subtle)",
              color: "var(--text-muted)",
            }}
          >
            <span>
              共 {primaryTransfers.length} 项
              {(transfers?.activeCount ?? 0) > 0 ? ` · 进行中 ${transfers?.activeCount}` : ""}
              {(transfers?.completedCount ?? 0) > 0 ? ` · 已完成 ${transfers?.completedCount}` : ""}
              {(transfers?.skippedCount ?? 0) > 0 ? ` · 缓存命中 ${transfers?.skippedCount}` : ""}
            </span>
          </div>

          <div className="flex-1 overflow-y-auto p-2 space-y-1 min-h-0">
            {primaryTransfers.length > 0 ? (
              primaryTransfers.map((item) => {
                const expanded = Boolean(expandedTransfers[item.key]);
                return (
                  <div
                    key={item.key}
                    data-transfer-row={item.label}
                    className="rounded-lg overflow-hidden"
                    style={
                      expanded
                        ? {
                            backgroundColor:
                              "color-mix(in srgb, var(--surface) 58%, transparent)",
                          }
                        : undefined
                    }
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
                          className="text-xs font-mono-code font-medium truncate shrink-0 max-w-[200px] sm:max-w-[280px]"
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
                      <div className="px-3.5 pb-2.5 pt-1.5 space-y-2">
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
                            className="m-0 px-2.5 py-2 rounded-md text-[11px] leading-[1.45] font-mono-code whitespace-pre overflow-x-auto max-h-48 overflow-y-auto"
                            style={{
                              backgroundColor:
                                "color-mix(in srgb, var(--bg) 72%, transparent)",
                              color: "var(--text)",
                            }}
                          >
                            {item.logs
                              .map((l) => `[${formatTimestampMs(l.tsMs).slice(11)}] ${l.message}`)
                              .join("\n")}
                          </pre>
                        ) : null}
                      </div>
                    ) : null}
                  </div>
                );
              })
            ) : (
              <div className="py-10 text-center text-xs" style={{ color: "var(--text-muted)" }}>
                暂无传输记录
              </div>
            )}
          </div>

          {showCompletedLayers && layerTransfers.length > 0 ? (
            <div
              className="max-h-48 overflow-y-auto border-t divide-y text-[11px] font-mono-code tabular-nums shrink-0"
              style={{
                borderColor: "var(--border-subtle)",
                backgroundColor: "var(--surface)",
              }}
            >
              {layerTransfers.map((layer) => (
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
        </div>
      ) : (
        <div className={`relative flex flex-col min-h-0 ${panelHeightClass}`}>
          <div
            ref={logContainerRef}
            onScroll={handleLogScroll}
            data-testid="job-raw-log-stream"
            className="flex-1 overflow-auto px-3 py-2 font-mono-code text-[11.5px] leading-[1.5]"
          >
            {rawLogEntries.length === 0 ? (
              <div className="py-12 text-center text-xs" style={{ color: "var(--text-muted)" }}>
                {frames.length === 0 ? "等待日志…" : "无匹配日志"}
              </div>
            ) : (
              rawLogEntries.map((entry) => {
                const ts = formatTimestampMs(entry.tsMs).slice(11);
                const body = [entry.stdout, entry.stderr].filter(Boolean).join("\n");
                const lineCount = body ? body.split("\n").length : 0;
                const needsToggle = lineCount > 2;
                const expanded =
                  rawExpanded[entry.key] ?? (entry.tone === "err" || !needsToggle);
                const tagColor =
                  entry.tone === "err"
                    ? "var(--status-err-fg)"
                    : entry.tone === "changed" || entry.tone === "warn"
                      ? "var(--status-warn-fg)"
                      : entry.tone === "ok"
                        ? "var(--status-ok-fg)"
                        : entry.tone === "info"
                          ? "var(--xblue)"
                          : "var(--text-muted)";

                return (
                  <div
                    key={entry.key}
                    className={`py-0.5 ${
                      entry.kind === "play" ? "mt-2 pt-1.5 border-t" : ""
                    }`}
                    style={
                      entry.kind === "play" ? { borderColor: "var(--border-subtle)" } : undefined
                    }
                  >
                    <div
                      className={`flex items-baseline gap-2 ${
                        wrapLines ? "flex-wrap" : "whitespace-pre"
                      }`}
                    >
                      <span
                        className="tabular-nums shrink-0 opacity-60 select-none"
                        style={{ color: "var(--text-muted)" }}
                      >
                        {ts}
                      </span>
                      <span
                        className="shrink-0 font-semibold w-11 inline-block"
                        style={{ color: tagColor }}
                      >
                        {entry.tag}
                      </span>
                      <span
                        className={entry.kind === "play" ? "font-semibold" : ""}
                        style={{
                          color:
                            entry.tone === "err"
                              ? "var(--status-err-fg)"
                              : entry.tone === "muted"
                                ? "var(--text-muted)"
                                : "var(--text)",
                        }}
                      >
                        {entry.title}
                        {entry.kind === "skipped_group"
                          ? ` (${entry.skipCount ?? 1} 节点跳过)`
                          : ""}
                        {entry.host ? ` @ ${entry.host}` : ""}
                        {entry.durationMs !== undefined && entry.durationMs > 0
                          ? ` (${formatDurationMs(entry.durationMs)})`
                          : ""}
                      </span>
                      {needsToggle ? (
                        <button
                          type="button"
                          onClick={() =>
                            setRawExpanded((prev) => ({ ...prev, [entry.key]: !expanded }))
                          }
                          className="text-[11px] hover:underline cursor-pointer shrink-0 ml-1"
                          style={{ color: "var(--xblue)" }}
                        >
                          {expanded ? "收起输出" : `展开 ${lineCount} 行`}
                        </button>
                      ) : null}
                    </div>
                    {body && expanded ? (
                      <pre
                        className={`m-0 mt-1 ml-[74px] px-2.5 py-1.5 rounded-md text-[11px] leading-[1.45] ${preWrapClass}`}
                        style={{
                          backgroundColor:
                            entry.tone === "err"
                              ? "var(--status-err-bg)"
                              : "color-mix(in srgb, var(--bg) 72%, transparent)",
                          color: entry.tone === "err" ? "var(--status-err-fg)" : "var(--text)",
                        }}
                      >
                        {body}
                      </pre>
                    ) : null}
                  </div>
                );
              })
            )}
          </div>

          {!pinnedToBottom && rawLogEntries.length > 0 ? (
            <button
              type="button"
              onClick={scrollToBottom}
              className="absolute bottom-3 right-4 inline-flex items-center gap-1 px-2.5 h-7 rounded-full text-xs font-medium shadow-md cursor-pointer"
              style={{
                backgroundColor: "var(--accent)",
                color: "var(--accent-fg)",
              }}
            >
              <ArrowDown size={12} />
              <span>回到底部</span>
            </button>
          ) : null}
        </div>
      )}
    </section>
  );
}
