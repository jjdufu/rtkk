export type RouteKey =
  | "clusters"
  | "cluster_overview"
  | "cluster_nodes"
  | "cluster_config"
  | "cluster_deploy"
  | "cluster_certs"
  | "packages"
  | "images"
  | "jobs"
  | "sources"
  | "assets"
  | "job_detail"
  | "login";

export type ClusterWorkspaceTab = "overview" | "nodes" | "config" | "deploy" | "certs";
export type SidebarGroupKey = "cluster_ops" | "offline_assets" | "platform";

export interface SidebarGroupMeta {
  readonly key: SidebarGroupKey;
  readonly label: string;
}

export const SIDEBAR_GROUPS: readonly SidebarGroupMeta[] = [
  { key: "cluster_ops", label: "集群运维" },
  { key: "offline_assets", label: "离线资产" },
  { key: "platform", label: "平台中心" },
] as const;

export interface RouteEntry {
  readonly key: RouteKey;
  readonly path: string;
  readonly label: string;
  readonly requiresAuth: boolean;
  readonly showInSidebar: boolean;
  readonly group?: SidebarGroupKey;
  readonly clusterAware?: boolean;
  readonly clusterSubTab?: ClusterWorkspaceTab;
}

export interface ResolvedRoute {
  readonly entry: RouteEntry;
  readonly clusterId: string | null;
  readonly clusterTab: ClusterWorkspaceTab;
  readonly jobId: string | null;
}

export const ROUTE_REGISTRY: readonly RouteEntry[] = [
  {
    key: "clusters",
    path: "/clusters",
    label: "集群管理",
    requiresAuth: true,
    showInSidebar: true,
    group: "cluster_ops",
    clusterAware: false,
  },
  {
    key: "cluster_overview",
    path: "/overview",
    label: "概览巡检",
    requiresAuth: true,
    showInSidebar: true,
    group: "cluster_ops",
    clusterAware: true,
    clusterSubTab: "overview",
  },
  {
    key: "cluster_nodes",
    path: "/nodes",
    label: "节点拓扑",
    requiresAuth: true,
    showInSidebar: true,
    group: "cluster_ops",
    clusterAware: true,
    clusterSubTab: "nodes",
  },
  {
    key: "cluster_config",
    path: "/config",
    label: "集群参数",
    requiresAuth: true,
    showInSidebar: true,
    group: "cluster_ops",
    clusterAware: true,
    clusterSubTab: "config",
  },
  {
    key: "cluster_deploy",
    path: "/deploy",
    label: "部署运维",
    requiresAuth: true,
    showInSidebar: true,
    group: "cluster_ops",
    clusterAware: true,
    clusterSubTab: "deploy",
  },
  {
    key: "cluster_certs",
    path: "/certs",
    label: "证书与备份",
    requiresAuth: true,
    showInSidebar: true,
    group: "cluster_ops",
    clusterAware: true,
    clusterSubTab: "certs",
  },
  {
    key: "packages",
    path: "/packages",
    label: "安装包缓存",
    requiresAuth: true,
    showInSidebar: true,
    group: "offline_assets",
    clusterAware: true,
  },
  {
    key: "images",
    path: "/images",
    label: "容器镜像",
    requiresAuth: true,
    showInSidebar: true,
    group: "offline_assets",
    clusterAware: true,
  },
  {
    key: "jobs",
    path: "/jobs",
    label: "任务记录",
    requiresAuth: true,
    showInSidebar: true,
    group: "platform",
    clusterAware: false,
  },
  {
    key: "sources",
    path: "/sources",
    label: "下载源",
    requiresAuth: true,
    showInSidebar: true,
    group: "platform",
    clusterAware: false,
  },
  {
    key: "assets",
    path: "/assets",
    label: "编排脚本",
    requiresAuth: true,
    showInSidebar: true,
    group: "platform",
    clusterAware: false,
  },
  {
    key: "job_detail",
    path: "/jobs/:id",
    label: "任务详情",
    requiresAuth: true,
    showInSidebar: false,
    clusterAware: false,
  },
  {
    key: "login",
    path: "/login",
    label: "登录",
    requiresAuth: false,
    showInSidebar: false,
    clusterAware: false,
  },
] as const;

export const SIDEBAR_ROUTES: readonly RouteEntry[] = ROUTE_REGISTRY.filter((r) => r.showInSidebar);

const ENTRY_BY_KEY: Readonly<Record<RouteKey, RouteEntry>> = ROUTE_REGISTRY.reduce(
  (acc, item) => {
    acc[item.key] = item;
    return acc;
  },
  {} as Record<RouteKey, RouteEntry>,
);

const TAB_TO_KEY: Readonly<Record<ClusterWorkspaceTab, RouteKey>> = {
  overview: "cluster_overview",
  nodes: "cluster_nodes",
  config: "cluster_config",
  deploy: "cluster_deploy",
  certs: "cluster_certs",
};

function normalizeClusterTab(raw?: string): ClusterWorkspaceTab {
  if (
    raw === "nodes" ||
    raw === "config" ||
    raw === "deploy" ||
    raw === "certs" ||
    raw === "overview"
  ) {
    return raw;
  }
  return "overview";
}

export function buildClusterPath(clusterId: string, tab: ClusterWorkspaceTab = "overview"): string {
  const encoded = encodeURIComponent(clusterId);
  return tab === "overview" ? `/clusters/${encoded}` : `/clusters/${encoded}/${tab}`;
}

export function buildJobPath(jobId: string): string {
  return `/jobs/${encodeURIComponent(jobId)}`;
}

export function resolveSidebarTargetPath(route: RouteEntry, activeClusterId: string | null): string {
  if (route.clusterSubTab && activeClusterId) {
    return buildClusterPath(activeClusterId, route.clusterSubTab);
  }
  return route.path;
}

export function resolveRoute(pathname: string, search = ""): ResolvedRoute {
  const normalized = pathname.length > 1 ? pathname.replace(/\/+$/, "") : pathname;
  if (normalized === "/login") {
    return { entry: ENTRY_BY_KEY.login, clusterId: null, clusterTab: "overview", jobId: null };
  }
  if (normalized === "/packages" || normalized === "/artifacts") {
    return { entry: ENTRY_BY_KEY.packages, clusterId: null, clusterTab: "overview", jobId: null };
  }
  if (normalized === "/images" || normalized === "/harbor") {
    return { entry: ENTRY_BY_KEY.images, clusterId: null, clusterTab: "overview", jobId: null };
  }
  if (normalized === "/sources" || normalized === "/stacks") {
    return { entry: ENTRY_BY_KEY.sources, clusterId: null, clusterTab: "overview", jobId: null };
  }
  if (normalized === "/assets") {
    return { entry: ENTRY_BY_KEY.assets, clusterId: null, clusterTab: "overview", jobId: null };
  }
  if (normalized === "/settings") {
    const tab = new URLSearchParams(search).get("tab");
    const entry = tab === "assets" ? ENTRY_BY_KEY.assets : ENTRY_BY_KEY.sources;
    return { entry, clusterId: null, clusterTab: "overview", jobId: null };
  }
  if (normalized === "/jobs") {
    return { entry: ENTRY_BY_KEY.jobs, clusterId: null, clusterTab: "overview", jobId: null };
  }
  if (normalized === "/overview") {
    return {
      entry: ENTRY_BY_KEY.cluster_overview,
      clusterId: null,
      clusterTab: "overview",
      jobId: null,
    };
  }
  if (normalized === "/nodes") {
    return { entry: ENTRY_BY_KEY.cluster_nodes, clusterId: null, clusterTab: "nodes", jobId: null };
  }
  if (normalized === "/config") {
    return {
      entry: ENTRY_BY_KEY.cluster_config,
      clusterId: null,
      clusterTab: "config",
      jobId: null,
    };
  }
  if (normalized === "/deploy") {
    return {
      entry: ENTRY_BY_KEY.cluster_deploy,
      clusterId: null,
      clusterTab: "deploy",
      jobId: null,
    };
  }
  if (normalized === "/certs") {
    return { entry: ENTRY_BY_KEY.cluster_certs, clusterId: null, clusterTab: "certs", jobId: null };
  }

  const jobMatch = normalized.match(/^\/jobs\/([^/]+)$/);
  if (jobMatch && jobMatch[1]) {
    let jid = jobMatch[1];
    try {
      jid = decodeURIComponent(jobMatch[1]);
    } catch {
      /* keep raw segment */
    }
    return { entry: ENTRY_BY_KEY.job_detail, clusterId: null, clusterTab: "overview", jobId: jid };
  }

  const detailMatch = normalized.match(/^\/clusters\/([^/]+)(?:\/([^/]+))?$/);
  if (detailMatch && detailMatch[1]) {
    let cid = detailMatch[1];
    try {
      cid = decodeURIComponent(detailMatch[1]);
    } catch {
      /* keep raw segment */
    }
    const tab = normalizeClusterTab(detailMatch[2]);
    return {
      entry: ENTRY_BY_KEY[TAB_TO_KEY[tab]],
      clusterId: cid,
      clusterTab: tab,
      jobId: null,
    };
  }

  return { entry: ENTRY_BY_KEY.clusters, clusterId: null, clusterTab: "overview", jobId: null };
}
