export type RouteKey =
  | "clusters"
  | "cluster_detail"
  | "artifacts"
  | "jobs"
  | "job_detail"
  | "login";

export type ClusterWorkspaceTab = "overview" | "config" | "deploy" | "certs";

export interface RouteEntry {
  key: RouteKey;
  path: string;
  label: string;
  requiresAuth: boolean;
  showInSidebar: boolean;
}

export interface ResolvedRoute {
  entry: RouteEntry;
  clusterId: string | null;
  clusterTab: ClusterWorkspaceTab;
  jobId: string | null;
}

export const ROUTE_REGISTRY: readonly RouteEntry[] = [
  {
    key: "clusters",
    path: "/clusters",
    label: "集群管理",
    requiresAuth: true,
    showInSidebar: true,
  },
  {
    key: "artifacts",
    path: "/artifacts",
    label: "离线制品",
    requiresAuth: true,
    showInSidebar: true,
  },
  {
    key: "jobs",
    path: "/jobs",
    label: "任务记录",
    requiresAuth: true,
    showInSidebar: true,
  },
  {
    key: "cluster_detail",
    path: "/clusters/:id",
    label: "集群工作台",
    requiresAuth: true,
    showInSidebar: false,
  },
  {
    key: "job_detail",
    path: "/jobs/:id",
    label: "任务详情",
    requiresAuth: true,
    showInSidebar: false,
  },
  {
    key: "login",
    path: "/login",
    label: "登录",
    requiresAuth: false,
    showInSidebar: false,
  },
] as const;

export const SIDEBAR_ROUTES: readonly RouteEntry[] = ROUTE_REGISTRY.filter((r) => r.showInSidebar);

const CLUSTERS_ENTRY = ROUTE_REGISTRY[0]!;
const ARTIFACTS_ENTRY = ROUTE_REGISTRY[1]!;
const JOBS_ENTRY = ROUTE_REGISTRY[2]!;
const CLUSTER_DETAIL_ENTRY = ROUTE_REGISTRY[3]!;
const JOB_DETAIL_ENTRY = ROUTE_REGISTRY[4]!;
const LOGIN_ENTRY = ROUTE_REGISTRY[5]!;

function normalizeTab(raw?: string): ClusterWorkspaceTab {
  if (raw === "config" || raw === "deploy" || raw === "certs" || raw === "overview") {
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

export function resolveRoute(pathname: string): ResolvedRoute {
  const normalized = pathname.length > 1 ? pathname.replace(/\/+$/, "") : pathname;
  if (normalized === "/login") {
    return { entry: LOGIN_ENTRY, clusterId: null, clusterTab: "overview", jobId: null };
  }
  if (normalized === "/artifacts" || normalized === "/harbor") {
    return { entry: ARTIFACTS_ENTRY, clusterId: null, clusterTab: "overview", jobId: null };
  }
  if (normalized === "/jobs") {
    return { entry: JOBS_ENTRY, clusterId: null, clusterTab: "overview", jobId: null };
  }
  const jobMatch = normalized.match(/^\/jobs\/([^/]+)$/);
  if (jobMatch && jobMatch[1]) {
    let jid = jobMatch[1];
    try {
      jid = decodeURIComponent(jobMatch[1]);
    } catch {
      /* keep raw segment */
    }
    return { entry: JOB_DETAIL_ENTRY, clusterId: null, clusterTab: "overview", jobId: jid };
  }
  const detailMatch = normalized.match(/^\/clusters\/([^/]+)(?:\/([^/]+))?$/);
  if (detailMatch && detailMatch[1]) {
    let cid = detailMatch[1];
    try {
      cid = decodeURIComponent(detailMatch[1]);
    } catch {
      /* keep raw segment */
    }
    return {
      entry: CLUSTER_DETAIL_ENTRY,
      clusterId: cid,
      clusterTab: normalizeTab(detailMatch[2]),
      jobId: null,
    };
  }
  return { entry: CLUSTERS_ENTRY, clusterId: null, clusterTab: "overview", jobId: null };
}
