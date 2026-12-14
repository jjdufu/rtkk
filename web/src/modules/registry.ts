export type RouteKey =
  | "overview"
  | "studio"
  | "templates"
  | "artifacts"
  | "operations"
  | "pki"
  | "login";

export interface RouteEntry {
  key: RouteKey;
  path: string;
  label: string;
  requiresAuth: boolean;
  showInSidebar: boolean;
}

export const ROUTE_REGISTRY: readonly RouteEntry[] = [
  {
    key: "overview",
    path: "/overview",
    label: "集群总览",
    requiresAuth: true,
    showInSidebar: true,
  },
  {
    key: "studio",
    path: "/studio",
    label: "集群配置",
    requiresAuth: true,
    showInSidebar: true,
  },
  {
    key: "templates",
    path: "/templates",
    label: "模板预览",
    requiresAuth: true,
    showInSidebar: true,
  },
  {
    key: "artifacts",
    path: "/artifacts",
    label: "制品与私库",
    requiresAuth: true,
    showInSidebar: true,
  },
  {
    key: "operations",
    path: "/operations",
    label: "部署与运维",
    requiresAuth: true,
    showInSidebar: true,
  },
  {
    key: "pki",
    path: "/pki",
    label: "证书与备份",
    requiresAuth: true,
    showInSidebar: true,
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

export function resolveRouteByPath(pathname: string): RouteEntry {
  const normalized = pathname.length > 1 ? pathname.replace(/\/+$/, "") : pathname;
  if (normalized === "/" || normalized === "") {
    return ROUTE_REGISTRY[0]!;
  }
  if (normalized === "/inventory") {
    return ROUTE_REGISTRY.find((r) => r.key === "studio") ?? ROUTE_REGISTRY[0]!;
  }
  if (normalized === "/harbor") {
    return ROUTE_REGISTRY.find((r) => r.key === "artifacts") ?? ROUTE_REGISTRY[0]!;
  }
  const match = ROUTE_REGISTRY.find((entry) => entry.path === normalized);
  return match ?? ROUTE_REGISTRY[0]!;
}
