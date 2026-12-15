import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { ApiClientError } from "../lib/api/client";
import { fetchClusters, type ClusterRecord } from "../lib/api/clusters";
import {
  safeGetStorageItem,
  safeRemoveStorageItem,
  safeSetStorageItem,
} from "../lib/storage";

const ACTIVE_CLUSTER_STORAGE_KEY = "rtkk.active_cluster_id";

export interface ActiveClusterContextValue {
  clusters: ClusterRecord[];
  activeClusterId: string | null;
  activeCluster: ClusterRecord | null;
  setActiveClusterId: (id: string | null) => void;
  refreshClusters: (preferId?: string) => Promise<ClusterRecord[]>;
  loading: boolean;
  error: string | null;
  createModalOpen: boolean;
  setCreateModalOpen: (open: boolean) => void;
  importModalOpen: boolean;
  setImportModalOpen: (open: boolean) => void;
  cloneTarget: ClusterRecord | null;
  setCloneTarget: (cluster: ClusterRecord | null) => void;
  deleteTarget: ClusterRecord | null;
  setDeleteTarget: (cluster: ClusterRecord | null) => void;
}

const ActiveClusterContext = createContext<ActiveClusterContextValue | null>(null);

export function ActiveClusterProvider({ children }: { children: ReactNode }) {
  const [clusters, setClusters] = useState<ClusterRecord[]>([]);
  const [activeClusterId, setActiveClusterIdState] = useState<string | null>(() =>
    safeGetStorageItem(ACTIVE_CLUSTER_STORAGE_KEY),
  );
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [createModalOpen, setCreateModalOpen] = useState(false);
  const [importModalOpen, setImportModalOpen] = useState(false);
  const [cloneTarget, setCloneTarget] = useState<ClusterRecord | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<ClusterRecord | null>(null);

  const setActiveClusterId = useCallback((id: string | null) => {
    setActiveClusterIdState(id);
    if (id) {
      safeSetStorageItem(ACTIVE_CLUSTER_STORAGE_KEY, id);
    } else {
      safeRemoveStorageItem(ACTIVE_CLUSTER_STORAGE_KEY);
    }
  }, []);

  const refreshClusters = useCallback(
    async (preferId?: string): Promise<ClusterRecord[]> => {
      setLoading(true);
      setError(null);
      try {
        const res = await fetchClusters();
        setClusters(res.items);
        setActiveClusterIdState((prev) => {
          const candidate = preferId ?? prev;
          if (candidate && res.items.some((c) => c.id === candidate)) {
            safeSetStorageItem(ACTIVE_CLUSTER_STORAGE_KEY, candidate);
            return candidate;
          }
          const first = res.items[0]?.id ?? null;
          if (first) {
            safeSetStorageItem(ACTIVE_CLUSTER_STORAGE_KEY, first);
          } else {
            safeRemoveStorageItem(ACTIVE_CLUSTER_STORAGE_KEY);
          }
          return first;
        });
        return res.items;
      } catch (err) {
        setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "集群列表读取失败");
        return [];
      } finally {
        setLoading(false);
      }
    },
    [],
  );

  useEffect(() => {
    void refreshClusters();
  }, [refreshClusters]);

  const activeCluster = useMemo(
    () => clusters.find((c) => c.id === activeClusterId) ?? null,
    [clusters, activeClusterId],
  );

  const value = useMemo<ActiveClusterContextValue>(
    () => ({
      clusters,
      activeClusterId,
      activeCluster,
      setActiveClusterId,
      refreshClusters,
      loading,
      error,
      createModalOpen,
      setCreateModalOpen,
      importModalOpen,
      setImportModalOpen,
      cloneTarget,
      setCloneTarget,
      deleteTarget,
      setDeleteTarget,
    }),
    [
      clusters,
      activeClusterId,
      activeCluster,
      setActiveClusterId,
      refreshClusters,
      loading,
      error,
      createModalOpen,
      importModalOpen,
      cloneTarget,
      deleteTarget,
    ],
  );

  return <ActiveClusterContext.Provider value={value}>{children}</ActiveClusterContext.Provider>;
}

export function useActiveCluster(): ActiveClusterContextValue {
  const ctx = useContext(ActiveClusterContext);
  if (!ctx) {
    throw new Error("useActiveCluster must be used within ActiveClusterProvider");
  }
  return ctx;
}
