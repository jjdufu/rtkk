import { Copy, Download, MoreHorizontal, Trash2 } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { ClusterCertsTab } from "../components/cluster/ClusterCertsTab";
import { ClusterConfigTab } from "../components/cluster/ClusterConfigTab";
import { ClusterDeployTab } from "../components/cluster/ClusterDeployTab";
import { ClusterOverviewTab } from "../components/cluster/ClusterOverviewTab";
import { Button, IconButton } from "../components/primitives/Button";
import { DropdownMenu } from "../components/primitives/DropdownMenu";
import { NoClusterEmptyState } from "../components/primitives/NoClusterEmptyState";
import { StateView } from "../components/primitives/StateView";
import { useActiveCluster } from "../hooks/useActiveCluster";
import { triggerClusterConfigExport } from "../lib/api/clusters";
import { useTopBarSlot } from "../lib/topbarContext";
import { buildClusterPath, buildJobPath, type ClusterWorkspaceTab } from "../modules/registry";

export interface ClusterWorkspacePageProps {
  clusterId: string | null;
  activeTab: ClusterWorkspaceTab;
  onNavigate: (path: string) => void;
}

export function ClusterWorkspacePage({
  clusterId,
  activeTab,
  onNavigate,
}: ClusterWorkspacePageProps) {
  const { clusters, loading, refreshClusters, setCloneTarget, setDeleteTarget } =
    useActiveCluster();
  const [pendingHardenTags, setPendingHardenTags] = useState<string[]>([]);

  const cluster = clusterId ? (clusters.find((c) => c.id === clusterId) ?? null) : null;

  useEffect(() => {
    if (!loading && clusterId && !cluster) {
      void refreshClusters();
    }
  }, [loading, clusterId, cluster, refreshClusters]);

  const handleClusterMutated = useCallback(async () => {
    await refreshClusters(clusterId ?? undefined);
  }, [refreshClusters, clusterId]);

  const topBarSlot = useMemo(
    () =>
      cluster
        ? {
            right: (
              <>
                <Button
                  variant="secondary"
                  size="sm"
                  icon={<Download size={13} />}
                  className="hidden sm:inline-flex"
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
                      key: "export",
                      label: "导出 YAML",
                      icon: <Download size={13} />,
                      onSelect: () => triggerClusterConfigExport(cluster.id, "yaml"),
                    },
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
            ),
          }
        : null,
    [cluster, setCloneTarget, setDeleteTarget],
  );

  useTopBarSlot(topBarSlot);

  if (!loading && clusters.length === 0) {
    return (
      <div className="flex-1 flex flex-col w-full min-w-0">
        <NoClusterEmptyState />
      </div>
    );
  }

  if (!loading && clusterId && !cluster) {
    return (
      <div className="flex-1 flex flex-col w-full min-w-0">
        <StateView
          loading={false}
          error={null}
          empty
          emptyTitle="集群不存在或已被删除"
          emptyActionLabel="返回集群管理"
          onEmptyAction={() => onNavigate("/clusters")}
        >
          {null}
        </StateView>
      </div>
    );
  }

  return (
    <div className="space-y-3 w-full min-w-0 flex-1 flex flex-col">
      <StateView loading={loading && !cluster} error={null}>
        {cluster ? (
          activeTab === "overview" ? (
            <ClusterOverviewTab
              cluster={cluster}
              onNavigate={onNavigate}
              onClusterMutated={handleClusterMutated}
              onTriggerHarden={(tags) => {
                setPendingHardenTags(tags);
                onNavigate(buildClusterPath(cluster.id, "deploy"));
              }}
            />
          ) : activeTab === "nodes" ? (
            <ClusterConfigTab
              clusterId={cluster.id}
              view="nodes"
              onClusterMutated={handleClusterMutated}
            />
          ) : activeTab === "config" ? (
            <ClusterConfigTab
              clusterId={cluster.id}
              view="config"
              onClusterMutated={handleClusterMutated}
            />
          ) : activeTab === "deploy" ? (
            <ClusterDeployTab
              clusterId={cluster.id}
              clusterName={cluster.name}
              onNavigate={onNavigate}
              initialHardenTags={pendingHardenTags}
              onConsumeInitialHardenTags={() => setPendingHardenTags([])}
            />
          ) : (
            <ClusterCertsTab
              cluster={cluster}
              onRenewStarted={(jobId) => onNavigate(buildJobPath(jobId))}
            />
          )
        ) : null}
      </StateView>
    </div>
  );
}
