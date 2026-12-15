import { AlertTriangle, ArrowDown, Copy, ListChecks, Terminal } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import type { FailedTaskLogItem, SseExecutionFrame } from "../lib/api/jobs";
import { copyTextToClipboard } from "../lib/clipboard";
import { formatBytes, formatDurationMs, formatTimestampMs } from "../lib/format";
import { Button } from "./primitives/Button";
import { Select, type SelectOption } from "./primitives/Select";
import { useToast } from "./primitives/Toast";

interface TaskMatrixCell {
  host: string;
  state: "running" | "ok" | "changed" | "failed" | "skipped";
  durationMs?: number;
  percent?: number;
}

interface TaskMatrixRow {
  playName: string;
  taskName: string;
  hosts: Map<string, TaskMatrixCell>;
}

export interface JobLogViewerProps {
  frames: readonly SseExecutionFrame[];
  failedTasksFallback?: readonly FailedTaskLogItem[];
  showMatrix?: boolean;
  heightClass?: string;
}

export function JobLogViewer({
  frames,
  failedTasksFallback = [],
  showMatrix = true,
  heightClass = "max-h-[620px]",
}: JobLogViewerProps) {
  const { pushToast } = useToast();
  const [hostFilter, setHostFilter] = useState("__all__");
  const [pinnedToBottom, setPinnedToBottom] = useState(true);
  const logContainerRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (pinnedToBottom && logContainerRef.current) {
      const el = logContainerRef.current;
      el.scrollTop = el.scrollHeight;
    }
  }, [frames.length, pinnedToBottom]);

  const { matrixRows, observedHosts, streamFailedTasks } = useMemo(() => {
    const rows: TaskMatrixRow[] = [];
    const rowIndex = new Map<string, TaskMatrixRow>();
    const hostsSet = new Set<string>();
    const liveFailed: FailedTaskLogItem[] = [];
    let currentPlay = "默认阶段";

    const ensureRow = (playName: string, taskName: string): TaskMatrixRow => {
      const key = `${playName}::${taskName}`;
      const existing = rowIndex.get(key);
      if (existing) {
        return existing;
      }
      const created: TaskMatrixRow = {
        playName,
        taskName,
        hosts: new Map(),
      };
      rowIndex.set(key, created);
      rows.push(created);
      return created;
    };

    for (const frame of frames) {
      const ev = frame.event;
      if (ev.kind === "play_started") {
        currentPlay = ev.play_name;
        for (const h of ev.hosts) {
          hostsSet.add(h);
        }
      } else if (ev.kind === "task_started") {
        currentPlay = ev.play_name || currentPlay;
        hostsSet.add(ev.host);
        const r = ensureRow(currentPlay, ev.task_name);
        r.hosts.set(ev.host, { host: ev.host, state: "running" });
      } else if (ev.kind === "task_progress") {
        hostsSet.add(ev.host);
        const r = ensureRow(currentPlay, ev.task_name);
        r.hosts.set(ev.host, {
          host: ev.host,
          state: "running",
          percent: ev.percent,
        });
      } else if (ev.kind === "task_finished") {
        hostsSet.add(ev.host);
        const r = ensureRow(currentPlay, ev.task_name);
        if (ev.failed) {
          r.hosts.set(ev.host, { host: ev.host, state: "failed", durationMs: ev.duration_ms });
          liveFailed.push({
            seq: frame.seq,
            host: ev.host,
            task_name: ev.task_name,
            stdout: ev.stdout,
            stderr: ev.stderr,
          });
        } else if (ev.skipped) {
          r.hosts.set(ev.host, { host: ev.host, state: "skipped", durationMs: ev.duration_ms });
        } else if (ev.changed) {
          r.hosts.set(ev.host, { host: ev.host, state: "changed", durationMs: ev.duration_ms });
        } else {
          r.hosts.set(ev.host, { host: ev.host, state: "ok", durationMs: ev.duration_ms });
        }
      }
    }

    return {
      matrixRows: rows,
      observedHosts: Array.from(hostsSet),
      streamFailedTasks: liveFailed,
    };
  }, [frames]);

  const effectiveFailedTasks =
    streamFailedTasks.length > 0 ? streamFailedTasks : failedTasksFallback;

  const hostFilterOptions = useMemo<SelectOption[]>(() => {
    const base: SelectOption[] = [{ value: "__all__", label: "全部节点" }];
    for (const h of observedHosts) {
      base.push({ value: h, label: h });
    }
    return base;
  }, [observedHosts]);

  const visibleFrames = useMemo(() => {
    if (hostFilter === "__all__") {
      return frames;
    }
    return frames.filter((f) => {
      const ev = f.event;
      if (
        ev.kind === "task_started" ||
        ev.kind === "task_progress" ||
        ev.kind === "task_finished"
      ) {
        return ev.host === hostFilter;
      }
      if (ev.kind === "play_started") {
        return ev.hosts.includes(hostFilter);
      }
      return true;
    });
  }, [frames, hostFilter]);

  const handleLogScroll = () => {
    const el = logContainerRef.current;
    if (!el) {
      return;
    }
    const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    setPinnedToBottom(distanceFromBottom < 24);
  };

  const scrollToBottom = () => {
    const el = logContainerRef.current;
    if (el) {
      el.scrollTop = el.scrollHeight;
    }
    setPinnedToBottom(true);
  };

  const renderMatrix = showMatrix || matrixRows.length > 0;

  return (
    <div className="space-y-4 flex-1 flex flex-col min-h-0">
      {effectiveFailedTasks.length > 0 ? (
        <div
          className="park-panel p-3.5 space-y-2.5"
          style={{ borderColor: "var(--status-err-border)" }}
          data-testid="failed-task-locator"
        >
          <span
            className="text-xs font-semibold inline-flex items-center gap-1.5"
            style={{ color: "var(--status-err-fg)" }}
          >
            <AlertTriangle size={14} />
            <span>失败任务定位 ({effectiveFailedTasks.length})</span>
          </span>
          <div className="space-y-2 max-h-56 overflow-y-auto">
            {effectiveFailedTasks.map((item) => (
              <div
                key={`${item.seq}-${item.host}`}
                className="park-card p-2.5 space-y-1.5 text-xs"
              >
                <div className="flex flex-wrap items-center justify-between gap-2 font-mono-code">
                  <span className="font-semibold">
                    #{item.seq} · {item.host} · {item.task_name}
                  </span>
                  <div className="flex items-center gap-1">
                    <Button variant="ghost" size="sm" onClick={() => setHostFilter(item.host)}>
                      过滤节点
                    </Button>
                    <Button
                      variant="ghost"
                      size="sm"
                      icon={<Copy size={12} />}
                      onClick={() =>
                        void copyTextToClipboard(item.stderr || item.stdout).then((ok) =>
                          pushToast(ok ? "success" : "error", ok ? "已复制" : "复制失败"),
                        )
                      }
                    >
                      复制
                    </Button>
                  </div>
                </div>
                <pre
                  className="m-0 p-2 overflow-x-auto text-[11px] font-mono-code whitespace-pre-wrap break-all"
                  style={{
                    backgroundColor: "var(--bg)",
                    color: "var(--status-err-fg)",
                    borderRadius: "var(--radius-md)",
                  }}
                >
                  {item.stderr || item.stdout || "无 stderr 输出"}
                </pre>
              </div>
            ))}
          </div>
        </div>
      ) : null}

      <div className="grid grid-cols-1 lg:grid-cols-12 gap-4 flex-1 min-h-[380px]">
        {renderMatrix ? (
          <div className={`lg:col-span-5 park-panel flex flex-col ${heightClass}`}>
            <div
              className="px-3.5 py-2.5 border-b flex items-center justify-between"
              style={{ backgroundColor: "var(--surface)", borderColor: "var(--border-subtle)" }}
            >
              <span className="text-xs font-semibold inline-flex items-center gap-1.5">
                <ListChecks size={14} />
                <span>节点任务矩阵</span>
              </span>
              <span className="text-xs tabular-nums" style={{ color: "var(--text-muted)" }}>
                {matrixRows.length} 项
              </span>
            </div>

            <div className="flex-1 overflow-y-auto p-3 space-y-2">
              {matrixRows.length === 0 ? (
                <div className="py-14 text-center text-xs" style={{ color: "var(--text-muted)" }}>
                  等待任务事件…
                </div>
              ) : (
                matrixRows.map((row) => (
                  <div
                    key={`${row.playName}::${row.taskName}`}
                    className="p-2.5 border space-y-1.5 rounded-md"
                    style={{
                      backgroundColor: "var(--surface)",
                      borderColor: "var(--border-subtle)",
                    }}
                  >
                    <div className="text-[11px] truncate" style={{ color: "var(--text-muted)" }}>
                      {row.playName}
                    </div>
                    <div className="text-xs font-medium break-words">{row.taskName}</div>
                    <div className="flex flex-wrap gap-1 pt-0.5">
                      {Array.from(row.hosts.values()).map((cell) => (
                        <button
                          key={cell.host}
                          type="button"
                          onClick={() =>
                            setHostFilter((prev) => (prev === cell.host ? "__all__" : cell.host))
                          }
                          className="px-1.5 py-0.5 text-[11px] font-mono-code tabular-nums border cursor-pointer rounded"
                          style={{
                            backgroundColor: "var(--bg)",
                            borderColor:
                              cell.state === "failed"
                                ? "var(--danger)"
                                : cell.state === "changed"
                                  ? "var(--warning)"
                                  : cell.state === "ok"
                                    ? "var(--success)"
                                    : "var(--border)",
                            color: "var(--text)",
                          }}
                        >
                          {cell.host} · {cell.state}
                          {cell.durationMs !== undefined
                            ? ` (${formatDurationMs(cell.durationMs)})`
                            : cell.percent !== undefined
                              ? ` (${cell.percent}%)`
                              : ""}
                        </button>
                      ))}
                    </div>
                  </div>
                ))
              )}
            </div>
          </div>
        ) : null}

        <div
          className={`${
            renderMatrix ? "lg:col-span-7" : "lg:col-span-12"
          } park-panel flex flex-col relative ${heightClass}`}
        >
          <div
            className="px-3.5 py-2 border-b flex flex-wrap items-center justify-between gap-2"
            style={{ backgroundColor: "var(--surface)", borderColor: "var(--border-subtle)" }}
          >
            <span className="text-xs font-semibold inline-flex items-center gap-1.5">
              <Terminal size={14} />
              <span>实时日志流</span>
            </span>
            {observedHosts.length > 0 ? (
              <div className="w-40">
                <Select
                  ariaLabel="节点过滤"
                  value={hostFilter}
                  options={hostFilterOptions}
                  onChange={setHostFilter}
                />
              </div>
            ) : null}
          </div>

          <div
            ref={logContainerRef}
            onScroll={handleLogScroll}
            className="flex-1 overflow-y-auto p-3.5 font-mono-code text-xs space-y-1.5 leading-relaxed"
            style={{ backgroundColor: "var(--bg)", color: "var(--text)" }}
          >
            {visibleFrames.length === 0 ? (
              <div className="py-14 text-center" style={{ color: "var(--text-muted)" }}>
                等待日志输出…
              </div>
            ) : (
              visibleFrames.map((frame) => {
                const ev = frame.event;
                return (
                  <div
                    key={frame.seq}
                    className="border-b pb-1.5 last:border-b-0"
                    style={{ borderColor: "var(--surface-2)" }}
                  >
                    <div className="flex flex-wrap items-center gap-2 tabular-nums">
                      <span style={{ color: "var(--text-muted)" }}>
                        [{formatTimestampMs(frame.ts_ms).slice(11)}]
                      </span>
                      {ev.kind === "play_started" ? (
                        <span className="font-semibold">
                          PLAY [{ev.play_name}] → {ev.hosts.join(", ")}
                        </span>
                      ) : ev.kind === "task_started" ? (
                        <span>
                          TASK [{ev.task_name}] @ {ev.host}
                        </span>
                      ) : ev.kind === "task_progress" ? (
                        <span>
                          PROGRESS [{ev.task_name}] @ {ev.host} · {ev.percent}% {ev.detail}
                        </span>
                      ) : ev.kind === "task_finished" ? (
                        <span
                          style={{
                            color: ev.failed
                              ? "var(--danger)"
                              : ev.changed
                                ? "var(--warning)"
                                : ev.skipped
                                  ? "var(--text-muted)"
                                  : "var(--success)",
                          }}
                        >
                          {ev.failed
                            ? "FAILED"
                            : ev.skipped
                              ? "SKIPPED"
                              : ev.changed
                                ? "CHANGED"
                                : "OK"}{" "}
                          [{ev.task_name}] @ {ev.host} ({formatDurationMs(ev.duration_ms)})
                        </span>
                      ) : ev.kind === "artifact_progress" ? (
                        <span>
                          {ev.phase} · {ev.item} · {formatBytes(ev.bytes_done)}
                          {ev.bytes_total ? ` / ${formatBytes(ev.bytes_total)}` : ""}
                        </span>
                      ) : (
                        <span>{ev.message}</span>
                      )}
                    </div>
                    {ev.kind === "task_finished" && (ev.stdout || ev.stderr) ? (
                      <pre
                        className="mt-1 mb-0 p-2 overflow-x-auto text-[11px] whitespace-pre-wrap break-all"
                        style={{
                          backgroundColor: "var(--surface)",
                          borderRadius: "var(--radius-md)",
                          color: ev.stderr && ev.failed ? "var(--danger)" : "var(--text)",
                        }}
                      >
                        {[ev.stdout, ev.stderr].filter(Boolean).join("\n")}
                      </pre>
                    ) : null}
                  </div>
                );
              })
            )}
          </div>

          {!pinnedToBottom ? (
            <div className="absolute bottom-3 right-4">
              <Button
                variant="primary"
                size="sm"
                icon={<ArrowDown size={13} />}
                onClick={scrollToBottom}
              >
                置底
              </Button>
            </div>
          ) : null}
        </div>
      </div>
    </div>
  );
}
