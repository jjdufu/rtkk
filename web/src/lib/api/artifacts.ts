import { apiRequest, apiRequestRaw } from "./client";
import type { ArtifactScope, ArtifactUploadCategory, TargetArch } from "./enums";

export interface ArtifactsLockSnapshot {
  writing: boolean;
  writer_holder: string | null;
  active_readers: number;
}

export interface ArtifactsSummary {
  binaries_ready: number;
  binaries_total: number;
  archives_ready: number;
  archives_total: number;
  debs_bundle_ready: boolean;
  images_ready: number;
  images_total: number;
  total_bytes: number;
}

export interface FileArtifactItem {
  name: string;
  version: string;
  rel_path: string;
  exists: boolean;
  size_bytes: number;
  modified_ms: number | null;
  optional: boolean;
  legacy_path: boolean;
}

export interface ImageArtifactItem {
  name: string;
  source: string;
  target: string;
  rel_path: string;
  exists: boolean;
  size_bytes: number;
  repo_tags_matched: boolean;
  has_media_manifest: boolean;
  cache_ready: boolean;
  legacy_path: boolean;
}

export interface ArtifactsStatusResponse {
  scope: ArtifactScope;
  target_id: string | null;
  target_name: string | null;
  arch: string;
  lock: ArtifactsLockSnapshot;
  summary: ArtifactsSummary;
  binaries: FileArtifactItem[];
  archives: FileArtifactItem[];
  images: ImageArtifactItem[];
}

export interface AsyncJobSpawnResponse {
  job_id: string;
  status: string;
}

export interface ArtifactUploadResponse {
  uploaded: boolean;
  category: string;
  filename: string;
  rel_path: string;
  size_bytes: number;
  sha256: string;
}

export interface RegistryPingResponse {
  reachable: boolean;
  resolved_scheme: string;
  auth_mode: string;
  is_harbor: boolean;
  project: string;
  project_exists: boolean;
  latency_ms: number;
  detail?: string;
}

export function fetchArtifactsStatus(
  params?: { clusterId?: string },
  signal?: AbortSignal,
): Promise<ArtifactsStatusResponse> {
  const qs = new URLSearchParams();
  if (params?.clusterId) {
    qs.set("cluster_id", params.clusterId);
  }
  const suffix = qs.toString() ? `?${qs.toString()}` : "";
  return apiRequest<ArtifactsStatusResponse>(`/api/v1/artifacts/status${suffix}`, { signal });
}

export function startArtifactsDownload(params: {
  cluster_id: string;
  scopes: string[];
  force: boolean;
}): Promise<AsyncJobSpawnResponse> {
  return apiRequest<AsyncJobSpawnResponse>("/api/v1/artifacts/download", {
    method: "POST",
    body: params,
  });
}

export function uploadArtifactFile(params: {
  category: ArtifactUploadCategory;
  arch: TargetArch | string;
  component?: string;
  version?: string;
  tag?: string;
  file: File;
  sha256?: string;
}): Promise<ArtifactUploadResponse> {
  const qs = new URLSearchParams({
    category: params.category,
    arch: params.arch,
  });
  if (params.component?.trim()) {
    qs.set("component", params.component.trim());
  }
  if (params.version?.trim()) {
    qs.set("version", params.version.trim());
  }
  if (params.tag?.trim()) {
    qs.set("tag", params.tag.trim());
  }
  if (params.sha256?.trim()) {
    qs.set("sha256", params.sha256.trim());
  }
  return apiRequestRaw<ArtifactUploadResponse>(`/api/v1/artifacts/upload?${qs.toString()}`, {
    method: "POST",
    body: params.file,
    contentType: "application/octet-stream",
  });
}

export function pingRegistry(
  cid: string,
  registryOverride: Record<string, unknown> | null = null,
): Promise<RegistryPingResponse> {
  return apiRequest<RegistryPingResponse>(
    `/api/v1/clusters/${encodeURIComponent(cid)}/registry/ping`,
    {
      method: "POST",
      body: { registry_override: registryOverride },
    },
  );
}

export function startRegistryPull(
  cid: string,
  params: {
    image_names: string[];
    force: boolean;
    insecure: boolean;
  },
): Promise<AsyncJobSpawnResponse> {
  return apiRequest<AsyncJobSpawnResponse>(
    `/api/v1/clusters/${encodeURIComponent(cid)}/registry/pull`,
    {
      method: "POST",
      body: params,
    },
  );
}

export function startRegistryPush(
  cid: string,
  imageNames: string[],
  retag = true,
): Promise<AsyncJobSpawnResponse> {
  return apiRequest<AsyncJobSpawnResponse>(
    `/api/v1/clusters/${encodeURIComponent(cid)}/registry/push`,
    {
      method: "POST",
      body: { image_names: imageNames, retag },
    },
  );
}
