export type ConnectorType = "local" | "ssh";

export type BecomeMethod = "sudo" | "su";

export type HostKeyPolicy = "off" | "accept-new" | "strict";

export type CertPolicy = "always" | "ifnotpresent" | "none";

export type RegistryScheme = "auto" | "https" | "http";

export type CniPlugin = "cilium" | "custom" | "none";

export type ClusterStatus =
  | "draft"
  | "configured"
  | "running"
  | "healthy"
  | "degraded"
  | "error";

export type ClusterPreset = "blank" | "single" | "ha3";

export type RevisionSource =
  | "webui"
  | "api_put"
  | "api_patch"
  | "yaml_import"
  | "clone"
  | "rollback"
  | "scale";

export type JobScope = "cluster" | "global";

export type JobStatus = "queued" | "running" | "succeeded" | "failed" | "cancelled";

export type JobConcurrencyClass = "mutating" | "readonly";

export type ExecutionEventKind =
  | "play_started"
  | "task_started"
  | "task_progress"
  | "task_finished"
  | "artifact_progress"
  | "log_line";

export type ApiErrorCode =
  | "INVALID_ARGUMENT"
  | "UNAUTHORIZED"
  | "NOT_FOUND"
  | "CONFLICT_ACTIVE_JOB"
  | "TEMPLATE_RENDER_ERROR"
  | "AUTH_RATE_LIMITED"
  | "INTERNAL_ERROR"
  | "UPSTREAM_UNREACHABLE";

export type PlaybookName =
  | "deploy"
  | "harden"
  | "scale-add"
  | "scale-remove"
  | "renew-certs"
  | "cleanup"
  | "download";

export type CleanupProfile = "rtkk" | "universal";

export type InspectionTrigger = "manual" | "scheduled" | "post_deploy";

export type InspectionStatus = "healthy" | "warn" | "critical" | "unreachable";

export type ProbeSeverity = "pass" | "warn" | "fail";

export type FixKind = "harden_tags" | "global_artifacts" | "manual";

export type BackupCategory = "kubeconfig" | "pki" | "systemd" | "containerd" | "manifest";

export type ArtifactUploadCategory = "bin" | "tar" | "images";

export const HARDEN_TAG_OPTIONS: readonly { readonly value: string; readonly label: string }[] = [
  { value: "ntp", label: "NTP 时钟" },
  { value: "baseline", label: "内核基线" },
  { value: "etcd", label: "etcd 调优" },
  { value: "kube-vip", label: "kube-vip" },
  { value: "cni", label: "Cilium CNI" },
  { value: "nodelocaldns", label: "NodeLocalDNS" },
  { value: "coredns", label: "CoreDNS" },
  { value: "kubelet", label: "Kubelet 参数" },
  { value: "openebs", label: "OpenEBS" },
  { value: "metrics-server", label: "Metrics Server" },
];

export function isTerminalJobStatus(status: JobStatus | string): boolean {
  return status === "succeeded" || status === "failed" || status === "cancelled";
}

export function clusterStatusLabel(status: ClusterStatus): string {
  switch (status) {
    case "draft":
      return "草稿";
    case "configured":
      return "已配置";
    case "running":
      return "执行中";
    case "healthy":
      return "健康";
    case "degraded":
      return "降级";
    case "error":
      return "异常";
  }
}

export function clusterStatusBorderColor(status: ClusterStatus): string {
  switch (status) {
    case "healthy":
      return "var(--success)";
    case "degraded":
    case "running":
      return "var(--warning)";
    case "error":
      return "var(--danger)";
    default:
      return "var(--border)";
  }
}
