import { apiRequest } from "./client";
import type { TargetArch } from "./enums";

export interface ArtifactSources {
  download_arch: TargetArch | string;
  k8s_base_url: string;
  github_base_url: string;
  helm_base_url: string;
  cilium_helm_base_url: string;
  source_mirrors: Record<string, string>;
  http_timeout_secs: number;
  retries: number;
  layer_concurrency: number;
  insecure: boolean;
}

export interface RecommendedVersions {
  kube_version: string;
  etcd_version: string;
  containerd_version: string;
  runc_version: string;
  cni_version: string;
  helm_version: string;
  coredns_version: string;
  kube_vip_version: string;
  pause_version: string;
  nodelocaldns_version: string;
  cilium_version: string;
  cilium_envoy_version: string;
  openebs_version: string;
  metrics_server_version: string;
}

export interface ArtifactSourcesResponse {
  configured: boolean;
  sources: ArtifactSources | null;
  updated_at_ms: number | null;
  official_defaults: ArtifactSources;
  recommended_versions: RecommendedVersions;
}

export interface DeleteArtifactSourcesResponse {
  deleted: boolean;
}

export function fetchArtifactSources(signal?: AbortSignal): Promise<ArtifactSourcesResponse> {
  return apiRequest<ArtifactSourcesResponse>("/api/v1/settings/artifact-sources", { signal });
}

export function saveArtifactSources(sources: ArtifactSources): Promise<ArtifactSourcesResponse> {
  return apiRequest<ArtifactSourcesResponse>("/api/v1/settings/artifact-sources", {
    method: "PUT",
    body: sources,
  });
}

export function deleteArtifactSources(): Promise<DeleteArtifactSourcesResponse> {
  return apiRequest<DeleteArtifactSourcesResponse>("/api/v1/settings/artifact-sources", {
    method: "DELETE",
  });
}
