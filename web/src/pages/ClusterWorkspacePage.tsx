import { ArrowLeft, Copy, Download, MoreHorizontal, Trash2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { ClusterCertsTab } from "../components/cluster/ClusterCertsTab";
import { ClusterConfigTab } from "../components/cluster/ClusterConfigTab";
import { ClusterDeployTab } from "../components/cluster/ClusterDeployTab";
import { ClusterOverviewTab } from "../components/cluster/ClusterOverviewTab";
import { Button, IconButton } from "../components/primitives/Button";
import { DropdownMenu } from "../components/primitives/DropdownMenu";
import { PageToolbar } from "../components/primitives/PageToolbar";
import { StateView } from "../components/primitives/StateView";
import { Tabs } from "../components/primitives/Tabs";
import { useActiveCluster } from "../hooks/useActiveCluster";
import { triggerClusterConfigExport } from "../lib/api/clusters";
import { clusterStatusLabel } from "../lib/api/enums";
import { buildClusterPath, buildJobPath, type ClusterWorkspaceTab } from "../modules/registry";

export interface ClusterWorkspacePageProps {
  clusterId: string;
  activeTab: ClusterWorkspaceTab;
  onNavigate: (path: string) => void;
}

function statusBadgeClass(status: string): string {
  switch (status) {
    case "healthy":
      return "park-badge park-badge-ok";
    case "degraded":
      return "park-badge park-badge-warn";
    case "error":
      return "park-badge park-badge-err";
    case "configured":
      return "park-badge park-badge-blue";
    default:
      return "park-badge";
  }
}

export function ClusterWorkspacePage({
  clusterId,
  activeTab,
  onNavigate,
}: ClusterWorkspacePageProps) {
  const { clusters, loading, refreshClusters, setCloneTarget, setDeleteTarget } = useActiveCluster();
  const [pendingHardenTags, setPendingHardenTags] = useState<string[]>([]);

  const cluster = clusters.find((c) => c.id === clusterId) ?? null;

  useEffect(() => {
    if (!loading && !cluster) {
      void refreshClusters();
    }
  }, [loading, cluster, refreshClusters]);

  const handleClusterMutated = useCallback(async () => {
    await refreshClusters(clusterId);
  }, [refreshClusters, clusterId]);

  if (!loading && !cluster) {
    return (
      <div className="flex-1 flex flex-col w-full min-w-0">
        <StateView
          loading={false}
          error={null}
          empty
          emptyTitle="集群不存在或已被删除"
          emptyActionLabel="返回集群列表"
          onEmptyAction={() => onNavigate("/clusters")}
        >
          {null}
        </StateView>
      </div>
    );
  }

  return (
    <div className="space-y-4 w-full min-w-0 flex-1 flex flex-col">
      <PageToolbar
        left={
          <div className="flex flex-wrap items-center gap-2.5 min-w-0">
            <Button
              variant="ghost"
              size="sm"
              icon={<ArrowLeft size={14} />}
              onClick={() => onNavigate("/clusters")}
            >
              集群列表
            </Button>
            {cluster ? (
              <>
                <span className="text-sm font-semibold truncate">{cluster.name}</span>
                <span className={statusBadgeClass(cluster.status)}>
                  {clusterStatusLabel(cluster.status)}
                </span>
                <span
                  className="text-xs font-mono-code tabular-nums"
                  style={{ color: "var(--text-muted)" }}
                >
                  r{cluster.current_revision}
                </span>
              </>
            ) : null}
          </div>
        }
        right={
          cluster ? (
            <>
              <Button
                variant="secondary"
                size="sm"
                icon={<Download size={13} />}
                onClick={() => triggerClusterConfigExport(cluster.id, "yaml")}
              >
                导出 YAML
              </Button>
              <DropdownMenu
                trigger={
                  <IconButton size="sm" aria-label="集群操作" title="集群操作">
                    <MoreHorizontal size={14} />
                  </IconButton>
                }
                items={[
                  {
                    key: "clone",
                    label: "克隆集群",
                    icon: <Copy size={13} />,
                    onSelect: () => setCloneTarget(cluster),
                  },
                  {
                    key: "delete",
                    label: "删除集群",
                    icon: <Trash2 size={13} />,
                    danger: true,
                    dividerBefore: true,
                    onSelect: () => setDeleteTarget(cluster),
                  },
                ]}
              />
            </>
          ) : null
        }
      />

      <StateView loading={loading && !cluster} error={null}>
        {cluster ? (
          <Tabs
            value={activeTab}
            onChange={(next) =>
              onNavigate(buildClusterPath(cluster.id, next as ClusterWorkspaceTab))
            }
            items={[
              {
                value: "overview",
                label: "概览与巡检",
                content: (
                  <ClusterOverviewTab
                    cluster={cluster}
                    onClusterMutated={handleClusterMutated}
                    onTriggerHarden={(tags) => {
                      setPendingHardenTags(tags);
                      onNavigate(buildClusterPath(cluster.id, "deploy"));
                    }}
                  />
                ),
              },
              {
                value: "config",
                label: "集群配置",
                content: (
                  <ClusterConfigTab
                    clusterId={cluster.id}
                    onClusterMutated={handleClusterMutated}
                  />
                ),
              },
              {
                value: "deploy",
                label: "部署运维",
                content: (
                  <ClusterDeployTab
                    clusterId={cluster.id}
                    onNavigate={onNavigate}
                    initialHardenTags={pendingHardenTags}
                    onConsumeInitialHardenTags={() => setPendingHardenTags([])}
                  />
                ),
              },
              {
                value: "certs",
                label: "证书与备份",
                content: (
                  <ClusterCertsTab
                    cluster={cluster}
                    onRenewStarted={(jobId) => onNavigate(buildJobPath(jobId))}
                  />
                ),
              },
            ]}
          />
        ) : null}
      </StateView>
    </div>
  );
}
