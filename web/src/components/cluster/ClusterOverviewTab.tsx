import {
  Activity,
  CheckCircle2,
  KeyRound,
  ShieldAlert,
  SlidersHorizontal,
  Wrench,
} from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { ApiClientError } from "../../lib/api/client";
import {
  fetchLatestInspection,
  patchClusterMonitoring,
  runClusterInspection,
  type ClusterRecord,
  type InspectionRecord,
  type ProbeFinding,
} from "../../lib/api/clusters";
import type { ProbeSeverity } from "../../lib/api/enums";
import { fetchBackupsList, triggerKubeconfigDownload } from "../../lib/api/pki";
import { formatDurationMs } from "../../lib/format";
import { Button } from "../primitives/Button";
import { Dialog } from "../primitives/Dialog";
import { Switch } from "../primitives/Switch";
import { useToast } from "../primitives/Toast";

export interface ClusterOverviewTabProps {
  cluster: ClusterRecord;
  onClusterMutated: () => Promise<void>;
  onTriggerHarden: (tags: string[]) => void;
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

function severityBadgeClass(severity: ProbeSeverity): string {
  switch (severity) {
    case "pass":
      return "park-badge park-badge-ok";
    case "warn":
      return "park-badge park-badge-warn";
    case "fail":
      return "park-badge park-badge-err";
  }
}

export function ClusterOverviewTab({
  cluster,
  onClusterMutated,
  onTriggerHarden,
}: ClusterOverviewTabProps) {
  const { pushToast } = useToast();
  const [inspection, setInspection] = useState<InspectionRecord | null>(null);
  const [loading, setLoading] = useState(true);
  const [inspectBusy, setInspectBusy] = useState(false);
  const [hasKubeconfig, setHasKubeconfig] = useState(false);

  const [monitorOpen, setMonitorOpen] = useState(false);
  const [monitorEnabled, setMonitorEnabled] = useState(cluster.monitor_enabled);
  const [monitorInterval, setMonitorInterval] = useState(
    String(Math.max(300, cluster.monitor_interval_s)),
  );
  const [savingMonitor, setSavingMonitor] = useState(false);

  useEffect(() => {
    setMonitorEnabled(cluster.monitor_enabled);
    setMonitorInterval(String(Math.max(300, cluster.monitor_interval_s)));
  }, [cluster.monitor_enabled, cluster.monitor_interval_s]);

  const loadData = useCallback(async () => {
    setLoading(true);
    try {
      const [inspRes, bakRes] = await Promise.all([
        fetchLatestInspection(cluster.id).catch(() => ({ inspection: null })),
        fetchBackupsList(cluster.id).catch(() => ({ items: [] })),
      ]);
      setInspection(inspRes.inspection);
      setHasKubeconfig(bakRes.items.some((b) => b.category === "kubeconfig"));
    } finally {
      setLoading(false);
    }
  }, [cluster.id]);

  useEffect(() => {
    void loadData();
  }, [loadData]);

  const handleRunInspection = async () => {
    setInspectBusy(true);
    try {
      const rec = await runClusterInspection(cluster.id);
      setInspection(rec);
      await onClusterMutated();
      pushToast("success", `巡检完成 · ${rec.score} 分`);
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "巡检执行失败");
    } finally {
      setInspectBusy(false);
    }
  };

  const handleSaveMonitor = async () => {
    const parsed = Number.parseInt(monitorInterval.trim(), 10);
    if (!Number.isFinite(parsed) || parsed < 300) {
      pushToast("error", "巡检周期不能小于 300 秒");
      return;
    }
    setSavingMonitor(true);
    try {
      await patchClusterMonitoring(cluster.id, {
        monitor_enabled: monitorEnabled,
        monitor_interval_s: parsed,
      });
      setMonitorOpen(false);
      await onClusterMutated();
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

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-baseline gap-2.5 text-xs">
          <span className="font-semibold text-sm">基础设施健康探针</span>
          {inspection ? (
            <span className="font-mono-code tabular-nums" style={{ color: "var(--text-muted)" }}>
              {inspection.score} 分 · 通过 {inspection.summary_json.passed} · 告警{" "}
              {inspection.summary_json.warned} · 异常 {inspection.summary_json.failed} ·{" "}
              {formatDurationMs(inspection.duration_ms)}
            </span>
          ) : (
            <span style={{ color: "var(--text-muted)" }}>尚未巡检</span>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          {hasKubeconfig ? (
            <Button
              variant="secondary"
              size="sm"
              icon={<KeyRound size={13} />}
              onClick={() => triggerKubeconfigDownload(cluster.id)}
            >
              下载 kubeconfig
            </Button>
          ) : null}
          <Button
            variant="secondary"
            size="sm"
            icon={<SlidersHorizontal size={12} />}
            onClick={() => setMonitorOpen(true)}
          >
            定时策略{cluster.monitor_enabled ? ` (${cluster.monitor_interval_s}s)` : ""}
          </Button>
          {recommendedTags.length > 0 ? (
            <Button
              variant="secondary"
              size="sm"
              icon={<Wrench size={13} />}
              onClick={() => onTriggerHarden(recommendedTags)}
            >
              优化加固 ({recommendedTags.length})
            </Button>
          ) : null}
          <Button
            variant="primary"
            size="sm"
            icon={<Activity size={13} />}
            disabled={inspectBusy || !cluster.configured}
            onClick={() => void handleRunInspection()}
          >
            {inspectBusy ? "巡检中…" : "立即巡检"}
          </Button>
        </div>
      </div>

      {loading ? (
        <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3">
          {Array.from({ length: 6 }).map((_, idx) => (
            <div key={idx} className="park-skeleton h-24" />
          ))}
        </div>
      ) : findings.length === 0 ? (
        <div
          className="py-12 px-4 text-center rounded-lg border border-dashed text-xs"
          style={{
            borderColor: "var(--border-subtle)",
            color: "var(--text-muted)",
          }}
        >
          {cluster.configured
            ? "暂无探针报告，可点击右上角“立即巡检”采集 12 项基础设施基线"
            : "完成集群配置后可运行基础设施健康巡检"}
        </div>
      ) : (
        <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3">
          {findings.map((probe) => (
            <div
              key={probe.code}
              className="park-card p-3.5 space-y-2 flex flex-col justify-between"
            >
              <div className="space-y-1.5">
                <div className="flex items-start justify-between gap-2">
                  <div className="min-w-0">
                    <div className="text-xs font-semibold truncate">{probe.title}</div>
                    <div
                      className="text-[11px] font-mono-code truncate"
                      style={{ color: "var(--text-muted)" }}
                    >
                      {probe.code}
                    </div>
                  </div>
                  <span className={`${severityBadgeClass(probe.severity)} shrink-0`}>
                    {probe.severity === "pass" ? (
                      <CheckCircle2 size={11} />
                    ) : (
                      <ShieldAlert size={11} />
                    )}
                    <span>{severityLabel(probe.severity)}</span>
                  </span>
                </div>

                <div className="grid grid-cols-2 gap-2 text-[11px] font-mono-code pt-1">
                  <div className="min-w-0">
                    <div style={{ color: "var(--text-muted)" }}>实测</div>
                    <div className="truncate" title={probe.actual}>
                      {probe.actual || "—"}
                    </div>
                  </div>
                  <div className="min-w-0">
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

              <div className="flex items-center justify-between gap-2 pt-1 text-[11px] tabular-nums font-mono-code">
                <span className="truncate" style={{ color: "var(--text-muted)" }}>
                  {probe.severity !== "pass" && probe.fix_kind === "harden_tags"
                    ? probe.fix_target.join(", ")
                    : probe.severity !== "pass"
                      ? probe.fix_kind
                      : ""}
                </span>
                <span className="shrink-0" style={{ color: "var(--text-muted)" }}>
                  {probe.penalty > 0 && probe.severity !== "pass" ? `-${probe.penalty} · ` : ""}
                  {formatDurationMs(probe.duration_ms)}
                </span>
              </div>
            </div>
          ))}
        </div>
      )}

      <Dialog
        open={monitorOpen}
        onOpenChange={setMonitorOpen}
        title="定时巡检策略"
        footer={
          <>
            <Button variant="secondary" disabled={savingMonitor} onClick={() => setMonitorOpen(false)}>
              取消
            </Button>
            <Button
              variant="primary"
              disabled={savingMonitor}
              onClick={() => void handleSaveMonitor()}
            >
              {savingMonitor ? "保存中…" : "保存"}
            </Button>
          </>
        }
      >
        <div className="space-y-4">
          <Switch
            checked={monitorEnabled}
            disabled={savingMonitor}
            label="启用定时巡检"
            description="后台定期只读巡检 12 项基础设施探针，写任务执行时自动避让"
            onChange={setMonitorEnabled}
          />
          <div>
            <label htmlFor="ws-monitor-interval" className="block mb-1 text-xs font-medium">
              巡检周期（秒，最低 300）
            </label>
            <input
              id="ws-monitor-interval"
              type="number"
              min={300}
              step={60}
              value={monitorInterval}
              onChange={(e) => setMonitorInterval(e.target.value)}
              placeholder="300"
              className="park-input tabular-nums font-mono-code"
            />
          </div>
        </div>
      </Dialog>
    </div>
  );
}
