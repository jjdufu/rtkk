import { useCallback, useEffect, useState } from "react";
import { ClusterCertsTab } from "../components/cluster/ClusterCertsTab";
import { ClusterConfigTab } from "../components/cluster/ClusterConfigTab";
import { ClusterDeployTab } from "../components/cluster/ClusterDeployTab";
import { ClusterOverviewTab } from "../components/cluster/ClusterOverviewTab";
import { NoClusterEmptyState } from "../components/primitives/NoClusterEmptyState";
import { StateView } from "../components/primitives/StateView";
import { useActiveCluster } from "../hooks/useActiveCluster";
import { buildClusterPath, buildJobPath, type ClusterWorkspaceTab } from "../modules/registry";

export interface ClusterWorkspacePageProps {
  clusterId: string | null;
  activeTab: ClusterWorkspaceTab;
  onSelectCluster: (clusterId: string) => void;
  onNavigate: (path: string) => void;
}

export function ClusterWorkspacePage({
  clusterId,
  activeTab,
  onSelectCluster,
  onNavigate,
}: ClusterWorkspacePageProps) {
  const { clusters, loading, refreshClusters } = useActiveCluster();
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
              onSelectCluster={onSelectCluster}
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
              onSelectCluster={onSelectCluster}
              onClusterMutated={handleClusterMutated}
            />
          ) : activeTab === "config" ? (
            <ClusterConfigTab
              clusterId={cluster.id}
              view="config"
              onSelectCluster={onSelectCluster}
              onClusterMutated={handleClusterMutated}
            />
          ) : activeTab === "deploy" ? (
            <ClusterDeployTab
              clusterId={cluster.id}
              clusterName={cluster.name}
              onSelectCluster={onSelectCluster}
              onNavigate={onNavigate}
              initialHardenTags={pendingHardenTags}
              onConsumeInitialHardenTags={() => setPendingHardenTags([])}
            />
          ) : (
            <ClusterCertsTab
              cluster={cluster}
              onSelectCluster={onSelectCluster}
              onRenewStarted={(jobId) => onNavigate(buildJobPath(jobId))}
            />
          )
        ) : null}
      </StateView>
    </div>
  );
}
