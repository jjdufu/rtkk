import { useEffect, useRef, useState } from "react";
import { isTerminalJobStatus, type JobStatus } from "./api/enums";
import type { SseExecutionFrame, SseJobStateFrame } from "./api/jobs";

export interface LiveTaskProgress {
  host: string;
  taskName: string;
  percent: number;
  detail: string;
  updatedAtMs: number;
}

export interface LiveArtifactProgress {
  item: string;
  phase: string;
  bytesDone: number;
  bytesTotal: number | null;
  updatedAtMs: number;
}

export interface JobStreamState {
  frames: SseExecutionFrame[];
  taskProgress: ReadonlyMap<string, LiveTaskProgress>;
  artifactProgress: ReadonlyMap<string, LiveArtifactProgress>;
  jobStatus: JobStatus | null;
  jobError: string | null;
  connected: boolean;
  lastSeq: number;
}

const MAX_RETAINED_FRAMES = 4000;
const FLUSH_INTERVAL_MS = 80;

export function taskProgressKey(host: string, taskName: string): string {
  return `${host}::${taskName}`;
}

export function useJobEventsSse(jobId: string | null): JobStreamState {
  const [frames, setFrames] = useState<SseExecutionFrame[]>([]);
  const [taskProgress, setTaskProgress] = useState<ReadonlyMap<string, LiveTaskProgress>>(
    () => new Map(),
  );
  const [artifactProgress, setArtifactProgress] = useState<
    ReadonlyMap<string, LiveArtifactProgress>
  >(() => new Map());
  const [jobStatus, setJobStatus] = useState<JobStatus | null>(null);
  const [jobError, setJobError] = useState<string | null>(null);
  const [connected, setConnected] = useState(false);
  const [lastSeq, setLastSeq] = useState(0);
  const seqRef = useRef(0);

  useEffect(() => {
    setFrames([]);
    setTaskProgress(new Map());
    setArtifactProgress(new Map());
    setJobStatus(null);
    setJobError(null);
    setConnected(false);
    setLastSeq(0);
    seqRef.current = 0;

    if (!jobId) {
      return undefined;
    }

    let disposed = false;
    let source: EventSource | null = null;
    let reconnectTimer: number | null = null;
    let flushTimer: number | null = null;
    let reachedTerminal = false;

    let pendingFrames: SseExecutionFrame[] = [];
    let pendingTaskUpdates = new Map<string, LiveTaskProgress>();
    let pendingTaskClears = new Set<string>();
    let pendingArtifactUpdates = new Map<string, LiveArtifactProgress>();
    let pendingSeq = 0;

    const flush = () => {
      if (flushTimer !== null) {
        window.clearTimeout(flushTimer);
        flushTimer = null;
      }
      if (disposed) {
        return;
      }
      if (pendingSeq > 0) {
        setLastSeq(pendingSeq);
        pendingSeq = 0;
      }
      if (pendingFrames.length > 0) {
        const batch = pendingFrames;
        pendingFrames = [];
        setFrames((prev) => {
          const combined = prev.length === 0 ? batch : prev.concat(batch);
          return combined.length > MAX_RETAINED_FRAMES
            ? combined.slice(combined.length - MAX_RETAINED_FRAMES)
            : combined;
        });
      }
      if (pendingTaskUpdates.size > 0 || pendingTaskClears.size > 0) {
        const updates = pendingTaskUpdates;
        const clears = pendingTaskClears;
        pendingTaskUpdates = new Map();
        pendingTaskClears = new Set();
        setTaskProgress((prev) => {
          const next = new Map(prev);
          for (const key of clears) {
            next.delete(key);
          }
          for (const [key, val] of updates) {
            next.set(key, val);
          }
          return next;
        });
      }
      if (pendingArtifactUpdates.size > 0) {
        const updates = pendingArtifactUpdates;
        pendingArtifactUpdates = new Map();
        setArtifactProgress((prev) => {
          const next = new Map(prev);
          for (const [key, val] of updates) {
            next.set(key, val);
          }
          return next;
        });
      }
    };

    const scheduleFlush = () => {
      if (flushTimer === null && !disposed) {
        flushTimer = window.setTimeout(flush, FLUSH_INTERVAL_MS);
      }
    };

    const connect = () => {
      if (disposed || reachedTerminal) {
        return;
      }
      const url = `/api/v1/jobs/${encodeURIComponent(jobId)}/events?after_seq=${seqRef.current}`;
      const es = new EventSource(url, { withCredentials: true });
      source = es;

      es.onopen = () => {
        if (!disposed) {
          setConnected(true);
        }
      };

      es.addEventListener("execution", (evt: MessageEvent) => {
        if (disposed || typeof evt.data !== "string") {
          return;
        }
        try {
          const parsed = JSON.parse(evt.data) as SseExecutionFrame;
          if (typeof parsed.seq !== "number" || parsed.seq <= seqRef.current) {
            return;
          }
          seqRef.current = parsed.seq;
          pendingSeq = parsed.seq;
          const ev = parsed.event;
          if (ev.kind === "task_progress") {
            const key = taskProgressKey(ev.host, ev.task_name);
            pendingTaskClears.delete(key);
            pendingTaskUpdates.set(key, {
              host: ev.host,
              taskName: ev.task_name,
              percent: ev.percent,
              detail: ev.detail,
              updatedAtMs: parsed.ts_ms,
            });
          } else if (ev.kind === "artifact_progress") {
            pendingArtifactUpdates.set(ev.item, {
              item: ev.item,
              phase: ev.phase,
              bytesDone: ev.bytes_done,
              bytesTotal: ev.bytes_total,
              updatedAtMs: parsed.ts_ms,
            });
          } else {
            if (ev.kind === "task_finished") {
              const key = taskProgressKey(ev.host, ev.task_name);
              pendingTaskUpdates.delete(key);
              pendingTaskClears.add(key);
            }
            pendingFrames.push(parsed);
          }
          scheduleFlush();
        } catch {
          /* ignore malformed frame */
        }
      });

      es.addEventListener("job_state", (evt: MessageEvent) => {
        if (disposed || typeof evt.data !== "string") {
          return;
        }
        try {
          const parsed = JSON.parse(evt.data) as SseJobStateFrame;
          if (typeof parsed.seq === "number" && parsed.seq > seqRef.current) {
            seqRef.current = parsed.seq;
            pendingSeq = parsed.seq;
          }
          if (parsed.status) {
            flush();
            setJobStatus(parsed.status);
            if (parsed.error !== undefined) {
              setJobError(parsed.error ?? null);
            }
            if (isTerminalJobStatus(parsed.status)) {
              reachedTerminal = true;
              setConnected(false);
              es.close();
            }
          }
        } catch {
          /* ignore malformed frame */
        }
      });

      es.onerror = () => {
        if (disposed || reachedTerminal) {
          return;
        }
        flush();
        setConnected(false);
        es.close();
        reconnectTimer = window.setTimeout(() => {
          connect();
        }, 1200);
      };
    };

    connect();

    return () => {
      disposed = true;
      if (flushTimer !== null) {
        window.clearTimeout(flushTimer);
      }
      if (reconnectTimer !== null) {
        window.clearTimeout(reconnectTimer);
      }
      if (source) {
        source.close();
      }
    };
  }, [jobId]);

  return {
    frames,
    taskProgress,
    artifactProgress,
    jobStatus,
    jobError,
    connected,
    lastSeq,
  };
}
