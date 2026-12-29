import {
  ArrowRight,
  CheckCircle2,
  Clock,
  Download,
  Loader2,
  Play,
  Plus,
  Server,
  ShieldAlert,
  Trash2,
  Wrench,
  XCircle,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { ApiClientError } from "../../lib/api/client";
import { fetchClusterConfig } from "../../lib/api/clusters";
import {
  HARDEN_TAG_OPTIONS,
  isTerminalJobStatus,
  type CleanupProfile,
  type JobStatus,
  type PlaybookName,
} from "../../lib/api/enums";
import { cancelJobById, fetchClusterJobs, type JobSummary } from "../../lib/api/jobs";
import {
  startPlaybookOperation,
  startPrepHosts,
  type CleanupExtraVars,
} from "../../lib/api/operations";
import { triggerBackupsArchiveDownload } from "../../lib/api/pki";
import { formatDurationMs, formatTimestampMs } from "../../lib/format";
import {
  formatJobTitle,
  formatShortJobId,
  jobStatusBadgeClass,
  jobStatusLabel,
} from "../../lib/jobLabels";
import { buildJobPath } from "../../modules/registry";
import { Button } from "../primitives/Button";
import { Checkbox } from "../primitives/Checkbox";
import { ClusterSelector } from "../primitives/ClusterSelector";
import { ConfirmModal } from "../primitives/ConfirmModal";
import { DataTable, type DataTableColumn } from "../primitives/DataTable";
import { Dialog } from "../primitives/Dialog";
import { StateView } from "../primitives/StateView";
import { Switch } from "../primitives/Switch";
import { useToast } from "../primitives/Toast";

export interface ClusterDeployTabProps {
  clusterId: string;
  clusterName: string;
  onSelectCluster: (clusterId: string) => void;
  onNavigate: (path: string) => void;
  initialHardenTags: string[];
  onConsumeInitialHardenTags: () => void;
}

type DeployMode = "deploy" | "registry" | "addons" | "check" | "prep_hosts";

function isJsonObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function StatusIcon({ status }: { status: JobStatus }) {
  if (status === "succeeded") {
    return <CheckCircle2 size={12} className="shrink-0" />;
  }
  if (status === "failed") {
    return <XCircle size={12} className="shrink-0" />;
  }
  if (status === "running") {
    return <Loader2 size={12} className="shrink-0 animate-spin" />;
  }
  return <Clock size={12} className="shrink-0" />;
}

export function ClusterDeployTab({
  clusterId,
  clusterName,
  onSelectCluster,
  onNavigate,
  initialHardenTags,
  onConsumeInitialHardenTags,
}: ClusterDeployTabProps) {
  const { pushToast } = useToast();

  const [jobs, setJobs] = useState<JobSummary[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [workerHosts, setWorkerHosts] = useState<string[]>([]);
  const [etcdSnapshotDir, setEtcdSnapshotDir] = useState("/var/backups/etcd");
  const [openebsBasePath, setOpenebsBasePath] = useState("/var/openebs/local");

  const [deployOpen, setDeployOpen] = useState(false);
  const [deployMode, setDeployMode] = useState<DeployMode>("deploy");
  const [forksDraft, setForksDraft] = useState("20");
  const [forceReinstall, setForceReinstall] = useState(false);
  const [bestEffortPrep, setBestEffortPrep] = useState(false);
  const [nowMs, setNowMs] = useState(() => Date.now());

  const [hardenOpen, setHardenOpen] = useState(false);
  const [hardenTags, setHardenTags] = useState<Set<string>>(new Set());

  const [scaleOpen, setScaleOpen] = useState(false);
  const [scaleMode, setScaleMode] = useState<"add" | "remove">("add");
  const [scaleAddHosts, setScaleAddHosts] = useState<Set<string>>(new Set());
  const [scaleRemoveHosts, setScaleRemoveHosts] = useState<Set<string>>(new Set());

  const [cleanupOpen, setCleanupOpen] = useState(false);
  const [cleanupProfile, setCleanupProfile] = useState<CleanupProfile>("rtkk");
  const [wipeBackups, setWipeBackups] = useState(false);
  const [wipeStorageData, setWipeStorageData] = useState(false);
  const [purgeDocker, setPurgeDocker] = useState(false);
  const [rebootAfterCleanup, setRebootAfterCleanup] = useState(false);
  const [cleanupPhrase, setCleanupPhrase] = useState("");

  const [confirmAction, setConfirmAction] = useState<"force_deploy" | "scale_remove" | null>(null);
  const [submitting, setSubmitting] = useState(false);

  useEffect(() => {
    if (initialHardenTags.length > 0) {
      setHardenTags(new Set(initialHardenTags));
      setHardenOpen(true);
      onConsumeInitialHardenTags();
    }
  }, [initialHardenTags, onConsumeInitialHardenTags]);

  const loadContext = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const [jobsRes, cfgRes] = await Promise.all([
        fetchClusterJobs(clusterId, { limit: 30 }),
        fetchClusterConfig(clusterId),
      ]);
      setJobs(jobsRes.items);

      const cpSet = new Set(cfgRes.groups["kube_control_plane"] ?? []);
      const etcdSet = new Set(cfgRes.groups["etcd"] ?? []);
      const pureWorkers = (cfgRes.groups["kube_node"] ?? []).filter(
        (h) => !cpSet.has(h) && !etcdSet.has(h),
      );
      setWorkerHosts(pureWorkers);
      setScaleAddHosts((prev) => new Set(Array.from(prev).filter((h) => pureWorkers.includes(h))));
      setScaleRemoveHosts((prev) => new Set(Array.from(prev).filter((h) => pureWorkers.includes(h))));

      const invVars = cfgRes.inventory["vars"];
      const varsObj = isJsonObject(invVars) ? invVars : null;
      const snapRaw = varsObj?.["etcd_snapshot_dir"];
      setEtcdSnapshotDir(
        typeof snapRaw === "string" && snapRaw.trim().length > 0
          ? snapRaw.trim()
          : "/var/backups/etcd",
      );
      const storageRaw = varsObj?.["openebs_base_path"];
      setOpenebsBasePath(
        typeof storageRaw === "string" && storageRaw.trim().length > 0
          ? storageRaw.trim()
          : "/var/openebs/local",
      );
    } catch (err) {
      setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "运维数据加载失败");
    } finally {
      setLoading(false);
    }
  }, [clusterId]);

  useEffect(() => {
    void loadContext();
  }, [loadContext]);

  const hasActiveJobs = useMemo(
    () => jobs.some((j) => !isTerminalJobStatus(j.status)),
    [jobs],
  );

  useEffect(() => {
    if (!hasActiveJobs) {
      return undefined;
    }
    const tick = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(tick);
  }, [hasActiveJobs]);

  const parsedForks = () => {
    const n = Number.parseInt(forksDraft.trim(), 10);
    return Number.isFinite(n) ? Math.min(64, Math.max(1, n)) : 20;
  };

  const triggerRun = async (params: {
    pb: PlaybookName;
    tags?: string[];
    targetHosts?: string[];
    extra?: Record<string, unknown> | CleanupExtraVars;
  }) => {
    setSubmitting(true);
    try {
      const res = await startPlaybookOperation(clusterId, {
        playbook: params.pb,
        tags: params.tags && params.tags.length > 0 ? params.tags : undefined,
        forks: parsedForks(),
        target_hosts:
          params.targetHosts && params.targetHosts.length > 0 ? params.targetHosts : undefined,
        extra_vars: params.extra,
      });
      pushToast("info", `任务已启动 (${res.job_id})`);
      onNavigate(buildJobPath(res.job_id));
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "任务启动失败");
    } finally {
      setSubmitting(false);
    }
  };

  const handleExecuteDeployModal = async () => {
    setDeployOpen(false);
    if (deployMode === "prep_hosts") {
      setSubmitting(true);
      try {
        const res = await startPrepHosts(clusterId, bestEffortPrep);
        pushToast("info", "主机名同步已启动");
        onNavigate(buildJobPath(res.job_id));
      } catch (err) {
        pushToast("error", err instanceof ApiClientError ? err.message : "同步主机名失败");
      } finally {
        setSubmitting(false);
      }
      return;
    }
    if (deployMode === "check") {
      await triggerRun({ pb: "deploy", tags: ["check"] });
      return;
    }
    if (deployMode === "registry") {
      await triggerRun({ pb: "deploy", tags: ["registry"] });
      return;
    }
    if (deployMode === "addons") {
      await triggerRun({ pb: "deploy", tags: ["cni", "addons"] });
      return;
    }
    if (forceReinstall) {
      setConfirmAction("force_deploy");
      return;
    }
    await triggerRun({ pb: "deploy" });
  };

  const openCleanupDialog = () => {
    setCleanupProfile("rtkk");
    setWipeBackups(false);
    setWipeStorageData(false);
    setPurgeDocker(false);
    setRebootAfterCleanup(false);
    setCleanupPhrase("");
    setCleanupOpen(true);
  };

  const handleCleanupSubmit = async () => {
    if (cleanupPhrase.trim() !== "CLEANUP") {
      return;
    }
    const extraVars: CleanupExtraVars = {
      cleanup_profile: cleanupProfile,
      wipe_backups: wipeBackups,
      wipe_storage_data: wipeStorageData,
      purge_docker: cleanupProfile === "universal" ? purgeDocker : false,
      reboot_after_cleanup: rebootAfterCleanup,
    };
    setCleanupOpen(false);
    await triggerRun({ pb: "cleanup", extra: extraVars });
  };

  const handleConfirmAction = () => {
    const mode = confirmAction;
    setConfirmAction(null);
    if (mode === "force_deploy") {
      void triggerRun({ pb: "deploy", extra: { force_reinstall: true } });
    } else if (mode === "scale_remove") {
      void triggerRun({ pb: "scale-remove", targetHosts: Array.from(scaleRemoveHosts) });
    }
  };

  const handleCancelJob = async (jobId: string) => {
    try {
      await cancelJobById(jobId);
      pushToast("info", "已发送取消信号");
      await loadContext();
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "取消任务失败");
    }
  };

  const runningJob = jobs.find((j) => !isTerminalJobStatus(j.status)) ?? null;

  const columns: DataTableColumn<JobSummary>[] = [
    {
      key: "title",
      header: "任务",
      render: (row) => (
        <div className="min-w-0 py-0.5">
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => onNavigate(buildJobPath(row.id))}
              className="text-xs font-semibold hover:underline cursor-pointer text-left truncate"
              style={{ color: "var(--text)" }}
            >
              {formatJobTitle(row.kind, row.title)}
            </button>
            <span
              className="text-[11px] font-mono-code tabular-nums shrink-0"
              style={{ color: "var(--text-muted)" }}
              title={row.id}
            >
              #{formatShortJobId(row.id)}
            </span>
          </div>
          {row.status === "failed" && row.error ? (
            <div
              className="text-[11px] truncate max-w-md mt-0.5"
              style={{ color: "var(--status-err-fg)" }}
              title={row.error}
            >
              {row.error}
            </div>
          ) : null}
        </div>
      ),
    },
    {
      key: "status",
      header: "状态",
      widthClass: "whitespace-nowrap",
      render: (row) => (
        <span className={jobStatusBadgeClass(row.status)}>
          <StatusIcon status={row.status} />
          <span>{jobStatusLabel(row.status)}</span>
        </span>
      ),
    },
    {
      key: "created",
      header: "开始时间",
      tabularNums: true,
      widthClass: "whitespace-nowrap",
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
      widthClass: "whitespace-nowrap",
      render: (row) => {
        const start = row.started_at_ms ?? row.created_at_ms;
        const dur = row.finished_at_ms
          ? Math.max(0, row.finished_at_ms - start)
          : !isTerminalJobStatus(row.status)
            ? Math.max(0, nowMs - start)
            : null;
        return (
          <span className="font-mono-code text-xs" style={{ color: "var(--text-muted)" }}>
            {formatDurationMs(dur)}
          </span>
        );
      },
    },
    {
      key: "actions",
      header: "操作",
      align: "right",
      widthClass: "whitespace-nowrap",
      render: (row) => (
        <div className="inline-flex items-center justify-end gap-1">
          <button
            type="button"
            onClick={() => onNavigate(buildJobPath(row.id))}
            className="px-2.5 h-7 rounded-md text-xs font-medium cursor-pointer transition-colors rtkk-btn-ghost shrink-0"
            style={{ color: "var(--xblue)" }}
          >
            查看
          </button>
          {!isTerminalJobStatus(row.status) ? (
            <Button
              variant="danger"
              size="sm"
              icon={<XCircle size={12} />}
              onClick={() => void handleCancelJob(row.id)}
            >
              取消
            </Button>
          ) : null}
        </div>
      ),
    },
  ];

  const actionButtons = (
    <>
      <Button
        variant="danger"
        size="sm"
        data-testid="deploy-cleanup-btn"
        icon={<ShieldAlert size={13} />}
        disabled={submitting}
        onClick={openCleanupDialog}
      >
        清理集群
      </Button>
      <span
        aria-hidden="true"
        className="hidden sm:block h-4 w-px mx-0.5 shrink-0"
        style={{ backgroundColor: "var(--border)" }}
      />
      <Button
        variant="secondary"
        size="sm"
        icon={<Wrench size={13} />}
        disabled={submitting}
        onClick={() => setHardenOpen(true)}
      >
        优化加固
      </Button>
      <Button
        variant="secondary"
        size="sm"
        icon={<Server size={13} />}
        disabled={submitting}
        onClick={() => setScaleOpen(true)}
      >
        扩缩容
      </Button>
      <Button
        variant="primary"
        size="sm"
        icon={<Play size={13} />}
        disabled={submitting}
        onClick={() => {
          setDeployMode("deploy");
          setForceReinstall(false);
          setDeployOpen(true);
        }}
      >
        部署集群
      </Button>
    </>
  );

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2 min-w-0">
          <ClusterSelector clusterId={clusterId} onSelect={onSelectCluster} />
          <span className="text-xs font-mono-code tabular-nums shrink-0" style={{ color: "var(--text-muted)" }}>
            共 {jobs.length} 条记录
          </span>
        </div>
        <div className="flex flex-wrap items-center gap-1.5 shrink-0">{actionButtons}</div>
      </div>

      {runningJob ? (
        <div
          className="park-card px-4 py-3 flex flex-wrap items-center justify-between gap-3 text-xs"
          style={{ borderColor: "color-mix(in srgb, var(--xblue) 45%, transparent)" }}
        >
          <div className="flex items-center gap-2 min-w-0">
            <Loader2 size={14} className="animate-spin shrink-0" style={{ color: "var(--xblue)" }} />
            <span className="font-semibold truncate">
              {formatJobTitle(runningJob.kind, runningJob.title)}
            </span>
            <span className="font-mono-code tabular-nums" style={{ color: "var(--text-muted)" }}>
              #{formatShortJobId(runningJob.id)}
            </span>
          </div>
          <Button
            variant="primary"
            size="sm"
            icon={<ArrowRight size={13} />}
            onClick={() => onNavigate(buildJobPath(runningJob.id))}
          >
            实时进度
          </Button>
        </div>
      ) : null}

      <StateView loading={loading} error={error} onRetry={() => void loadContext()}>
        <DataTable
          rows={jobs}
          getRowKey={(j) => j.id}
          columns={columns}
          emptyText="暂无集群运维任务"
        />
      </StateView>

      <Dialog
        open={deployOpen}
        onOpenChange={setDeployOpen}
        title={`部署集群 · ${clusterName}`}
        footer={
          <>
            <Button variant="secondary" disabled={submitting} onClick={() => setDeployOpen(false)}>
              取消
            </Button>
            <Button
              variant="primary"
              icon={<Play size={13} />}
              disabled={submitting}
              onClick={() => void handleExecuteDeployModal()}
            >
              开始执行
            </Button>
          </>
        }
      >
        <div className="space-y-4">
          <div className="space-y-1.5">
            <div className="text-xs font-medium">执行模式</div>
            <div className="flex flex-wrap gap-1.5">
              {(
                [
                  { id: "deploy", label: "完整部署" },
                  { id: "registry", label: "同步私库配置" },
                  { id: "addons", label: "更新网络与插件" },
                  { id: "check", label: "仅环境预检" },
                  { id: "prep_hosts", label: "同步主机名" },
                ] as const
              ).map((m) => (
                <button
                  key={m.id}
                  type="button"
                  data-active={deployMode === m.id ? "true" : "false"}
                  onClick={() => setDeployMode(m.id)}
                  className="rtkk-chip h-7 px-3 text-xs"
                >
                  {m.label}
                </button>
              ))}
            </div>
            {deployMode === "deploy" ? (
              <p className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                网段、VIP、Kubernetes 版本与证书期限需重建或走证书续期，不通过重跑热改。
              </p>
            ) : deployMode === "registry" ? (
              <p className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                同步 containerd 配置与私库镜像规则，仅在 config.toml 变更时逐节点重启 containerd。
              </p>
            ) : deployMode === "addons" ? (
              <p className="text-[11px]" style={{ color: "var(--text-muted)" }}>
                应用 CNI、核心插件与自定义清单，仅在 Cilium 清单变更时滚动重启。
              </p>
            ) : null}
          </div>

          {deployMode !== "prep_hosts" ? (
            <div>
              <label htmlFor="deploy-forks-input" className="block mb-1 text-xs font-medium">
                并发节点数
              </label>
              <input
                id="deploy-forks-input"
                type="number"
                min={1}
                max={64}
                value={forksDraft}
                onChange={(e) => setForksDraft(e.target.value)}
                onBlur={() => setForksDraft(String(parsedForks()))}
                placeholder="20"
                className="park-input tabular-nums font-mono-code"
              />
            </div>
          ) : (
            <Switch
              checked={bestEffortPrep}
              onChange={setBestEffortPrep}
              label="容忍离线节点"
              description="跳过当前不可达节点继续同步其余主机"
            />
          )}

          {deployMode === "deploy" ? (
            <Switch
              checked={forceReinstall}
              onChange={setForceReinstall}
              label="强制重装组件"
              description="高危：重新初始化集群组件（执行前需二次输入确认）"
            />
          ) : null}
        </div>
      </Dialog>

      <Dialog
        open={hardenOpen}
        onOpenChange={setHardenOpen}
        title={`优化加固 · ${clusterName}`}
        footer={
          <>
            <Button variant="secondary" disabled={submitting} onClick={() => setHardenOpen(false)}>
              取消
            </Button>
            <Button
              variant="primary"
              icon={<Wrench size={13} />}
              disabled={submitting}
              onClick={() => {
                setHardenOpen(false);
                void triggerRun({ pb: "harden", tags: Array.from(hardenTags) });
              }}
            >
              开始加固
            </Button>
          </>
        }
      >
        <div className="space-y-3">
          <div className="text-xs" style={{ color: "var(--text-muted)" }}>
            留空执行全量滚动加固；勾选指定项仅收敛对应基线。
          </div>
          <div className="grid grid-cols-2 gap-2.5">
            {HARDEN_TAG_OPTIONS.map((item) => (
              <Checkbox
                key={item.value}
                checked={hardenTags.has(item.value)}
                label={item.label}
                onChange={(checked) => {
                  setHardenTags((prev) => {
                    const next = new Set(prev);
                    if (checked) {
                      next.add(item.value);
                    } else {
                      next.delete(item.value);
                    }
                    return next;
                  });
                }}
              />
            ))}
          </div>
        </div>
      </Dialog>

      <Dialog
        open={scaleOpen}
        onOpenChange={setScaleOpen}
        title={`节点扩缩容 · ${clusterName}`}
        footer={
          <>
            <Button variant="secondary" disabled={submitting} onClick={() => setScaleOpen(false)}>
              取消
            </Button>
            {scaleMode === "add" ? (
              <Button
                variant="primary"
                icon={<Plus size={13} />}
                disabled={submitting || workerHosts.length === 0}
                onClick={() => {
                  setScaleOpen(false);
                  void triggerRun({ pb: "scale-add", targetHosts: Array.from(scaleAddHosts) });
                }}
              >
                扩容节点
              </Button>
            ) : (
              <Button
                variant="danger"
                icon={<Trash2 size={13} />}
                disabled={submitting || scaleRemoveHosts.size === 0}
                onClick={() => {
                  setScaleOpen(false);
                  setConfirmAction("scale_remove");
                }}
              >
                缩容节点
              </Button>
            )}
          </>
        }
      >
        <div className="space-y-4">
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              data-active={scaleMode === "add" ? "true" : "false"}
              onClick={() => setScaleMode("add")}
              className="rtkk-chip h-7 px-3 text-xs"
            >
              扩容节点
            </button>
            <button
              type="button"
              data-active={scaleMode === "remove" ? "true" : "false"}
              onClick={() => setScaleMode("remove")}
              className="rtkk-chip h-7 px-3 text-xs"
            >
              缩容节点
            </button>
          </div>

          {workerHosts.length === 0 ? (
            <div className="py-6 text-center text-xs" style={{ color: "var(--text-muted)" }}>
              当前拓扑暂无纯 Worker 节点
            </div>
          ) : (
            <div className="space-y-2">
              <div className="text-xs" style={{ color: "var(--text-muted)" }}>
                {scaleMode === "add"
                  ? "勾选待加入的 Worker 节点（不勾选则对全部纯 Worker 执行）："
                  : "勾选待驱逐并移除的 Worker 节点："}
              </div>
              <div className="grid grid-cols-2 gap-2 max-h-48 overflow-y-auto p-1">
                {workerHosts.map((host) => {
                  const targetSet = scaleMode === "add" ? scaleAddHosts : scaleRemoveHosts;
                  const setter = scaleMode === "add" ? setScaleAddHosts : setScaleRemoveHosts;
                  return (
                    <Checkbox
                      key={host}
                      checked={targetSet.has(host)}
                      label={host}
                      onChange={(checked) => {
                        setter((prev) => {
                          const next = new Set(prev);
                          if (checked) {
                            next.add(host);
                          } else {
                            next.delete(host);
                          }
                          return next;
                        });
                      }}
                    />
                  );
                })}
              </div>
            </div>
          )}
        </div>
      </Dialog>

      <ConfirmModal
        open={confirmAction === "scale_remove"}
        onOpenChange={(open) => {
          if (!open) {
            setConfirmAction(null);
          }
        }}
        title="缩容节点"
        consequence={
          <div className="space-y-2">
            <div>将依次执行驱逐 Pod（drain）、从集群移除节点并重置节点组件：</div>
            <div className="flex flex-wrap gap-1.5">
              {Array.from(scaleRemoveHosts).map((h) => (
                <span key={h} className="park-badge font-mono-code">
                  {h}
                </span>
              ))}
            </div>
          </div>
        }
        cancelLabel="取消"
        confirmLabel="缩容"
        danger
        busy={submitting}
        onConfirm={handleConfirmAction}
      />

      <ConfirmModal
        open={confirmAction === "force_deploy"}
        onOpenChange={(open) => {
          if (!open) {
            setConfirmAction(null);
          }
        }}
        title="强制重装"
        consequence={
          <div className="space-y-2">
            <div>
              将在集群节点重置组件并清理{" "}
              <code className="font-mono-code">/var/lib/etcd</code> 持久化数据，操作不可逆。
            </div>
            <div>
              <Button
                variant="secondary"
                size="sm"
                icon={<Download size={13} />}
                onClick={() => triggerBackupsArchiveDownload(clusterId)}
              >
                下载归档
              </Button>
            </div>
          </div>
        }
        requiredPhrase="CLEANUP"
        cancelLabel="取消"
        confirmLabel="强制重装"
        danger
        busy={submitting}
        onConfirm={handleConfirmAction}
      />

      <Dialog
        open={cleanupOpen}
        onOpenChange={setCleanupOpen}
        title={`清理集群 · ${clusterName}`}
        maxWidthClass="max-w-xl"
        footer={
          <>
            <Button variant="secondary" disabled={submitting} onClick={() => setCleanupOpen(false)}>
              取消
            </Button>
            <Button
              variant="danger"
              disabled={submitting || cleanupPhrase.trim() !== "CLEANUP"}
              onClick={() => void handleCleanupSubmit()}
            >
              清理集群
            </Button>
          </>
        }
      >
        <div className="space-y-3.5 w-full">
          <div
            className="flex flex-wrap items-center justify-between gap-2 rounded-lg border px-3 py-2"
            style={{ borderColor: "var(--border-subtle)", backgroundColor: "var(--surface)" }}
          >
            <p className="text-xs leading-relaxed min-w-0 flex-1" style={{ color: "var(--text)" }}>
              卸载节点 K8s、Etcd、Cilium 并复位网络；未勾选的备份、持久卷与{" "}
              <code className="font-mono-code">custom/*</code> 证书默认保留。
            </p>
            <Button
              variant="secondary"
              size="sm"
              icon={<Download size={13} />}
              onClick={() => triggerBackupsArchiveDownload(clusterId)}
            >
              下载归档
            </Button>
          </div>

          <div className="space-y-1.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-xs font-medium" style={{ color: "var(--text)" }}>
                清理模式
              </span>
              <div className="flex flex-wrap gap-1.5">
                <button
                  type="button"
                  data-active={cleanupProfile === "rtkk" ? "true" : "false"}
                  onClick={() => {
                    setCleanupProfile("rtkk");
                    setPurgeDocker(false);
                  }}
                  className="rtkk-chip h-7 px-3 text-xs"
                >
                  标准模式
                </button>
                <button
                  type="button"
                  data-active={cleanupProfile === "universal" ? "true" : "false"}
                  onClick={() => setCleanupProfile("universal")}
                  className="rtkk-chip h-7 px-3 text-xs"
                >
                  通用模式
                </button>
              </div>
            </div>
            <p className="text-[11px]" style={{ color: "var(--text-muted)" }}>
              {cleanupProfile === "rtkk"
                ? "清理 RTKK 托管组件、eBPF 挂载与路由，保留宿主机 Docker。"
                : "额外卸载 K3s/RKE2/MicroK8s、dpkg K8s 包、CRI-O 与其他 CNI 残留。"}
            </p>
          </div>

          <div className="space-y-1.5">
            <div className="text-xs font-medium" style={{ color: "var(--text)" }}>
              额外清理项
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2 w-full">
              <Checkbox
                card
                checked={wipeBackups}
                onChange={setWipeBackups}
                label="快照备份"
                description={`清除 ${etcdSnapshotDir} 与平台托管加密备份`}
              />
              <Checkbox
                card
                checked={wipeStorageData}
                onChange={setWipeStorageData}
                label="持久存储"
                description={
                  cleanupProfile === "universal"
                    ? `清除 ${openebsBasePath} 及 Longhorn/Rook 卷目录`
                    : `清除本地持久卷目录 ${openebsBasePath}`
                }
              />
              {cleanupProfile === "universal" ? (
                <Checkbox
                  card
                  checked={purgeDocker}
                  onChange={setPurgeDocker}
                  label="宿主容器"
                  description="停止 Docker 并清空 /var/lib/docker 与 /etc/docker"
                />
              ) : null}
              <Checkbox
                card
                checked={rebootAfterCleanup}
                onChange={setRebootAfterCleanup}
                label="自动重启"
                description="洁净验收通过后延迟 5s 重启节点"
              />
            </div>
          </div>

          <div>
            <label
              htmlFor="cleanup-confirm-phrase"
              className="block mb-1.5 text-xs font-medium"
              style={{ color: "var(--text)" }}
            >
              确认口令
            </label>
            <input
              id="cleanup-confirm-phrase"
              type="text"
              value={cleanupPhrase}
              onChange={(e) => setCleanupPhrase(e.target.value)}
              placeholder="CLEANUP"
              autoComplete="off"
              className="park-input font-mono-code"
            />
          </div>
        </div>
      </Dialog>
    </div>
  );
}
