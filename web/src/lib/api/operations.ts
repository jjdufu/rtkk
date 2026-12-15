import type { AsyncJobSpawnResponse } from "./artifacts";
import { apiRequest } from "./client";
import type { CleanupProfile, PlaybookName } from "./enums";

export interface CleanupExtraVars {
  cleanup_profile: CleanupProfile;
  wipe_backups: boolean;
  wipe_storage_data: boolean;
  purge_docker: boolean;
  reboot_after_cleanup: boolean;
}

export interface PlaybookCatalogItem {
  name: PlaybookName;
  asset_path: string;
  scope: string;
  description: string;
  sha256: string;
}

export interface ListPlaybooksResponse {
  items: PlaybookCatalogItem[];
}

export interface PlaybookOutlineTask {
  name: string;
  tags: string[];
}

export interface PlaybookOutlinePlay {
  name: string;
  hosts: string;
  tasks: PlaybookOutlineTask[];
}

export interface PlaybookOutlineResponse {
  name: string;
  all_tags: string[];
  plays: PlaybookOutlinePlay[];
}

export interface RunPlaybookPayload {
  playbook: PlaybookName;
  tags?: string[];
  forks?: number;
  target_hosts?: string[];
  extra_vars?: Record<string, unknown> | CleanupExtraVars;
}

export function fetchPlaybooks(signal?: AbortSignal): Promise<ListPlaybooksResponse> {
  return apiRequest<ListPlaybooksResponse>("/api/v1/playbooks", { signal });
}

export function fetchPlaybookOutline(
  name: PlaybookName,
  signal?: AbortSignal,
): Promise<PlaybookOutlineResponse> {
  return apiRequest<PlaybookOutlineResponse>(
    `/api/v1/playbooks/${encodeURIComponent(name)}/outline`,
    { signal },
  );
}

export function startPrepHosts(
  cid: string,
  bestEffort: boolean,
): Promise<AsyncJobSpawnResponse> {
  return apiRequest<AsyncJobSpawnResponse>(
    `/api/v1/clusters/${encodeURIComponent(cid)}/operations/prep-hosts`,
    {
      method: "POST",
      body: { best_effort: bestEffort },
    },
  );
}

export function startPlaybookOperation(
  cid: string,
  payload: RunPlaybookPayload,
): Promise<AsyncJobSpawnResponse> {
  return apiRequest<AsyncJobSpawnResponse>(
    `/api/v1/clusters/${encodeURIComponent(cid)}/operations/run`,
    {
      method: "POST",
      body: payload,
    },
  );
}
