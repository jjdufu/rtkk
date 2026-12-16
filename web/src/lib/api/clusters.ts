import { apiRequest, apiRequestRaw } from "./client";
import type {
  ClusterPreset,
  ClusterStatus,
  FixKind,
  InspectionStatus,
  InspectionTrigger,
  ProbeSeverity,
  RevisionSource,
} from "./enums";

export interface ClusterRecord {
  id: string;
  name: string;
  description: string;
  status: ClusterStatus;
  configured: boolean;
  current_revision: number;
  health_score: number | null;
  last_inspected_ms: number | null;
  monitor_enabled: boolean;
  monitor_interval_s: number;
  created_at_ms: number;
  updated_at_ms: number;
}

export interface ListClustersResponse {
  items: ClusterRecord[];
}

export interface CreateClusterPayload {
  name: string;
  description?: string;
  preset?: ClusterPreset;
  raw_yaml?: string;
  fill_recommended_versions?: boolean;
  copy_versions_from_cluster_id?: string;
}

export interface PatchClusterPayload {
  name?: string;
  description?: string;
}

export interface DeleteClusterResponse {
  id: string;
  deleted: boolean;
}

export interface CloneClusterPayload {
  name: string;
  description?: string;
  copy_secrets?: boolean;
}

export interface DerivedClusterVars {
  first_control_plane: string | null;
  etcd_endpoints_str: string;
  etcd_initial_cluster: string;
}

export interface ClusterConfigResponse {
  cluster: ClusterRecord;
  revision: number;
  configured: boolean;
  hosts_count: number;
  inventory: Record<string, unknown>;
  groups: Record<string, string[]>;
  derived: DerivedClusterVars;
  masked_yaml: string;
  secret_fingerprints: Record<string, string>;
  warnings: string[];
}

export type ClusterConfigWritePayload =
  | {
      mode: "structured";
      inventory: Record<string, unknown>;
    }
  | {
      mode: "yaml";
      raw_yaml: string;
    };

export interface SaveClusterConfigResponse {
  saved: boolean;
  revision: number;
  configured: boolean;
  hosts_count: number;
  groups: Record<string, string[]>;
  derived: DerivedClusterVars;
  secret_fingerprints: Record<string, string>;
  warnings: string[];
}

export interface ResetClusterConfigResponse {
  reset: boolean;
  revision: number;
  configured: boolean;
  hosts_count: number;
}

export interface ClusterRevisionRecord {
  id: number;
  cluster_id: string;
  revision: number;
  vars_json: Record<string, unknown>;
  hosts_json: Record<string, unknown>;
  roles_json: Record<string, unknown>;
  role_vars_json: Record<string, unknown>;
  change_note: string;
  source: RevisionSource;
  created_at_ms: number;
}

export interface ListRevisionsResponse {
  items: ClusterRevisionRecord[];
}

export interface RollbackConfigResponse {
  rolled_back: boolean;
  revision: number;
  restored_from: number;
  configured: boolean;
  secret_fingerprints: Record<string, string>;
}

export interface ValidateClusterConfigResponse {
  valid: boolean;
  configured: boolean;
  hosts_count: number;
  groups: Record<string, string[]>;
  derived: DerivedClusterVars;
  warnings: string[];
}

export interface HostProbeResult {
  host: string;
  ip: string;
  reachable: boolean;
  uid: number | null;
  os_pretty: string;
  arch: string;
  nics: string[];
  primary_nic?: string;
  latency_ms: number;
  missing_packages: string[];
  error: string | null;
}

export interface ProbeHostsResponse {
  results: HostProbeResult[];
}

export interface PutSshKeyPayload {
  private_key_pem: string;
  passphrase?: string;
}

export interface PutSshKeyResponse {
  saved: boolean;
  fingerprint: string;
  has_passphrase: boolean;
}

export interface PutRegistryCaResponse {
  saved: boolean;
  fingerprint: string;
}

export interface DeleteSecretResponse {
  deleted: boolean;
  secret: string;
}

export interface ClusterManifestRecord {
  id: number;
  cluster_id: string;
  name: string;
  enabled: boolean;
  apply_order: number;
  is_template: boolean;
  content: string;
  content_sha256: string;
  updated_at_ms: number;
}

export interface ListManifestsResponse {
  items: ClusterManifestRecord[];
}

export interface PutManifestPayload {
  content: string;
  is_template: boolean;
  enabled: boolean;
  apply_order: number;
}

export interface DeleteManifestResponse {
  name: string;
  deleted: boolean;
}

export interface ProbeFinding {
  code: string;
  title: string;
  severity: ProbeSeverity;
  penalty: number;
  actual: string;
  expected: string;
  detail: string;
  affected_hosts: string[];
  fix_kind: FixKind;
  fix_target: string[];
  duration_ms: number;
}

export interface InspectionSummary {
  passed: number;
  warned: number;
  failed: number;
  recommended_harden_tags: string[];
  needs_global_artifacts: boolean;
  total_hosts: number;
  unreachable_hosts: string[];
}

export interface InspectionRecord {
  id: number;
  cluster_id: string;
  trigger_source: InspectionTrigger;
  status: InspectionStatus;
  score: number;
  summary_json: InspectionSummary;
  findings_json: ProbeFinding[];
  duration_ms: number;
  created_at_ms: number;
}

export interface LatestInspectionResponse {
  cluster_id: string;
  inspection: InspectionRecord | null;
}

export interface ListInspectionsResponse {
  items: InspectionRecord[];
}

export interface UpdateMonitoringPayload {
  monitor_enabled?: boolean;
  monitor_interval_s?: number;
}

function clusterBase(cid: string): string {
  return `/api/v1/clusters/${encodeURIComponent(cid)}`;
}

export function fetchClusters(signal?: AbortSignal): Promise<ListClustersResponse> {
  return apiRequest<ListClustersResponse>("/api/v1/clusters", { signal });
}

export function fetchCluster(cid: string, signal?: AbortSignal): Promise<ClusterRecord> {
  return apiRequest<ClusterRecord>(clusterBase(cid), { signal });
}

export function createCluster(payload: CreateClusterPayload): Promise<ClusterRecord> {
  return apiRequest<ClusterRecord>("/api/v1/clusters", {
    method: "POST",
    body: payload,
  });
}

export function importClusterYaml(
  yamlContent: string,
  options?: { name?: string; description?: string },
): Promise<ClusterRecord> {
  const qs = new URLSearchParams();
  if (options?.name?.trim()) {
    qs.set("name", options.name.trim());
  }
  if (options?.description?.trim()) {
    qs.set("description", options.description.trim());
  }
  const suffix = qs.toString() ? `?${qs.toString()}` : "";
  return apiRequestRaw<ClusterRecord>(`/api/v1/clusters${suffix}`, {
    method: "POST",
    body: yamlContent,
    contentType: "application/x-yaml",
  });
}

export function updateCluster(cid: string, payload: PatchClusterPayload): Promise<ClusterRecord> {
  return apiRequest<ClusterRecord>(clusterBase(cid), {
    method: "PATCH",
    body: payload,
  });
}

export function deleteCluster(cid: string): Promise<DeleteClusterResponse> {
  return apiRequest<DeleteClusterResponse>(clusterBase(cid), {
    method: "DELETE",
  });
}

export function cloneCluster(cid: string, payload: CloneClusterPayload): Promise<ClusterRecord> {
  return apiRequest<ClusterRecord>(`${clusterBase(cid)}/clone`, {
    method: "POST",
    body: payload,
  });
}

export function fetchClusterConfig(
  cid: string,
  signal?: AbortSignal,
): Promise<ClusterConfigResponse> {
  return apiRequest<ClusterConfigResponse>(`${clusterBase(cid)}/config`, { signal });
}

export function saveClusterConfig(
  cid: string,
  payload: ClusterConfigWritePayload,
): Promise<SaveClusterConfigResponse> {
  return apiRequest<SaveClusterConfigResponse>(`${clusterBase(cid)}/config`, {
    method: "PUT",
    body: payload,
  });
}

export function patchClusterConfig(
  cid: string,
  patch: Record<string, unknown>,
): Promise<SaveClusterConfigResponse> {
  return apiRequest<SaveClusterConfigResponse>(`${clusterBase(cid)}/config`, {
    method: "PATCH",
    body: patch,
  });
}

export function resetClusterConfig(cid: string): Promise<ResetClusterConfigResponse> {
  return apiRequest<ResetClusterConfigResponse>(`${clusterBase(cid)}/config`, {
    method: "DELETE",
  });
}

export function triggerClusterConfigExport(cid: string, format: "yaml" | "json" = "yaml"): void {
  if (typeof window !== "undefined") {
    window.location.assign(`${clusterBase(cid)}/config/export?format=${format}`);
  }
}

export function fetchClusterRevisions(
  cid: string,
  limit = 30,
  signal?: AbortSignal,
): Promise<ListRevisionsResponse> {
  return apiRequest<ListRevisionsResponse>(`${clusterBase(cid)}/config/revisions?limit=${limit}`, {
    signal,
  });
}

export function rollbackClusterConfig(
  cid: string,
  revision: number,
): Promise<RollbackConfigResponse> {
  return apiRequest<RollbackConfigResponse>(`${clusterBase(cid)}/config/rollback`, {
    method: "POST",
    body: { revision },
  });
}

export function validateClusterConfig(
  cid: string,
  payload: ClusterConfigWritePayload,
): Promise<ValidateClusterConfigResponse> {
  return apiRequest<ValidateClusterConfigResponse>(`${clusterBase(cid)}/config/validate`, {
    method: "POST",
    body: payload,
  });
}

export function probeClusterHosts(cid: string, hosts: string[]): Promise<ProbeHostsResponse> {
  return apiRequest<ProbeHostsResponse>(`${clusterBase(cid)}/config/probe`, {
    method: "POST",
    body: { hosts },
  });
}

export function putClusterSshKey(
  cid: string,
  payload: PutSshKeyPayload,
): Promise<PutSshKeyResponse> {
  return apiRequest<PutSshKeyResponse>(`${clusterBase(cid)}/secrets/ssh-key`, {
    method: "PUT",
    body: payload,
  });
}

export function deleteClusterSshKey(cid: string): Promise<DeleteSecretResponse> {
  return apiRequest<DeleteSecretResponse>(`${clusterBase(cid)}/secrets/ssh-key`, {
    method: "DELETE",
  });
}

export function putClusterRegistryCa(
  cid: string,
  caCertPem: string,
): Promise<PutRegistryCaResponse> {
  return apiRequest<PutRegistryCaResponse>(`${clusterBase(cid)}/secrets/registry-ca`, {
    method: "PUT",
    body: { ca_cert_pem: caCertPem },
  });
}

export function deleteClusterRegistryCa(cid: string): Promise<DeleteSecretResponse> {
  return apiRequest<DeleteSecretResponse>(`${clusterBase(cid)}/secrets/registry-ca`, {
    method: "DELETE",
  });
}

export function fetchClusterManifests(
  cid: string,
  signal?: AbortSignal,
): Promise<ListManifestsResponse> {
  return apiRequest<ListManifestsResponse>(`${clusterBase(cid)}/manifests`, { signal });
}

export function putClusterManifest(
  cid: string,
  name: string,
  payload: PutManifestPayload,
): Promise<ClusterManifestRecord> {
  return apiRequest<ClusterManifestRecord>(
    `${clusterBase(cid)}/manifests/${encodeURIComponent(name)}`,
    {
      method: "PUT",
      body: payload,
    },
  );
}

export function deleteClusterManifest(
  cid: string,
  name: string,
): Promise<DeleteManifestResponse> {
  return apiRequest<DeleteManifestResponse>(
    `${clusterBase(cid)}/manifests/${encodeURIComponent(name)}`,
    {
      method: "DELETE",
    },
  );
}

export function runClusterInspection(cid: string): Promise<InspectionRecord> {
  return apiRequest<InspectionRecord>(`${clusterBase(cid)}/inspections/run`, {
    method: "POST",
  });
}

export function fetchLatestInspection(
  cid: string,
  signal?: AbortSignal,
): Promise<LatestInspectionResponse> {
  return apiRequest<LatestInspectionResponse>(`${clusterBase(cid)}/inspections/latest`, { signal });
}

export function fetchClusterInspections(
  cid: string,
  limit = 20,
  signal?: AbortSignal,
): Promise<ListInspectionsResponse> {
  return apiRequest<ListInspectionsResponse>(`${clusterBase(cid)}/inspections?limit=${limit}`, {
    signal,
  });
}

export function patchClusterMonitoring(
  cid: string,
  payload: UpdateMonitoringPayload,
): Promise<ClusterRecord> {
  return apiRequest<ClusterRecord>(`${clusterBase(cid)}/monitoring`, {
    method: "PATCH",
    body: payload,
  });
}
