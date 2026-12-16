import {
  Activity,
  CheckCircle2,
  ChevronRight,
  KeyRound,
  Layers,
  Network,
  Server,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
  Wrench,
} from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { ApiClientError } from "../../lib/api/client";
import {
  fetchClusterConfig,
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
import { buildClusterPath } from "../../modules/registry";
import { Button } from "../primitives/Button";
import { Dialog } from "../primitives/Dialog";
import { Switch } from "../primitives/Switch";
import { useToast } from "../primitives/Toast";

export interface ClusterOverviewTabProps {
  cluster: ClusterRecord;
  onNavigate: (path: string) => void;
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

interface ClusterQuickSummary {
  endpoint: string;
  kubeVersion: string;
  cpCount: number;
  workerCount: number;
  etcdCount: number;
  totalNodes: number;
  stackLabel: string;
  registryUrl: string;
  hasSshKey: boolean;
}

function asObj(val: unknown): Record<string, unknown> {
  return typeof val === "object" && val !== null && !Array.isArray(val)
    ? (val as Record<string, unknown>)
    : {};
}

export function ClusterOverviewTab({
  cluster,
  onNavigate,
  onClusterMutated,
  onTriggerHarden,
}: ClusterOverviewTabProps) {
  const { pushToast } = useToast();
  const [inspection, setInspection] = useState<InspectionRecord | null>(null);
  const [summary, setSummary] = useState<ClusterQuickSummary | null>(null);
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
      const [inspRes, bakRes, cfgRes] = await Promise.all([
        fetchLatestInspection(cluster.id).catch(() => ({ inspection: null })),
        fetchBackupsList(cluster.id).catch(() => ({ items: [] })),
        fetchClusterConfig(cluster.id).catch(() => null),
      ]);
      setInspection(inspRes.inspection);
      setHasKubeconfig(bakRes.items.some((b) => b.category === "kubeconfig"));
      if (cfgRes) {
        const vars = asObj(cfgRes.inventory["vars"]);
        const hosts = asObj(cfgRes.inventory["hosts"]);
        const endpoint =
          typeof vars["control_plane_endpoint"] === "string"
            ? vars["control_plane_endpoint"]
            : "";
        const kubeVersion =
          typeof vars["kube_version"] === "string" && vars["kube_version"].trim()
            ? vars["kube_version"].trim()
            : "";
        const arch =
          typeof vars["download_arch"] === "string" && vars["download_arch"].trim()
            ? vars["download_arch"].trim()
            : "amd64";
        const ciliumVer =
          typeof vars["cilium_version"] === "string" && vars["cilium_version"].trim()
            ? `Cilium ${vars["cilium_version"].trim()}`
            : arch;
        const cpCount = (cfgRes.groups["kube_control_plane"] ?? []).length;
        const workerCount = (cfgRes.groups["kube_node"] ?? []).length;
        const etcdCount = (cfgRes.groups["etcd"] ?? []).length;
        const totalNodes = Object.keys(hosts).filter((k) => k !== "localhost").length;
        const regObj = asObj(vars["registry"]);
        const registryUrl = typeof regObj["url"] === "string" ? regObj["url"].trim() : "";
        const hasSshKey = Boolean(cfgRes.secret_fingerprints["ssh_private_key"]);
        setSummary({
          endpoint,
          kubeVersion,
          cpCount,
          workerCount,
          etcdCount,
          totalNodes,
          stackLabel: ciliumVer,
          registryUrl,
          hasSshKey,
        });
      }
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

  const actionButtons = (
    <>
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
    </>
  );

  return (
    <div className="space-y-3.5">
      {summary ? (
        <div className="grid grid-cols-2 lg:grid-cols-4 gap-3">
          <div className="park-card p-3 flex flex-col justify-between gap-1 min-w-0">
            <div className="flex items-center justify-between gap-2 text-xs" style={{ color: "var(--text-muted)" }}>
              <span>控制面端点</span>
              <Network size={13} style={{ color: "var(--xblue)" }} />
            </div>
            <div className="text-sm font-semibold font-mono-code tabular-nums truncate" title={summary.endpoint}>
              {summary.endpoint || "—"}
            </div>
          </div>
          <div className="park-card p-3 flex flex-col justify-between gap-1 min-w-0">
            <div className="flex items-center justify-between gap-2 text-xs" style={{ color: "var(--text-muted)" }}>
              <span>节点规模</span>
              <Server size={13} style={{ color: "var(--xblue)" }} />
            </div>
            <div className="text-sm font-semibold font-mono-code tabular-nums truncate">
              {summary.totalNodes} 台
              <span className="text-[11px] font-normal ml-1.5" style={{ color: "var(--text-muted)" }}>
                CP {summary.cpCount} · WK {summary.workerCount} · Etcd {summary.etcdCount}
              </span>
            </div>
          </div>
          <div className="park-card p-3 flex flex-col justify-between gap-1 min-w-0">
            <div className="flex items-center justify-between gap-2 text-xs" style={{ color: "var(--text-muted)" }}>
              <span>Kubernetes</span>
              <Layers size={13} style={{ color: "var(--xblue)" }} />
            </div>
            <div className="text-sm font-semibold font-mono-code tabular-nums truncate">
              {summary.kubeVersion || "—"}
              <span className="text-[11px] font-normal ml-1.5" style={{ color: "var(--text-muted)" }}>
                {summary.stackLabel}
              </span>
            </div>
          </div>
          <div className="park-card p-3 flex flex-col justify-between gap-1 min-w-0">
            <div className="flex items-center justify-between gap-2 text-xs" style={{ color: "var(--text-muted)" }}>
              <span>健康评分</span>
              <Activity size={13} style={{ color: "var(--status-ok-fg)" }} />
            </div>
            <div className="text-sm font-semibold font-mono-code tabular-nums truncate">
              {inspection ? `${inspection.score} 分` : "未巡检"}
              {inspection ? (
                <span className="text-[11px] font-normal ml-1.5" style={{ color: "var(--text-muted)" }}>
                  通过 {inspection.summary_json.passed} · 告警 {inspection.summary_json.warned} · 异常{" "}
                  {inspection.summary_json.failed}
                </span>
              ) : null}
            </div>
          </div>
        </div>
      ) : null}

      {summary ? (
        <div className="park-card px-3.5 py-2.5 grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-2 text-xs">
          <button
            type="button"
            onClick={() => onNavigate(buildClusterPath(cluster.id, "nodes"))}
            className="flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-md rtkk-btn-ghost cursor-pointer text-left min-w-0"
          >
            <div className="min-w-0 flex items-center gap-2">
              <Network size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
              <div className="min-w-0">
                <div className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                  节点拓扑
                </div>
                <div className="font-mono-code tabular-nums font-medium truncate">
                  {summary.totalNodes} 台主机
                </div>
              </div>
            </div>
            <ChevronRight size={14} className="shrink-0 opacity-60" />
          </button>
          <button
            type="button"
            onClick={() => onNavigate(buildClusterPath(cluster.id, "config"))}
            className="flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-md rtkk-btn-ghost cursor-pointer text-left min-w-0"
          >
            <div className="min-w-0 flex items-center gap-2">
              <SlidersHorizontal size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
              <div className="min-w-0">
                <div className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                  SSH 与镜像私库
                </div>
                <div className="font-mono-code truncate">
                  {summary.hasSshKey ? "私钥已托管" : "密码/本机"} · {summary.registryUrl || "未设私库"}
                </div>
              </div>
            </div>
            <ChevronRight size={14} className="shrink-0 opacity-60" />
          </button>
          <button
            type="button"
            onClick={() => onNavigate(buildClusterPath(cluster.id, "deploy"))}
            className="flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-md rtkk-btn-ghost cursor-pointer text-left min-w-0"
          >
            <div className="min-w-0 flex items-center gap-2">
              <Wrench size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
              <div className="min-w-0">
                <div className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                  部署与运维
                </div>
                <div className="font-medium truncate">
                  {cluster.configured ? "部署 / 加固 / 扩缩容" : "需先补齐配置"}
                </div>
              </div>
            </div>
            <ChevronRight size={14} className="shrink-0 opacity-60" />
          </button>
          <button
            type="button"
            onClick={() => onNavigate(buildClusterPath(cluster.id, "certs"))}
            className="flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-md rtkk-btn-ghost cursor-pointer text-left min-w-0"
          >
            <div className="min-w-0 flex items-center gap-2">
              <ShieldCheck size={14} style={{ color: "var(--xblue)" }} className="shrink-0" />
              <div className="min-w-0">
                <div className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                  证书与备份
                </div>
                <div className="font-medium truncate">
                  {hasKubeconfig ? "Kubeconfig 已备份" : "扫描节点证书"}
                </div>
              </div>
            </div>
            <ChevronRight size={14} className="shrink-0 opacity-60" />
          </button>
        </div>
      ) : null}

      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-baseline gap-2.5 text-xs">
          <span className="font-semibold text-sm">健康探针</span>
          {inspection ? (
            <span className="font-mono-code tabular-nums" style={{ color: "var(--text-muted)" }}>
              共 {findings.length} 项 · 耗时 {formatDurationMs(inspection.duration_ms)}
            </span>
          ) : (
            <span style={{ color: "var(--text-muted)" }}>尚未巡检</span>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">{actionButtons}</div>
      </div>

      {loading ? (
        <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3">
          {Array.from({ length: 6 }).map((_, idx) => (
            <div key={idx} className="park-skeleton h-24" />
          ))}
        </div>
      ) : findings.length === 0 ? (
        <div
          className="park-card py-12 px-4 text-center flex flex-col items-center gap-3 text-xs"
          style={{ color: "var(--text-muted)" }}
        >
          <span>{cluster.configured ? "暂无巡检报告" : "集群尚未完成配置"}</span>
          {cluster.configured ? (
            <Button
              variant="primary"
              size="sm"
              icon={<Activity size={13} />}
              disabled={inspectBusy}
              onClick={() => void handleRunInspection()}
            >
              {inspectBusy ? "巡检中…" : "立即巡检"}
            </Button>
          ) : null}
        </div>
      ) : (
        <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3">
          {findings.map((probe) => (
            <div
              key={probe.code}
              title={probe.code}
              className="park-card p-3.5 space-y-2 flex flex-col justify-between"
            >
              <div className="space-y-2">
                <div className="flex items-start justify-between gap-2">
                  <div className="text-xs font-semibold leading-snug min-w-0">{probe.title}</div>
                  <span className={`${severityBadgeClass(probe.severity)} shrink-0`}>
                    {probe.severity === "pass" ? (
                      <CheckCircle2 size={11} />
                    ) : (
                      <ShieldAlert size={11} />
                    )}
                    <span>{severityLabel(probe.severity)}</span>
                  </span>
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 text-[11px] font-mono-code">
                  <div className="min-w-0">
                    <div style={{ color: "var(--text-muted)" }}>实测</div>
                    <div className="line-clamp-2 break-words mt-0.5" title={probe.actual}>
                      {probe.actual ? probe.actual.replace(/\//g, "/\u200b") : "—"}
                    </div>
                  </div>
                  <div className="min-w-0">
                    <div style={{ color: "var(--text-muted)" }}>基线</div>
                    <div
                      className="line-clamp-2 break-words mt-0.5"
                      style={{ color: "var(--text-muted)" }}
                      title={probe.expected}
                    >
                      {probe.expected ? probe.expected.replace(/\//g, "/\u200b") : "—"}
                    </div>
                  </div>
                </div>

                {probe.detail && probe.severity !== "pass" ? (
                  <div
                    className="text-[11px] break-words leading-snug"
                    style={{
                      color:
                        probe.severity === "fail"
                          ? "var(--status-err-fg)"
                          : "var(--status-warn-fg)",
                    }}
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
            description="后台定期只读巡检基础设施探针，写任务执行时自动避让"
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
