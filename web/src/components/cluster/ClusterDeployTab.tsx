import {
  ArrowRight,
  Download,
  Loader2,
  MoreHorizontal,
  Play,
  Plus,
  RefreshCw,
  Server,
  ShieldAlert,
  Trash2,
  Wrench,
  XCircle,
} from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { ApiClientError } from "../../lib/api/client";
import { fetchClusterConfig } from "../../lib/api/clusters";
import {
  HARDEN_TAG_OPTIONS,
  isTerminalJobStatus,
  type JobStatus,
  type PlaybookName,
} from "../../lib/api/enums";
import { cancelJobById, fetchClusterJobs, type JobSummary } from "../../lib/api/jobs";
import { startPlaybookOperation, startPrepHosts } from "../../lib/api/operations";
import { triggerBackupsArchiveDownload } from "../../lib/api/pki";
import { formatDurationMs, formatTimestampMs } from "../../lib/format";
import { buildJobPath } from "../../modules/registry";
import { Button, IconButton } from "../primitives/Button";
import { Checkbox } from "../primitives/Checkbox";
import { ConfirmModal } from "../primitives/ConfirmModal";
import { DataTable, type DataTableColumn } from "../primitives/DataTable";
import { Dialog } from "../primitives/Dialog";
import { DropdownMenu } from "../primitives/DropdownMenu";
import { StateView } from "../primitives/StateView";
import { Switch } from "../primitives/Switch";
import { useToast } from "../primitives/Toast";

export interface ClusterDeployTabProps {
  clusterId: string;
  onNavigate: (path: string) => void;
  initialHardenTags: string[];
  onConsumeInitialHardenTags: () => void;
}

type DeployMode = "deploy" | "registry" | "addons" | "check" | "prep_hosts";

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

export function ClusterDeployTab({
  clusterId,
  onNavigate,
  initialHardenTags,
  onConsumeInitialHardenTags,
}: ClusterDeployTabProps) {
  const { pushToast } = useToast();

  const [jobs, setJobs] = useState<JobSummary[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [workerHosts, setWorkerHosts] = useState<string[]>([]);

  const [deployOpen, setDeployOpen] = useState(false);
  const [deployMode, setDeployMode] = useState<DeployMode>("deploy");
  const [forks, setForks] = useState(20);
  const [forceReinstall, setForceReinstall] = useState(false);
  const [bestEffortPrep, setBestEffortPrep] = useState(false);

  const [hardenOpen, setHardenOpen] = useState(false);
  const [hardenTags, setHardenTags] = useState<Set<string>>(new Set());

  const [scaleOpen, setScaleOpen] = useState(false);
  const [scaleMode, setScaleMode] = useState<"add" | "remove">("add");
  const [scaleAddHosts, setScaleAddHosts] = useState<Set<string>>(new Set());
  const [scaleRemoveHosts, setScaleRemoveHosts] = useState<Set<string>>(new Set());

  const [confirmAction, setConfirmAction] = useState<
    "cleanup" | "force_deploy" | "scale_remove" | null
  >(null);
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
    } catch (err) {
      setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "运维数据加载失败");
    } finally {
      setLoading(false);
    }
  }, [clusterId]);

  useEffect(() => {
    void loadContext();
  }, [loadContext]);

  const triggerRun = async (params: {
    pb: PlaybookName;
    tags?: string[];
    targetHosts?: string[];
    extra?: Record<string, unknown>;
  }) => {
    setSubmitting(true);
    try {
      const res = await startPlaybookOperation(clusterId, {
        playbook: params.pb,
        tags: params.tags && params.tags.length > 0 ? params.tags : undefined,
        forks,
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

  const handleConfirmAction = () => {
    const mode = confirmAction;
    setConfirmAction(null);
    if (mode === "cleanup") {
      void triggerRun({ pb: "cleanup" });
    } else if (mode === "force_deploy") {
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
      key: "id",
      header: "任务 ID",
      tabularNums: true,
      render: (row) => (
        <button
          type="button"
          onClick={() => onNavigate(buildJobPath(row.id))}
          className="font-mono-code text-xs hover:underline cursor-pointer"
          style={{ color: "var(--xblue)" }}
        >
          {row.id}
        </button>
      ),
    },
    {
      key: "title",
      header: "任务名称",
      render: (row) => <span className="font-medium text-xs">{row.title || row.kind}</span>,
    },
    {
      key: "status",
      header: "状态",
      render: (row) => (
        <span
          className={`park-badge ${
            row.status === "failed"
              ? "park-badge-err"
              : row.status === "succeeded"
                ? "park-badge-ok"
                : row.status === "running"
                  ? "park-badge-blue"
                  : ""
          }`}
        >
          {jobStatusLabel(row.status)}
        </span>
      ),
    },
    {
      key: "created",
      header: "创建时间",
      tabularNums: true,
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
      render: (row) => {
        const dur =
          row.started_at_ms && row.finished_at_ms ? row.finished_at_ms - row.started_at_ms : null;
        return <span className="font-mono-code text-xs">{formatDurationMs(dur)}</span>;
      },
    },
    {
      key: "actions",
      header: "操作",
      align: "right",
      render: (row) => (
        <div className="inline-flex items-center justify-end gap-1">
          <button
            type="button"
            onClick={() => onNavigate(buildJobPath(row.id))}
            className="px-2 h-6 rounded-md text-xs font-medium cursor-pointer transition-colors rtkk-btn-ghost"
            style={{ color: "var(--xblue)" }}
          >
            详情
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

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-sm font-semibold">集群运维记录</span>

        <div className="flex flex-wrap items-center gap-1.5">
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
          <DropdownMenu
            trigger={
              <IconButton size="sm" aria-label="更多运维操作" title="更多运维操作">
                <MoreHorizontal size={14} />
              </IconButton>
            }
            items={[
              {
                key: "cleanup",
                label: "清理集群",
                icon: <ShieldAlert size={13} />,
                danger: true,
                disabled: submitting,
                onSelect: () => setConfirmAction("cleanup"),
              },
            ]}
          />
          <IconButton size="sm" aria-label="刷新" title="刷新" onClick={() => void loadContext()}>
            <RefreshCw size={13} />
          </IconButton>
        </div>
      </div>

      {runningJob ? (
        <div
          className="park-card px-4 py-3 flex flex-wrap items-center justify-between gap-3 text-xs"
          style={{ borderColor: "color-mix(in srgb, var(--xblue) 45%, transparent)" }}
        >
          <div className="flex items-center gap-2 min-w-0">
            <Loader2 size={14} className="animate-spin shrink-0" style={{ color: "var(--xblue)" }} />
            <span className="font-semibold truncate">{runningJob.title || runningJob.kind}</span>
            <span className="font-mono-code" style={{ color: "var(--text-muted)" }}>
              {runningJob.id}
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
        title="部署集群"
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
              <p className="text-[11px] text-[var(--color-text-muted)]">
                网段、VIP、Kubernetes 版本与证书期限需重建或走证书续期，不通过重跑热改。
              </p>
            ) : deployMode === "registry" ? (
              <p className="text-[11px] text-[var(--color-text-muted)]">
                同步 containerd 配置与私库镜像规则，仅在 config.toml 变更时逐节点重启 containerd。
              </p>
            ) : deployMode === "addons" ? (
              <p className="text-[11px] text-[var(--color-text-muted)]">
                应用 CNI、核心插件与自定义清单，仅在 Cilium 清单变更时滚动重启。
              </p>
            ) : null}
          </div>

          {deployMode !== "prep_hosts" ? (
            <div>
              <label htmlFor="deploy-forks-input" className="block mb-1 text-xs font-medium">
                并发节点数 (forks)
              </label>
              <input
                id="deploy-forks-input"
                type="number"
                min={1}
                max={64}
                value={forks}
                onChange={(e) => setForks(Math.max(1, Number.parseInt(e.target.value || "20", 10)))}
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
        title="优化加固"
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
                label={item.value}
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
        title="节点扩缩容"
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
        open={confirmAction === "cleanup" || confirmAction === "force_deploy"}
        onOpenChange={(open) => {
          if (!open) {
            setConfirmAction(null);
          }
        }}
        title={confirmAction === "cleanup" ? "清理集群" : "强制重装"}
        consequence={
          <div className="space-y-2">
            <div>
              将在集群节点执行 <code className="font-mono-code">kubeadm reset</code> 并清理{" "}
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
        confirmLabel={confirmAction === "cleanup" ? "清理集群" : "强制重装"}
        danger
        busy={submitting}
        onConfirm={handleConfirmAction}
      />
    </div>
  );
}
