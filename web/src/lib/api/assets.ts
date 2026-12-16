import { apiRequest, apiRequestRaw } from "./client";
import type { AssetFormat, AssetKind } from "./enums";

export type AssetOverrideSource = "webui" | "import";

export interface AssetSummaryItem {
  asset_path: string;
  kind: AssetKind;
  logical_name: string;
  format: AssetFormat;
  builtin_version: string;
  builtin_sha256: string;
  effective_sha256: string;
  is_overridden: boolean;
  base_drifted: boolean;
  override_source: AssetOverrideSource | null;
  override_note: string | null;
  updated_at_ms: number;
}

export interface ListAssetsResponse {
  total: number;
  overridden_count: number;
  drifted_count: number;
  items: AssetSummaryItem[];
}

export interface EffectiveAssetDetail {
  asset_path: string;
  kind: AssetKind;
  logical_name: string;
  format: AssetFormat;
  builtin_version: string;
  builtin_content: string;
  builtin_sha256: string;
  effective_content: string;
  effective_sha256: string;
  is_overridden: boolean;
  base_drifted: boolean;
  base_builtin_sha256: string | null;
  override_source: AssetOverrideSource | null;
  override_note: string | null;
  updated_at_ms: number;
}

export interface PutAssetOverrideRequest {
  content: string;
  note?: string;
}

export interface DeleteAssetOverrideResponse {
  asset_path: string;
  deleted: boolean;
}

export interface ImportAssetsBundleRequest {
  assets: Record<string, string>;
  note?: string;
}

export interface ImportAssetsResponse {
  imported: number;
  asset_paths: string[];
}

export interface ResetAllAssetsResponse {
  reset_count: number;
}

function encodeAssetPath(assetPath: string): string {
  return assetPath
    .split("/")
    .filter((seg) => seg.length > 0)
    .map(encodeURIComponent)
    .join("/");
}

export function fetchAssets(kind?: AssetKind, signal?: AbortSignal): Promise<ListAssetsResponse> {
  const qs = kind ? `?kind=${encodeURIComponent(kind)}` : "";
  return apiRequest<ListAssetsResponse>(`/api/v1/assets${qs}`, { signal });
}

export function fetchAssetDetail(
  assetPath: string,
  signal?: AbortSignal,
): Promise<EffectiveAssetDetail> {
  return apiRequest<EffectiveAssetDetail>(`/api/v1/assets/${encodeAssetPath(assetPath)}`, {
    signal,
  });
}

export function saveAssetOverride(
  assetPath: string,
  payload: PutAssetOverrideRequest,
): Promise<EffectiveAssetDetail> {
  return apiRequest<EffectiveAssetDetail>(`/api/v1/assets/${encodeAssetPath(assetPath)}`, {
    method: "PUT",
    body: payload,
  });
}

export function resetAssetOverride(assetPath: string): Promise<DeleteAssetOverrideResponse> {
  return apiRequest<DeleteAssetOverrideResponse>(`/api/v1/assets/${encodeAssetPath(assetPath)}`, {
    method: "DELETE",
  });
}

export function importAssetsBundle(
  payload: ImportAssetsBundleRequest,
): Promise<ImportAssetsResponse> {
  return apiRequest<ImportAssetsResponse>("/api/v1/assets/import", {
    method: "POST",
    body: payload,
  });
}

export function importAssetsYaml(yamlContent: string): Promise<ImportAssetsResponse> {
  return apiRequestRaw<ImportAssetsResponse>("/api/v1/assets/import", {
    method: "POST",
    body: yamlContent,
    contentType: "application/x-yaml",
  });
}

export function resetAllAssets(): Promise<ResetAllAssetsResponse> {
  return apiRequest<ResetAllAssetsResponse>("/api/v1/assets/reset-all", {
    method: "POST",
  });
}

export function triggerAssetsExport(onlyOverridden = false, format: "json" | "yaml" = "json"): void {
  if (typeof window !== "undefined") {
    const qs = new URLSearchParams({
      only_overridden: onlyOverridden ? "true" : "false",
      format,
    });
    window.location.assign(`/api/v1/assets/export?${qs.toString()}`);
  }
}
