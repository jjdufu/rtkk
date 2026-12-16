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

export type ArtifactUploadCategory = "bin" | "tar" | "debs" | "images";

export type TargetArch = "amd64" | "arm64";

export type ArtifactScope = "empty" | "cluster" | "cluster_unconfigured";

export type AssetKind = "playbook" | "role_tasks" | "role_defaults" | "template" | "images_spec";

export type AssetFormat = "yaml" | "gtmpl";

export interface StackVersionFieldMeta {
  readonly key:
    | "kube_version"
    | "etcd_version"
    | "containerd_version"
    | "runc_version"
    | "cni_version"
    | "helm_version"
    | "coredns_version"
    | "kube_vip_version"
    | "pause_version"
    | "nodelocaldns_version"
    | "cilium_version"
    | "cilium_envoy_version"
    | "openebs_version"
    | "metrics_server_version";
  readonly label: string;
  readonly group: "runtime" | "addons";
  readonly placeholder: string;
}

export const STACK_VERSION_FIELDS: readonly StackVersionFieldMeta[] = [
  { key: "kube_version", label: "Kubernetes", group: "runtime", placeholder: "v1.37.2" },
  { key: "etcd_version", label: "etcd", group: "runtime", placeholder: "v3.7.4" },
  { key: "containerd_version", label: "containerd", group: "runtime", placeholder: "2.4.2" },
  { key: "runc_version", label: "runc", group: "runtime", placeholder: "v1.5.3" },
  { key: "cni_version", label: "CNI Plugins", group: "runtime", placeholder: "v1.10.2" },
  { key: "helm_version", label: "Helm", group: "runtime", placeholder: "v4.4.1" },
  { key: "coredns_version", label: "CoreDNS", group: "addons", placeholder: "v1.14.1" },
  { key: "kube_vip_version", label: "kube-vip", group: "addons", placeholder: "v1.1.2" },
  { key: "pause_version", label: "Pause", group: "addons", placeholder: "3.10.2" },
  { key: "nodelocaldns_version", label: "NodeLocalDNS", group: "addons", placeholder: "1.26.7" },
  { key: "cilium_version", label: "Cilium", group: "addons", placeholder: "v1.20.4" },
  {
    key: "cilium_envoy_version",
    label: "Cilium Envoy",
    group: "addons",
    placeholder: "v1.39.0-1774011955-...",
  },
  { key: "openebs_version", label: "OpenEBS LocalPV", group: "addons", placeholder: "4.6.0" },
  { key: "metrics_server_version", label: "Metrics Server", group: "addons", placeholder: "v0.8.1" },
];

export const HARDEN_TAG_OPTIONS: readonly { readonly value: string; readonly label: string }[] = [
  { value: "ntp", label: "NTP 时钟" },
  { value: "dns", label: "DNS 解析" },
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
