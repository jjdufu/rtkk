import { apiRequest } from "./client";
import type { BackupCategory } from "./enums";

export interface CertificateItem {
  rel_path: string;
  cn: string;
  issuer: string;
  is_ca: boolean;
  sans: string[];
  not_before: string;
  not_after: string;
  days_remaining: number;
  has_matching_key: boolean;
}

export interface CertificatesListResponse {
  items: CertificateItem[];
}

export type LiveCertStatus = "ok" | "warn" | "critical" | "expired";

export interface LiveClusterCertItem {
  host: string;
  ip: string;
  group: string;
  component: string;
  path: string;
  is_ca: boolean;
  cn: string;
  issuer: string;
  not_after: string;
  days_remaining: number;
  status: LiveCertStatus;
}

export interface LiveCertHostError {
  host: string;
  ip: string;
  error: string;
}

export interface LiveClusterCertSummary {
  total: number;
  ok: number;
  warn: number;
  critical: number;
  expired: number;
  min_leaf_days_remaining: number | null;
  min_ca_days_remaining: number | null;
  scanned_hosts: number;
  unreachable_hosts: number;
}

export interface LiveClusterCertsResponse {
  summary: LiveClusterCertSummary;
  items: LiveClusterCertItem[];
  host_errors: LiveCertHostError[];
}

export interface GenerateCertificatePayload {
  name: string;
  cn: string;
  is_ca: boolean;
  ca_name?: string | null;
  sans: string[];
  validity: string;
}

export interface GenerateCertificateResponse {
  cert_rel_path: string;
  key_rel_path: string;
  validity_hours: number;
}

export interface VerifyCertificatePayload {
  cert_rel_path: string;
  key_rel_path?: string | null;
  ca_rel_path?: string | null;
}

export interface VerifyCertificateResponse {
  valid: boolean;
  report: string;
}

export interface BackupItem {
  node_ip: string;
  category: BackupCategory;
  rel_path: string;
  size_bytes: number;
  sha256: string;
  modified_ms: number;
}

export interface BackupsListResponse {
  items: BackupItem[];
}

function clusterBase(cid: string): string {
  return `/api/v1/clusters/${encodeURIComponent(cid)}`;
}

export function fetchCertificates(
  cid: string,
  signal?: AbortSignal,
): Promise<CertificatesListResponse> {
  return apiRequest<CertificatesListResponse>(`${clusterBase(cid)}/pki/certificates`, { signal });
}

export function fetchLiveClusterCertificates(
  cid: string,
  signal?: AbortSignal,
): Promise<LiveClusterCertsResponse> {
  return apiRequest<LiveClusterCertsResponse>(`${clusterBase(cid)}/pki/live`, { signal });
}

export function generateCertificate(
  cid: string,
  payload: GenerateCertificatePayload,
): Promise<GenerateCertificateResponse> {
  return apiRequest<GenerateCertificateResponse>(`${clusterBase(cid)}/pki/generate`, {
    method: "POST",
    body: payload,
  });
}

export function verifyCertificate(
  cid: string,
  payload: VerifyCertificatePayload,
): Promise<VerifyCertificateResponse> {
  return apiRequest<VerifyCertificateResponse>(`${clusterBase(cid)}/pki/verify`, {
    method: "POST",
    body: payload,
  });
}

export function fetchBackupsList(
  cid: string,
  signal?: AbortSignal,
): Promise<BackupsListResponse> {
  return apiRequest<BackupsListResponse>(`${clusterBase(cid)}/backups`, { signal });
}

export function triggerBackupsArchiveDownload(cid: string): void {
  if (typeof window !== "undefined") {
    window.location.assign(`${clusterBase(cid)}/backups/archive`);
  }
}

export function triggerKubeconfigDownload(cid: string): void {
  if (typeof window !== "undefined") {
    window.location.assign(`${clusterBase(cid)}/backups/kubeconfig`);
  }
}
