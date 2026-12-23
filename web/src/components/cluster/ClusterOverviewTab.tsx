import {
  Activity,
  ChevronRight,
  ShieldAlert,
  SlidersHorizontal,
  Wrench,
} from "lucide-react";
import { Fragment, useCallback, useEffect, useMemo, useState } from "react";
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
import { formatDurationMs, formatTimestampMs } from "../../lib/format";
import { Button } from "../primitives/Button";
import { ClusterSelector } from "../primitives/ClusterSelector";
import { Dialog } from "../primitives/Dialog";
import { Switch } from "../primitives/Switch";
import { useToast } from "../primitives/Toast";

export interface ClusterOverviewTabProps {
  cluster: ClusterRecord;
  onSelectCluster: (clusterId: string) => void;
  onNavigate: (path: string) => void;
  onClusterMutated: () => Promise<void>;
  onTriggerHarden: (tags: string[]) => void;
}

type SeverityFilter = "all" | ProbeSeverity;

function severityWeight(severity: ProbeSeverity): number {
  switch (severity) {
    case "fail":
      return 0;
    case "warn":
      return 1;
    case "pass":
      return 2;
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

function formatProbeDuration(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) {
    return "—";
  }
  if (ms === 0) {
    return "<1 ms";
  }
  return formatDurationMs(ms);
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
  onSelectCluster,
  onNavigate,
  onClusterMutated,
  onTriggerHarden,
}: ClusterOverviewTabProps) {
  const { pushToast } = useToast();
  const [inspection, setInspection] = useState<InspectionRecord | null>(null);
  const [summary, setSummary] = useState<ClusterQuickSummary | null>(null);
  const [loading, setLoading] = useState(true);
  const [inspectBusy, setInspectBusy] = useState(false);
  const [severityFilter, setSeverityFilter] = useState<SeverityFilter>("all");
  const [expandedCodes, setExpandedCodes] = useState<ReadonlySet<string>>(() => new Set());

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

  const applyInspectionExpandedDefaults = useCallback((rec: InspectionRecord | null) => {
    if (!rec || !Array.isArray(rec.findings_json)) {
      setExpandedCodes(new Set());
      return;
    }
    const failingCodes = rec.findings_json
      .filter((item) => item.severity === "fail")
      .map((item) => item.code);
    setExpandedCodes(failingCodes.length <= 3 ? new Set(failingCodes) : new Set());
  }, []);

  const loadData = useCallback(async () => {
    setLoading(true);
    setSeverityFilter("all");
    try {
      const [inspRes, cfgRes] = await Promise.all([
        fetchLatestInspection(cluster.id).catch(() => ({ inspection: null })),
        fetchClusterConfig(cluster.id).catch(() => null),
      ]);
      setInspection(inspRes.inspection);
      applyInspectionExpandedDefaults(inspRes.inspection);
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
  }, [cluster.id, applyInspectionExpandedDefaults]);

  useEffect(() => {
    void loadData();
  }, [loadData]);

  const handleRunInspection = async () => {
    setInspectBusy(true);
    try {
      const rec = await runClusterInspection(cluster.id);
      setInspection(rec);
      applyInspectionExpandedDefaults(rec);
      setSeverityFilter("all");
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

  const toggleExpanded = useCallback((code: string) => {
    setExpandedCodes((prev) => {
      const next = new Set(prev);
      if (next.has(code)) {
        next.delete(code);
      } else {
        next.add(code);
      }
      return next;
    });
  }, []);

  const recommendedTags = inspection?.summary_json?.recommended_harden_tags ?? [];
  const findings = useMemo<ProbeFinding[]>(() => {
    if (!Array.isArray(inspection?.findings_json)) {
      return [];
    }
    return [...inspection.findings_json].sort(
      (a, b) => severityWeight(a.severity) - severityWeight(b.severity),
    );
  }, [inspection]);

  const counts = useMemo(() => {
    let pass = 0;
    let warn = 0;
    let fail = 0;
    for (const item of findings) {
      if (item.severity === "fail") {
        fail += 1;
      } else if (item.severity === "warn") {
        warn += 1;
      } else {
        pass += 1;
      }
    }
    return { all: findings.length, pass, warn, fail };
  }, [findings]);

  const visibleFindings = useMemo(
    () =>
      severityFilter === "all"
        ? findings
        : findings.filter((item) => item.severity === severityFilter),
    [findings, severityFilter],
  );

  const scoreColor = !inspection
    ? "var(--text-muted)"
    : counts.fail > 0
      ? "var(--status-err-fg)"
      : counts.warn > 0
        ? "var(--status-warn-fg)"
        : "var(--status-ok-fg)";

  const endpointSubText = summary
    ? [
        summary.registryUrl ? `私库 ${summary.registryUrl}` : "未设私库",
        summary.hasSshKey ? "SSH 已托管" : "密码认证",
      ].join(" · ")
    : "—";

  return (
    <div className="space-y-3.5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <ClusterSelector clusterId={cluster.id} onSelect={onSelectCluster} />
        <div className="flex flex-wrap items-center gap-1.5 shrink-0">
          <Button
            variant="secondary"
            size="sm"
            icon={<SlidersHorizontal size={12} />}
            onClick={() => setMonitorOpen(true)}
          >
            定时策略{cluster.monitor_enabled ? ` · ${cluster.monitor_interval_s}s` : ""}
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

      {loading && !summary ? (
        <div className="park-skeleton h-[86px]" />
      ) : summary ? (
        <section
          aria-label="集群概览指标"
          className="park-card grid grid-cols-2 lg:grid-cols-4 overflow-hidden"
        >
          <div
            className="px-4 py-3.5 flex flex-col justify-between gap-1.5 min-w-0 border-b border-r lg:border-b-0"
            style={{ borderColor: "var(--border-subtle)" }}
          >
            <div className="text-[11px] font-medium" style={{ color: "var(--text-muted)" }}>
              健康评分
            </div>
            <div className="min-h-[26px] flex items-baseline gap-1 font-mono-code tabular-nums">
              {inspection ? (
                <>
                  <span
                    className="text-[20px] leading-none font-semibold tracking-tight"
                    style={{ color: scoreColor }}
                  >
                    {inspection.score}
                  </span>
                  <span className="text-xs" style={{ color: "var(--text-muted)" }}>
                    / 100
                  </span>
                </>
              ) : (
                <span className="text-base font-medium" style={{ color: "var(--text-muted)" }}>
                  未巡检
                </span>
              )}
            </div>
            <div
              className="text-[11px] font-mono-code tabular-nums truncate"
              style={{ color: "var(--text-muted)" }}
            >
              {inspection ? (
                <>
                  <span>正常 {counts.pass}</span>
                  <span> · </span>
                  <span
                    style={
                      counts.warn > 0 ? { color: "var(--status-warn-fg)", fontWeight: 500 } : undefined
                    }
                  >
                    告警 {counts.warn}
                  </span>
                  <span> · </span>
                  <span
                    style={
                      counts.fail > 0 ? { color: "var(--status-err-fg)", fontWeight: 500 } : undefined
                    }
                  >
                    异常 {counts.fail}
                  </span>
                </>
              ) : (
                "尚未执行巡检"
              )}
            </div>
          </div>

          <div
            className="px-4 py-3.5 flex flex-col justify-between gap-1.5 min-w-0 border-b lg:border-b-0 lg:border-r"
            style={{ borderColor: "var(--border-subtle)" }}
          >
            <div className="text-[11px] font-medium" style={{ color: "var(--text-muted)" }}>
              控制面端点
            </div>
            <div
              className="min-h-[26px] flex items-baseline text-[18px] leading-none font-semibold font-mono-code tabular-nums tracking-tight truncate"
              title={summary.endpoint}
            >
              <span className="truncate">{summary.endpoint || "—"}</span>
            </div>
            <div
              className="text-[11px] font-mono-code truncate"
              style={{ color: "var(--text-muted)" }}
              title={endpointSubText}
            >
              {endpointSubText}
            </div>
          </div>

          <div
            className="px-4 py-3.5 flex flex-col justify-between gap-1.5 min-w-0 border-r"
            style={{ borderColor: "var(--border-subtle)" }}
          >
            <div className="text-[11px] font-medium" style={{ color: "var(--text-muted)" }}>
              节点规模
            </div>
            <div className="min-h-[26px] flex items-baseline gap-1 font-mono-code tabular-nums">
              <span className="text-[20px] leading-none font-semibold tracking-tight">
                {summary.totalNodes}
              </span>
              <span className="text-xs" style={{ color: "var(--text-muted)" }}>
                台
              </span>
            </div>
            <div
              className="text-[11px] font-mono-code tabular-nums truncate"
              style={{ color: "var(--text-muted)" }}
            >
              CP {summary.cpCount} · WK {summary.workerCount} · Etcd {summary.etcdCount}
            </div>
          </div>

          <div className="px-4 py-3.5 flex flex-col justify-between gap-1.5 min-w-0">
            <div className="text-[11px] font-medium" style={{ color: "var(--text-muted)" }}>
              Kubernetes
            </div>
            <div className="min-h-[26px] flex items-baseline text-[20px] leading-none font-semibold font-mono-code tabular-nums tracking-tight truncate">
              <span className="truncate">{summary.kubeVersion || "—"}</span>
            </div>
            <div
              className="text-[11px] font-mono-code truncate"
              style={{ color: "var(--text-muted)" }}
              title={summary.stackLabel}
            >
              {summary.stackLabel}
            </div>
          </div>
        </section>
      ) : null}

      <section aria-label="健康探针" className="space-y-2.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2 min-w-0">
            <span className="text-[13px] font-semibold shrink-0">健康探针</span>
            {inspection ? (
              <span
                className="text-[11px] font-mono-code tabular-nums"
                style={{ color: "var(--text-muted)" }}
              >
                {formatTimestampMs(inspection.created_at_ms)} · 耗时{" "}
                {formatDurationMs(inspection.duration_ms)}
              </span>
            ) : null}
          </div>

          {findings.length > 0 ? (
            <div className="rtkk-segmented shrink-0" role="group" aria-label="探针状态筛选">
              <button
                type="button"
                data-active={severityFilter === "all" ? "true" : "false"}
                className="rtkk-segmented-item tabular-nums"
                onClick={() => setSeverityFilter("all")}
              >
                全部 {counts.all}
              </button>
              <button
                type="button"
                data-active={severityFilter === "fail" ? "true" : "false"}
                className="rtkk-segmented-item tabular-nums"
                onClick={() => setSeverityFilter("fail")}
              >
                {counts.fail > 0 ? (
                  <span
                    className="w-1.5 h-1.5 rounded-full shrink-0"
                    style={{ backgroundColor: "var(--status-err-fg)" }}
                  />
                ) : null}
                异常 {counts.fail}
              </button>
              <button
                type="button"
                data-active={severityFilter === "warn" ? "true" : "false"}
                className="rtkk-segmented-item tabular-nums"
                onClick={() => setSeverityFilter("warn")}
              >
                {counts.warn > 0 ? (
                  <span
                    className="w-1.5 h-1.5 rounded-full shrink-0"
                    style={{ backgroundColor: "var(--status-warn-fg)" }}
                  />
                ) : null}
                告警 {counts.warn}
              </button>
              <button
                type="button"
                data-active={severityFilter === "pass" ? "true" : "false"}
                className="rtkk-segmented-item tabular-nums"
                onClick={() => setSeverityFilter("pass")}
              >
                正常 {counts.pass}
              </button>
            </div>
          ) : null}
        </div>

        {loading ? (
          <div className="park-card p-3 space-y-2">
            {Array.from({ length: 6 }).map((_, idx) => (
              <div key={idx} className="park-skeleton h-9" />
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
        ) : visibleFindings.length === 0 ? (
          <div
            className="park-card py-10 px-4 text-center flex flex-col items-center gap-2.5 text-xs"
            style={{ color: "var(--text-muted)" }}
          >
            <span>当前状态无探针项</span>
            <Button variant="ghost" size="sm" onClick={() => setSeverityFilter("all")}>
              查看全部
            </Button>
          </div>
        ) : (
          <div className="park-card w-full overflow-hidden">
            <div className="w-full overflow-x-auto">
              <table className="w-full border-separate border-spacing-0 text-left text-xs">
                <thead>
                  <tr>
                    <th
                      className="w-8 h-9 pl-3 pr-0 border-b"
                      style={{
                        backgroundColor: "var(--table-thead-card-bg)",
                        borderColor: "var(--border-subtle)",
                      }}
                      aria-label="展开"
                    />
                    <th
                      className="w-24 h-9 px-3 text-[11px] font-medium whitespace-nowrap select-none border-b"
                      style={{
                        backgroundColor: "var(--table-thead-card-bg)",
                        borderColor: "var(--border-subtle)",
                        color: "var(--text-muted)",
                      }}
                    >
                      状态
                    </th>
                    <th
                      className="w-[240px] h-9 px-3 text-[11px] font-medium whitespace-nowrap select-none border-b"
                      style={{
                        backgroundColor: "var(--table-thead-card-bg)",
                        borderColor: "var(--border-subtle)",
                        color: "var(--text-muted)",
                      }}
                    >
                      检查项
                    </th>
                    <th
                      className="h-9 px-3 text-[11px] font-medium whitespace-nowrap select-none border-b"
                      style={{
                        backgroundColor: "var(--table-thead-card-bg)",
                        borderColor: "var(--border-subtle)",
                        color: "var(--text-muted)",
                      }}
                    >
                      实测结果
                    </th>
                    <th
                      className="w-24 h-9 px-3 text-right text-[11px] font-medium whitespace-nowrap select-none border-b"
                      style={{
                        backgroundColor: "var(--table-thead-card-bg)",
                        borderColor: "var(--border-subtle)",
                        color: "var(--text-muted)",
                      }}
                    >
                      耗时
                    </th>
                    <th
                      className="w-16 h-9 pl-2 pr-4 text-right text-[11px] font-medium whitespace-nowrap select-none border-b"
                      style={{
                        backgroundColor: "var(--table-thead-card-bg)",
                        borderColor: "var(--border-subtle)",
                        color: "var(--text-muted)",
                      }}
                    >
                      操作
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {visibleFindings.map((probe, idx) => {
                    const isExpanded = expandedCodes.has(probe.code);
                    const isLastRow = idx === visibleFindings.length - 1;
                    const rowBorder =
                      !isExpanded && !isLastRow
                        ? { borderBottom: "1px solid var(--border-subtle)" }
                        : undefined;
                    const detailBorder = !isLastRow
                      ? { borderBottom: "1px solid var(--border-subtle)" }
                      : undefined;
                    const isIssue = probe.severity !== "pass";

                    return (
                      <Fragment key={probe.code}>
                        <tr
                          onClick={() => toggleExpanded(probe.code)}
                          className="rtkk-table-row transition-colors cursor-pointer"
                          style={{
                            backgroundColor: isExpanded
                              ? "color-mix(in srgb, var(--xblue) 6%, transparent)"
                              : "transparent",
                          }}
                        >
                          <td
                            className="w-8 pl-3 pr-0 py-2.5 align-middle"
                            style={{
                              ...rowBorder,
                              boxShadow: isExpanded ? "inset 2px 0 0 var(--xblue)" : undefined,
                            }}
                          >
                            <button
                              type="button"
                              aria-expanded={isExpanded}
                              aria-label={`${isExpanded ? "收起" : "展开"} ${probe.title}`}
                              onClick={(e) => {
                                e.stopPropagation();
                                toggleExpanded(probe.code);
                              }}
                              className="inline-flex h-5 w-5 items-center justify-center rounded cursor-pointer transition-colors"
                              style={{
                                color: isExpanded ? "var(--xblue)" : "var(--text-muted)",
                              }}
                            >
                              <ChevronRight
                                size={13}
                                className="transition-transform duration-150"
                                style={{
                                  transform: isExpanded ? "rotate(90deg)" : "rotate(0deg)",
                                }}
                              />
                            </button>
                          </td>

                          <td className="px-3 py-2.5 align-middle whitespace-nowrap" style={rowBorder}>
                            {probe.severity === "pass" ? (
                              <span
                                className="inline-flex items-center gap-1.5 text-xs"
                                style={{
                                  color: "color-mix(in srgb, var(--text) 82%, transparent)",
                                }}
                              >
                                <span
                                  className="w-1.5 h-1.5 rounded-full shrink-0"
                                  style={{ backgroundColor: "var(--status-ok-fg)" }}
                                />
                                <span>正常</span>
                              </span>
                            ) : (
                              <span
                                className={
                                  probe.severity === "fail"
                                    ? "park-badge park-badge-err"
                                    : "park-badge park-badge-warn"
                                }
                              >
                                <ShieldAlert size={11} />
                                <span>{severityLabel(probe.severity)}</span>
                              </span>
                            )}
                          </td>

                          <td
                            className="px-3 py-2.5 align-middle whitespace-nowrap font-medium"
                            style={{ color: "var(--text)", ...rowBorder }}
                          >
                            <span>{probe.title}</span>
                            {isIssue && probe.penalty > 0 ? (
                              <span
                                className="ml-2 text-[11px] font-mono-code tabular-nums"
                                style={{
                                  color:
                                    probe.severity === "fail"
                                      ? "var(--status-err-fg)"
                                      : "var(--status-warn-fg)",
                                }}
                              >
                                -{probe.penalty}
                              </span>
                            ) : null}
                          </td>

                          <td
                            className="px-3 py-2.5 align-middle max-w-[260px] md:max-w-[440px]"
                            style={rowBorder}
                          >
                            <div
                              className="font-mono-code text-xs truncate"
                              style={{
                                color: isIssue ? "var(--text)" : "var(--text-muted)",
                              }}
                              title={probe.actual}
                            >
                              {probe.actual || "—"}
                            </div>
                          </td>

                          <td
                            className="px-3 py-2.5 align-middle text-right font-mono-code tabular-nums whitespace-nowrap"
                            style={{ color: "var(--text-muted)", ...rowBorder }}
                          >
                            {formatProbeDuration(probe.duration_ms)}
                          </td>

                          <td
                            className="pl-2 pr-4 py-2.5 align-middle text-right whitespace-nowrap"
                            style={rowBorder}
                          >
                            <span
                              className="text-xs font-medium"
                              style={{ color: "var(--xblue)" }}
                            >
                              {isExpanded ? "收起" : "详情"}
                            </span>
                          </td>
                        </tr>

                        {isExpanded ? (
                          <tr>
                            <td
                              colSpan={6}
                              className="px-4 py-3"
                              style={{
                                backgroundColor: "color-mix(in srgb, var(--muted) 42%, transparent)",
                                boxShadow: "inset 2px 0 0 var(--xblue)",
                                ...detailBorder,
                              }}
                            >
                              <div className="pl-6 space-y-2.5 text-xs">
                                <div className="grid grid-cols-1 md:grid-cols-2 gap-x-6 gap-y-2.5">
                                  <div className="min-w-0 space-y-2.5">
                                    <div className="space-y-1">
                                      <div
                                        className="text-[11px] font-medium"
                                        style={{ color: "var(--text-muted)" }}
                                      >
                                        实测
                                      </div>
                                      <div className="font-mono-code break-words leading-relaxed">
                                        {probe.actual || "—"}
                                      </div>
                                    </div>
                                    {probe.detail ? (
                                      <div className="space-y-1">
                                        <div
                                          className="text-[11px] font-medium"
                                          style={{ color: "var(--text-muted)" }}
                                        >
                                          说明
                                        </div>
                                        <div
                                          className="break-words leading-relaxed"
                                          style={{
                                            color:
                                              probe.severity === "fail"
                                                ? "var(--status-err-fg)"
                                                : probe.severity === "warn"
                                                  ? "var(--status-warn-fg)"
                                                  : "color-mix(in srgb, var(--text) 85%, transparent)",
                                          }}
                                        >
                                          {probe.detail}
                                        </div>
                                      </div>
                                    ) : null}
                                  </div>
                                  <div className="min-w-0 space-y-1">
                                    <div
                                      className="text-[11px] font-medium"
                                      style={{ color: "var(--text-muted)" }}
                                    >
                                      基线
                                    </div>
                                    <div
                                      className="font-mono-code break-words leading-relaxed"
                                      style={{
                                        color: "color-mix(in srgb, var(--text) 82%, transparent)",
                                      }}
                                    >
                                      {probe.expected || "—"}
                                    </div>
                                  </div>
                                </div>

                                <div
                                  className="flex flex-wrap items-center justify-between gap-2 pt-2 border-t text-[11px] font-mono-code"
                                  style={{
                                    borderColor: "var(--border-subtle)",
                                    color: "var(--text-muted)",
                                  }}
                                >
                                  <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                                    <span>
                                      标识{" "}
                                      <span style={{ color: "var(--text)" }}>{probe.code}</span>
                                    </span>
                                    {probe.affected_hosts.length > 0 ? (
                                      <>
                                        <span>·</span>
                                        <span>
                                          节点{" "}
                                          <span style={{ color: "var(--text)" }}>
                                            {probe.affected_hosts.join(", ")}
                                          </span>
                                        </span>
                                      </>
                                    ) : null}
                                    {probe.fix_kind === "harden_tags" &&
                                    probe.fix_target.length > 0 ? (
                                      <>
                                        <span>·</span>
                                        <span>
                                          加固标签{" "}
                                          <span style={{ color: "var(--text)" }}>
                                            {probe.fix_target.join(", ")}
                                          </span>
                                        </span>
                                      </>
                                    ) : null}
                                  </div>

                                  {isIssue &&
                                  probe.fix_kind === "harden_tags" &&
                                  probe.fix_target.length > 0 ? (
                                    <Button
                                      variant="secondary"
                                      size="sm"
                                      icon={<Wrench size={12} />}
                                      onClick={() => onTriggerHarden(probe.fix_target)}
                                    >
                                      执行加固
                                    </Button>
                                  ) : isIssue && probe.fix_kind === "global_artifacts" ? (
                                    <Button
                                      variant="secondary"
                                      size="sm"
                                      onClick={() => onNavigate("/artifacts")}
                                    >
                                      安装包缓存
                                    </Button>
                                  ) : null}
                                </div>
                              </div>
                            </td>
                          </tr>
                        ) : null}
                      </Fragment>
                    );
                  })}
                </tbody>
              </table>
            </div>
          </div>
        )}
      </section>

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
