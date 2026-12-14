import type { ArtifactsLockSnapshot } from "./artifacts";
import { apiRequest } from "./client";
import type { ClusterRecord } from "./clusters";
import type { JobSummary } from "./jobs";

export interface HealthResponse {
  status: string;
  version: string;
  uptime_secs: number;
}

export interface LoginResponse {
  authenticated: boolean;
  expires_in_secs: number;
}

export interface LogoutResponse {
  authenticated: boolean;
}

export interface AuthMeResponse {
  authenticated: boolean;
  version: string;
  data_dir: string;
  bind_addr: string;
}

export interface ClusterStatusCounts {
  draft: number;
  configured: number;
  running: number;
  healthy: number;
  degraded: number;
  error: number;
}

export interface SharedDownloadsSummary {
  binaries_ready: number;
  binaries_total: number;
  archives_ready: number;
  archives_total: number;
  debs_bundle_ready: boolean;
  images_ready: number;
  total_bytes: number;
}

export interface SystemOverviewStats {
  total_clusters: number;
  healthy_clusters: number;
  degraded_clusters: number;
  error_clusters: number;
  running_clusters: number;
  pending_clusters: number;
  active_cluster_jobs: number;
  active_global_jobs: number;
}

export interface SystemOverviewResponse {
  data_dir: string;
  clusters_total: number;
  status_counts: ClusterStatusCounts;
  active_cluster_jobs: number;
  active_global_jobs: number;
  artifacts_lock: ArtifactsLockSnapshot;
  downloads: SharedDownloadsSummary;
  stats: SystemOverviewStats;
  clusters: ClusterRecord[];
  recent_jobs: JobSummary[];
}

export function fetchHealth(signal?: AbortSignal): Promise<HealthResponse> {
  return apiRequest<HealthResponse>("/api/v1/health", {
    signal,
    suppressUnauthorizedRedirect: true,
  });
}

export function loginWithToken(token: string): Promise<LoginResponse> {
  return apiRequest<LoginResponse>("/api/v1/auth/login", {
    method: "POST",
    body: { token },
    suppressUnauthorizedRedirect: true,
  });
}

export function logoutSession(): Promise<LogoutResponse> {
  return apiRequest<LogoutResponse>("/api/v1/auth/logout", {
    method: "POST",
    suppressUnauthorizedRedirect: true,
  });
}

export function fetchAuthMe(signal?: AbortSignal): Promise<AuthMeResponse> {
  return apiRequest<AuthMeResponse>("/api/v1/auth/me", {
    signal,
    suppressUnauthorizedRedirect: true,
  });
}

export function fetchSystemOverview(signal?: AbortSignal): Promise<SystemOverviewResponse> {
  return apiRequest<SystemOverviewResponse>("/api/v1/system/overview", { signal });
}
