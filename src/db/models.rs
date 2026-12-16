//! Strongly-typed records and DTOs for the embedded `SQLite` multi-cluster store.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// All 14 required Kubernetes and addon component version variable keys.
pub const REQUIRED_VERSION_KEYS: [&str; 14] = [
    "kube_version",
    "etcd_version",
    "containerd_version",
    "runc_version",
    "cni_version",
    "helm_version",
    "coredns_version",
    "kube_vip_version",
    "pause_version",
    "nodelocaldns_version",
    "cilium_version",
    "cilium_envoy_version",
    "openebs_version",
    "metrics_server_version",
];

/// Lifecycle status of a managed cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClusterStatus {
    /// Cluster created without a complete validated topology.
    Draft,
    /// Cluster topology and parameters are validated and ready for operations.
    Configured,
    /// A mutating orchestration job is currently executing on this cluster.
    Running,
    /// Latest infrastructure inspection passed with healthy score.
    Healthy,
    /// Latest infrastructure inspection reported warnings or degraded score.
    Degraded,
    /// Latest operation or inspection encountered a critical error.
    Error,
}

impl ClusterStatus {
    /// Returns the canonical database string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Configured => "configured",
            Self::Running => "running",
            Self::Healthy => "healthy",
            Self::Degraded => "degraded",
            Self::Error => "error",
        }
    }

    /// Parses a database string value into a [`ClusterStatus`].
    #[must_use]
    pub fn parse_db(raw: &str) -> Option<Self> {
        match raw {
            "draft" => Some(Self::Draft),
            "configured" => Some(Self::Configured),
            "running" => Some(Self::Running),
            "healthy" => Some(Self::Healthy),
            "degraded" => Some(Self::Degraded),
            "error" => Some(Self::Error),
            _ => None,
        }
    }
}

/// Origin of a cluster configuration revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevisionSource {
    /// Saved from the embedded Park UI.
    Webui,
    /// Full replacement via `PUT /config`.
    ApiPut,
    /// Partial merge patch via `PATCH /config`.
    ApiPatch,
    /// Imported from a `v0.0.7` or `v1.0` `YAML` document.
    YamlImport,
    /// Cloned from another cluster.
    Clone,
    /// Rolled back to an earlier revision.
    Rollback,
    /// Automatically updated after a Worker scale-out or scale-in operation.
    Scale,
}

impl RevisionSource {
    /// Returns the canonical database string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Webui => "webui",
            Self::ApiPut => "api_put",
            Self::ApiPatch => "api_patch",
            Self::YamlImport => "yaml_import",
            Self::Clone => "clone",
            Self::Rollback => "rollback",
            Self::Scale => "scale",
        }
    }

    /// Parses a database string value into a [`RevisionSource`].
    #[must_use]
    pub fn parse_db(raw: &str) -> Option<Self> {
        match raw {
            "webui" => Some(Self::Webui),
            "api_put" => Some(Self::ApiPut),
            "api_patch" => Some(Self::ApiPatch),
            "yaml_import" => Some(Self::YamlImport),
            "clone" => Some(Self::Clone),
            "rollback" => Some(Self::Rollback),
            "scale" => Some(Self::Scale),
            _ => None,
        }
    }
}

/// Category of an official read-only embedded orchestration asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    /// Top-level playbook file (`playbooks/<name>.yaml`).
    Playbook,
    /// Role task list (`roles/<role>/tasks/main.yaml`).
    RoleTasks,
    /// Role default variables (`roles/<role>/defaults/main.yaml`).
    RoleDefaults,
    /// System Go template (`templates/<name>.gtmpl`).
    Template,
    /// Container image specification (`specs/images.yaml`).
    ImagesSpec,
}

impl AssetKind {
    /// Returns the canonical database string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Playbook => "playbook",
            Self::RoleTasks => "role_tasks",
            Self::RoleDefaults => "role_defaults",
            Self::Template => "template",
            Self::ImagesSpec => "images_spec",
        }
    }

    /// Parses a database string value into an [`AssetKind`].
    #[must_use]
    pub fn parse_db(raw: &str) -> Option<Self> {
        match raw {
            "playbook" => Some(Self::Playbook),
            "role_tasks" => Some(Self::RoleTasks),
            "role_defaults" => Some(Self::RoleDefaults),
            "template" => Some(Self::Template),
            "images_spec" => Some(Self::ImagesSpec),
            _ => None,
        }
    }
}

/// Serialization format of a built-in orchestration asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetFormat {
    /// Standard `YAML` document.
    Yaml,
    /// Go `text/template` source file.
    Gtmpl,
}

impl AssetFormat {
    /// Returns the canonical database string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Yaml => "yaml",
            Self::Gtmpl => "gtmpl",
        }
    }

    /// Parses a database string value into an [`AssetFormat`].
    #[must_use]
    pub fn parse_db(raw: &str) -> Option<Self> {
        match raw {
            "yaml" => Some(Self::Yaml),
            "gtmpl" => Some(Self::Gtmpl),
            _ => None,
        }
    }
}

/// Execution scope of an asynchronous job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobScope {
    /// Job scoped to a specific cluster.
    Cluster,
    /// Platform-wide job (such as global artifact cache downloads).
    Global,
}

impl JobScope {
    /// Returns the canonical database string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cluster => "cluster",
            Self::Global => "global",
        }
    }

    /// Parses a database string value into a [`JobScope`].
    #[must_use]
    pub fn parse_db(raw: &str) -> Option<Self> {
        match raw {
            "cluster" => Some(Self::Cluster),
            "global" => Some(Self::Global),
            _ => None,
        }
    }
}

/// Concurrency classification of an asynchronous job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConcurrencyClass {
    /// Job mutates cluster state or shared artifact cache.
    Mutating,
    /// Read-only inspection or diagnostic job.
    Readonly,
}

impl ConcurrencyClass {
    /// Returns the canonical database string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mutating => "mutating",
            Self::Readonly => "readonly",
        }
    }

    /// Parses a database string value into a [`ConcurrencyClass`].
    #[must_use]
    pub fn parse_db(raw: &str) -> Option<Self> {
        match raw {
            "mutating" => Some(Self::Mutating),
            "readonly" => Some(Self::Readonly),
            _ => None,
        }
    }
}

/// Execution state of an asynchronous job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    /// Currently running.
    Running,
    /// Completed without errors.
    Succeeded,
    /// Terminated with an error.
    Failed,
    /// Cancelled cooperatively by user request.
    Cancelled,
}

impl JobStatus {
    /// Returns the canonical database string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// Parses a database string value into a [`JobStatus`].
    #[must_use]
    pub fn parse_db(raw: &str) -> Option<Self> {
        match raw {
            "running" => Some(Self::Running),
            "succeeded" => Some(Self::Succeeded),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

/// Classification of an encrypted cluster backup snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupCategory {
    /// Cluster administrator kubeconfig (`admin.conf`).
    Kubeconfig,
    /// Node `PKI` certificate or key backup.
    Pki,
    /// Systemd service unit or drop-in configuration.
    Systemd,
    /// Containerd runtime configuration.
    Containerd,
    /// Static pod or addon `YAML` manifest.
    Manifest,
}

impl BackupCategory {
    /// Returns the canonical database string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Kubeconfig => "kubeconfig",
            Self::Pki => "pki",
            Self::Systemd => "systemd",
            Self::Containerd => "containerd",
            Self::Manifest => "manifest",
        }
    }

    /// Parses a database string value into a [`BackupCategory`].
    #[must_use]
    pub fn parse_db(raw: &str) -> Option<Self> {
        match raw {
            "kubeconfig" => Some(Self::Kubeconfig),
            "pki" => Some(Self::Pki),
            "systemd" => Some(Self::Systemd),
            "containerd" => Some(Self::Containerd),
            "manifest" => Some(Self::Manifest),
            _ => None,
        }
    }
}

/// Trigger source for an infrastructure health inspection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InspectionTrigger {
    /// Triggered on demand by user or automation API.
    Manual,
    /// Triggered automatically by the background monitor scheduler.
    Scheduled,
    /// Triggered automatically after a successful `deploy` job.
    PostDeploy,
    /// Triggered automatically after a successful `harden` job.
    PostHarden,
}

impl InspectionTrigger {
    /// Returns the canonical database string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Scheduled => "scheduled",
            Self::PostDeploy => "post_deploy",
            Self::PostHarden => "post_harden",
        }
    }

    /// Parses a database string value into an [`InspectionTrigger`].
    #[must_use]
    pub fn parse_db(raw: &str) -> Option<Self> {
        match raw {
            "manual" => Some(Self::Manual),
            "scheduled" => Some(Self::Scheduled),
            "post_deploy" => Some(Self::PostDeploy),
            "post_harden" => Some(Self::PostHarden),
            _ => None,
        }
    }
}

/// Aggregate health verdict of a cluster inspection run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InspectionStatus {
    /// All probes passed without drift or error.
    Healthy,
    /// One or more non-critical drift warnings were detected.
    Warn,
    /// One or more critical failures were detected or score fell below threshold.
    Critical,
    /// Control plane and all hosts were unreachable.
    Unreachable,
}

impl InspectionStatus {
    /// Returns the canonical database string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Warn => "warn",
            Self::Critical => "critical",
            Self::Unreachable => "unreachable",
        }
    }

    /// Parses a database string value into an [`InspectionStatus`].
    #[must_use]
    pub fn parse_db(raw: &str) -> Option<Self> {
        match raw {
            "healthy" => Some(Self::Healthy),
            "warn" => Some(Self::Warn),
            "critical" => Some(Self::Critical),
            "unreachable" => Some(Self::Unreachable),
            _ => None,
        }
    }
}

/// Persistent metadata row in the `clusters` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterRecord {
    /// Stable unique cluster identifier.
    pub id: String,
    /// Unique human-readable cluster name.
    pub name: String,
    /// Optional short description.
    pub description: String,
    /// Current lifecycle status.
    pub status: ClusterStatus,
    /// Whether the cluster has a complete, runnable topology configuration.
    pub configured: bool,
    /// Latest configuration revision number (`0` when no revision exists yet).
    pub current_revision: i64,
    /// Latest `0..=100` health score, if inspected.
    pub health_score: Option<i64>,
    /// Epoch milliseconds of the latest inspection, if any.
    pub last_inspected_ms: Option<i64>,
    /// Whether background periodic monitoring is enabled.
    pub monitor_enabled: bool,
    /// Periodic monitoring interval in seconds (enforced `>= 300`).
    pub monitor_interval_s: i64,
    /// Creation timestamp in Unix epoch milliseconds.
    pub created_at_ms: i64,
    /// Last modification timestamp in Unix epoch milliseconds.
    pub updated_at_ms: i64,
}

/// Parameters for creating a new cluster row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateClusterInput {
    /// Unique cluster identifier.
    pub id: String,
    /// Unique cluster name.
    pub name: String,
    /// Optional description.
    pub description: String,
    /// Initial lifecycle status.
    pub status: ClusterStatus,
    /// Whether initial configuration is complete.
    pub configured: bool,
    /// Whether background monitoring starts enabled.
    pub monitor_enabled: bool,
    /// Periodic monitoring interval in seconds (must be `>= 300`).
    pub monitor_interval_s: i64,
}

/// Parameters for updating mutable cluster metadata fields.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdateClusterInput {
    /// Optional replacement cluster name.
    pub name: Option<String>,
    /// Optional replacement description.
    pub description: Option<String>,
    /// Optional replacement lifecycle status.
    pub status: Option<ClusterStatus>,
    /// Optional replacement configured flag.
    pub configured: Option<bool>,
    /// Optional replacement monitor enabled flag.
    pub monitor_enabled: Option<bool>,
    /// Optional replacement monitor interval in seconds (`>= 300`).
    pub monitor_interval_s: Option<i64>,
}

/// Persistent row in `cluster_config_revisions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterRevisionRecord {
    /// Auto-increment primary key.
    pub id: i64,
    /// Owning cluster identifier.
    pub cluster_id: String,
    /// Monotonically increasing revision number per cluster.
    pub revision: i64,
    /// Non-sensitive cluster `vars` JSON object.
    pub vars_json: Value,
    /// Cluster `hosts` JSON object.
    pub hosts_json: Value,
    /// Cluster `roles` JSON object.
    pub roles_json: Value,
    /// Cluster `role_vars` JSON object.
    pub role_vars_json: Value,
    /// Short human-readable note describing this revision.
    pub change_note: String,
    /// Source of this revision.
    pub source: RevisionSource,
    /// Creation timestamp in Unix epoch milliseconds.
    pub created_at_ms: i64,
}

/// Parameters for inserting a new configuration revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateRevisionInput {
    /// Owning cluster identifier.
    pub cluster_id: String,
    /// Non-sensitive `vars` JSON object.
    pub vars_json: Value,
    /// `hosts` JSON object.
    pub hosts_json: Value,
    /// `roles` JSON object.
    pub roles_json: Value,
    /// `role_vars` JSON object.
    pub role_vars_json: Value,
    /// Short note describing the change.
    pub change_note: String,
    /// Origin of the revision.
    pub source: RevisionSource,
    /// Updated `configured` flag on the parent cluster.
    pub configured: bool,
    /// Optional updated status on the parent cluster.
    pub status: Option<ClusterStatus>,
}

/// Redacted metadata for an encrypted secret stored in `cluster_secrets`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterSecretMeta {
    /// Owning cluster identifier.
    pub cluster_id: String,
    /// Logical secret key name (e.g. `ssh_private_key`, `registry_password`).
    pub secret_key: String,
    /// Envelope encryption algorithm identifier.
    pub enc_alg: String,
    /// First 12 lowercase hex characters of `SHA-256(plaintext)`.
    pub fingerprint: String,
    /// Last update timestamp in Unix epoch milliseconds.
    pub updated_at_ms: i64,
}

/// Persistent row in `builtin_assets`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuiltinAssetRecord {
    /// Canonical normalized asset primary key (e.g. `playbooks/deploy.yaml`).
    pub asset_path: String,
    /// Asset category.
    pub kind: AssetKind,
    /// Logical name unique within `kind`.
    pub logical_name: String,
    /// Document format (`yaml` or `gtmpl`).
    pub format: AssetFormat,
    /// Binary version that wrote this asset.
    pub builtin_version: String,
    /// Full UTF-8 source text.
    pub content: String,
    /// Full 64-character lowercase hex `SHA-256` digest of `content`.
    pub content_sha256: String,
    /// Last update timestamp in Unix epoch milliseconds.
    pub updated_at_ms: i64,
}

/// Summary returned after reconciling compiled-in assets on startup.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    /// Number of assets inserted or updated because content or version changed.
    pub upserted: usize,
    /// Number of assets already matching the compiled-in content and version.
    pub unchanged: usize,
    /// Number of obsolete asset rows removed from the database.
    pub deleted: usize,
}

/// Persistent row in `cluster_manifests`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterManifestRecord {
    /// Auto-increment primary key.
    pub id: i64,
    /// Owning cluster identifier.
    pub cluster_id: String,
    /// Unique manifest filename within the cluster.
    pub name: String,
    /// Whether the manifest is active during deployment and hardening.
    pub enabled: bool,
    /// Deterministic ascending apply order.
    pub apply_order: i64,
    /// Whether `content` should be evaluated as a Go template (`gtmpl`).
    pub is_template: bool,
    /// Raw manifest or template text.
    pub content: String,
    /// Lowercase hex `SHA-256` digest of `content`.
    pub content_sha256: String,
    /// Last update timestamp in Unix epoch milliseconds.
    pub updated_at_ms: i64,
}

/// Parameters for creating or updating a cluster custom manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertManifestInput {
    /// Owning cluster identifier.
    pub cluster_id: String,
    /// Manifest name unique within the cluster.
    pub name: String,
    /// Enabled flag.
    pub enabled: bool,
    /// Ascending apply order.
    pub apply_order: i64,
    /// Template rendering toggle.
    pub is_template: bool,
    /// UTF-8 manifest source content.
    pub content: String,
}

/// Persistent row in `jobs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRecord {
    /// Unique job identifier.
    pub id: String,
    /// Execution scope (`cluster` or `global`).
    pub scope: JobScope,
    /// Owning cluster identifier when `scope == JobScope::Cluster`.
    pub cluster_id: Option<String>,
    /// Operation kind (e.g. `deploy`, `harden`, `artifacts_download`).
    pub kind: String,
    /// Short human-readable job title.
    pub title: String,
    /// Concurrency classification (`mutating` or `readonly`).
    pub concurrency_class: ConcurrencyClass,
    /// Current lifecycle status.
    pub status: JobStatus,
    /// Serialized request parameters JSON.
    pub params_json: Value,
    /// Serialized per-host execution statistics JSON.
    pub host_stats_json: Value,
    /// Optional terminal error summary.
    pub error: Option<String>,
    /// Job creation timestamp in Unix epoch milliseconds.
    pub created_at_ms: i64,
    /// Job execution start timestamp in Unix epoch milliseconds.
    pub started_at_ms: i64,
    /// Job completion timestamp in Unix epoch milliseconds, if finished.
    pub finished_at_ms: Option<i64>,
}

/// Parameters for creating a new job record in `running` state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateJobInput {
    /// Unique job identifier.
    pub id: String,
    /// Scope (`cluster` or `global`).
    pub scope: JobScope,
    /// Owning cluster ID (`Some` for cluster scope, `None` for global scope).
    pub cluster_id: Option<String>,
    /// Operation kind identifier.
    pub kind: String,
    /// Short job title.
    pub title: String,
    /// Concurrency class.
    pub concurrency_class: ConcurrencyClass,
    /// Initial parameters JSON.
    pub params_json: Value,
}

/// Parameters for finalizing a job record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishJobInput {
    /// Job identifier to finalize.
    pub id: String,
    /// Terminal status (`Succeeded`, `Failed`, or `Cancelled`).
    pub status: JobStatus,
    /// Final per-host execution statistics JSON.
    pub host_stats_json: Value,
    /// Optional terminal error message.
    pub error: Option<String>,
}

/// Filter options when querying `jobs`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JobListFilter {
    /// Optional scope filter.
    pub scope: Option<JobScope>,
    /// Optional cluster ID filter.
    pub cluster_id: Option<String>,
    /// Optional status filter.
    pub status: Option<JobStatus>,
    /// Maximum number of rows to return (clamped to `1..=500`).
    pub limit: usize,
    /// Optional pagination cursor (return rows with `created_at_ms < cursor_ms`).
    pub before_created_ms: Option<i64>,
}

/// Persistent row in `job_events`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobEventRecord {
    /// Owning job identifier.
    pub job_id: String,
    /// Strictly increasing per-job sequence number.
    pub seq: i64,
    /// Event timestamp in Unix epoch milliseconds.
    pub ts_ms: i64,
    /// Event kind discriminator.
    pub event_kind: String,
    /// Optional target hostname.
    pub host: Option<String>,
    /// Whether this event indicates a task or host failure.
    pub failed: bool,
    /// Serialized event payload JSON.
    pub payload_json: Value,
}

/// Public certificate metadata row from `certificates` (never contains private key bytes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CertificateRecord {
    /// Auto-increment primary key.
    pub id: i64,
    /// Owning cluster identifier (`None` for global certificates).
    pub cluster_id: Option<String>,
    /// Logical certificate path (e.g. `etcd/ca`, `etcd/server-node1`).
    pub logical_path: String,
    /// Subject Common Name.
    pub cn: String,
    /// Issuer Common Name.
    pub issuer: String,
    /// Whether this certificate is a Certificate Authority.
    pub is_ca: bool,
    /// Subject Alternative Names list.
    pub sans: Vec<String>,
    /// Validity start timestamp in Unix epoch milliseconds.
    pub not_before_ms: i64,
    /// Validity expiration timestamp in Unix epoch milliseconds.
    pub not_after_ms: i64,
    /// Public `X.509` certificate PEM text.
    pub cert_pem: String,
    /// Lowercase hex `SHA-256` digest of `cert_pem`.
    pub cert_sha256: String,
    /// Whether an encrypted private key is stored alongside this certificate.
    pub has_private_key: bool,
    /// Optional `SHA-256` digest of the plaintext private key PEM.
    pub key_sha256: Option<String>,
    /// Creation timestamp in Unix epoch milliseconds.
    pub created_at_ms: i64,
    /// Last update timestamp in Unix epoch milliseconds.
    pub updated_at_ms: i64,
}

/// Decrypted certificate and optional private key pair for internal engine consumption only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertificatePair {
    /// Public certificate metadata and PEM.
    pub record: CertificateRecord,
    /// Decrypted private key PEM, if stored.
    pub key_pem: Option<String>,
}

/// Parameters for storing or updating an `X.509` certificate and optional private key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertCertificateInput {
    /// Owning cluster identifier (`None` for global scope).
    pub cluster_id: Option<String>,
    /// Logical certificate path unique within scope.
    pub logical_path: String,
    /// Subject Common Name.
    pub cn: String,
    /// Issuer Common Name.
    pub issuer: String,
    /// Whether this certificate is a CA.
    pub is_ca: bool,
    /// Subject Alternative Names.
    pub sans: Vec<String>,
    /// Validity start in Unix epoch milliseconds.
    pub not_before_ms: i64,
    /// Validity expiration in Unix epoch milliseconds.
    pub not_after_ms: i64,
    /// Public certificate PEM text.
    pub cert_pem: String,
    /// Optional plaintext private key PEM to encrypt before persistence.
    pub key_pem: Option<String>,
}

/// Public metadata row from `backups` (never contains encrypted or plaintext payload bytes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupRecord {
    /// Auto-increment primary key.
    pub id: i64,
    /// Owning cluster identifier.
    pub cluster_id: String,
    /// Source node IP or hostname.
    pub node_ip: String,
    /// Backup category.
    pub category: BackupCategory,
    /// Relative logical path unique within the cluster.
    pub rel_path: String,
    /// Plaintext payload size in bytes.
    pub size_bytes: i64,
    /// Lowercase hex `SHA-256` digest of plaintext payload.
    pub sha256: String,
    /// Collection timestamp in Unix epoch milliseconds.
    pub collected_at_ms: i64,
}

/// Decrypted backup record returned for authorized archive or kubeconfig export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupWithContent {
    /// Public backup metadata.
    pub record: BackupRecord,
    /// Decrypted plaintext bytes.
    pub plaintext: Vec<u8>,
}

/// Persistent row in `cluster_inspections`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InspectionRecord {
    /// Auto-increment primary key.
    pub id: i64,
    /// Owning cluster identifier.
    pub cluster_id: String,
    /// What triggered this inspection.
    pub trigger_source: InspectionTrigger,
    /// Overall health classification.
    pub status: InspectionStatus,
    /// Aggregate health score (`0..=100`).
    pub score: i64,
    /// Structured summary JSON object.
    pub summary_json: Value,
    /// Structured array of 12 probe findings.
    pub findings_json: Value,
    /// Total execution duration in milliseconds.
    pub duration_ms: i64,
    /// Creation timestamp in Unix epoch milliseconds.
    pub created_at_ms: i64,
}

/// Parameters for persisting a newly completed inspection report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateInspectionInput {
    /// Owning cluster identifier.
    pub cluster_id: String,
    /// Trigger source.
    pub trigger_source: InspectionTrigger,
    /// Overall health verdict.
    pub status: InspectionStatus,
    /// Aggregate health score (`0..=100`).
    pub score: i64,
    /// Summary JSON payload.
    pub summary_json: Value,
    /// Findings JSON array payload.
    pub findings_json: Value,
    /// Execution duration in milliseconds.
    pub duration_ms: i64,
}

/// Platform-wide aggregate counters for `/api/v1/system/overview`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemOverviewStats {
    /// Total registered clusters.
    pub total_clusters: i64,
    /// Clusters in `healthy` status.
    pub healthy_clusters: i64,
    /// Clusters in `degraded` status.
    pub degraded_clusters: i64,
    /// Clusters in `error` status.
    pub error_clusters: i64,
    /// Clusters in `running` status.
    pub running_clusters: i64,
    /// Clusters in `draft` or `configured` status.
    pub pending_clusters: i64,
    /// Number of currently running cluster-scoped jobs.
    pub active_cluster_jobs: i64,
    /// Number of currently running global-scoped jobs.
    pub active_global_jobs: i64,
}

/// Complete 14-component Kubernetes and addon version specification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackVersions {
    /// Kubernetes release version (e.g. `v1.37.2`).
    pub kube_version: String,
    /// External etcd release version (e.g. `v3.7.4`).
    pub etcd_version: String,
    /// Containerd release version (e.g. `2.4.2`).
    pub containerd_version: String,
    /// runc release version (e.g. `v1.5.3`).
    pub runc_version: String,
    /// CNI plugins release version (e.g. `v1.10.0`).
    pub cni_version: String,
    /// Helm release version (e.g. `v4.3.2`).
    pub helm_version: String,
    /// `CoreDNS` image tag (e.g. `v1.14.6`).
    pub coredns_version: String,
    /// kube-vip image tag (e.g. `v1.3.2`).
    pub kube_vip_version: String,
    /// Sandbox pause image tag (e.g. `3.10.2`).
    pub pause_version: String,
    /// `NodeLocalDNS` image tag (e.g. `1.27.1`).
    pub nodelocaldns_version: String,
    /// Cilium image & chart version (e.g. `v1.20.5`).
    pub cilium_version: String,
    /// Cilium Envoy image tag (may include build commit suffix).
    pub cilium_envoy_version: String,
    /// `OpenEBS` `LocalPV` provisioner tag (e.g. `4.6.0`).
    pub openebs_version: String,
    /// Metrics Server image tag (e.g. `v0.8.1`).
    pub metrics_server_version: String,
}

impl StackVersions {
    /// Iterates over all 14 `(key, value)` pairs in canonical order.
    #[must_use]
    pub fn entries(&self) -> [(&'static str, &str); 14] {
        [
            ("kube_version", self.kube_version.as_str()),
            ("etcd_version", self.etcd_version.as_str()),
            ("containerd_version", self.containerd_version.as_str()),
            ("runc_version", self.runc_version.as_str()),
            ("cni_version", self.cni_version.as_str()),
            ("helm_version", self.helm_version.as_str()),
            ("coredns_version", self.coredns_version.as_str()),
            ("kube_vip_version", self.kube_vip_version.as_str()),
            ("pause_version", self.pause_version.as_str()),
            ("nodelocaldns_version", self.nodelocaldns_version.as_str()),
            ("cilium_version", self.cilium_version.as_str()),
            ("cilium_envoy_version", self.cilium_envoy_version.as_str()),
            ("openebs_version", self.openebs_version.as_str()),
            (
                "metrics_server_version",
                self.metrics_server_version.as_str(),
            ),
        ]
    }

    /// Converts all 14 versions into a JSON object map for inventory variable merging.
    #[must_use]
    pub fn to_json_map(&self) -> Map<String, Value> {
        let mut map = Map::with_capacity(14);
        for (k, v) in self.entries() {
            map.insert(k.to_owned(), Value::String(v.trim().to_owned()));
        }
        map
    }

    /// Validates that all 14 component versions are non-empty safe single path segments.
    ///
    /// # Errors
    ///
    /// Returns [`crate::error::RtkkError::Storage`] if any version is blank or contains unsafe path characters.
    pub fn validate(&self) -> Result<(), crate::error::RtkkError> {
        for (k, v) in self.entries() {
            crate::db::artifact_paths::validate_path_segment(k, v)?;
        }
        Ok(())
    }

    /// Returns a list of missing or blank required version keys in `vars`.
    #[must_use]
    pub fn missing_keys_in_vars(vars: &Map<String, Value>) -> Vec<&'static str> {
        REQUIRED_VERSION_KEYS
            .iter()
            .copied()
            .filter(|key| {
                vars.get(*key)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .is_none_or(str::is_empty)
            })
            .collect()
    }
}

fn default_download_arch() -> String {
    "amd64".to_owned()
}

const fn default_http_timeout_secs() -> u64 {
    600
}

const fn default_retries() -> u32 {
    3
}

const fn default_layer_concurrency() -> usize {
    4
}

/// Global offline binary/chart download source URLs and OCI image pull acceleration settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactSources {
    /// Default target CPU architecture (`amd64` or `arm64`).
    #[serde(default = "default_download_arch")]
    pub download_arch: String,
    /// Kubernetes release binary base URL (`download_k8s_base_url`).
    pub k8s_base_url: String,
    /// GitHub release asset base URL (`download_github_base_url`).
    pub github_base_url: String,
    /// Helm release archive base URL (`download_helm_base_url`).
    pub helm_base_url: String,
    /// Cilium Helm chart base URL (`download_cilium_helm_base_url`).
    pub cilium_helm_base_url: String,
    /// Upstream OCI registry pull acceleration mirror map (`image_sync.source_mirrors`).
    #[serde(default)]
    pub source_mirrors: BTreeMap<String, String>,
    /// HTTP client timeout in seconds (`image_sync.http_timeout_secs`).
    #[serde(default = "default_http_timeout_secs")]
    pub http_timeout_secs: u64,
    /// Maximum retry attempts (`image_sync.retries`).
    #[serde(default = "default_retries")]
    pub retries: u32,
    /// Concurrent OCI layer downloads (`image_sync.layer_concurrency`).
    #[serde(default = "default_layer_concurrency")]
    pub layer_concurrency: usize,
    /// Skip TLS certificate verification for download/pull sources (`image_sync.insecure`).
    #[serde(default)]
    pub insecure: bool,
}

impl ArtifactSources {
    /// Validates architecture, URL schemes (`http`/`https`), and positive transport bounds.
    ///
    /// # Errors
    ///
    /// Returns [`crate::error::RtkkError::Storage`] if any field is invalid.
    pub fn validate(&self) -> Result<(), crate::error::RtkkError> {
        crate::db::artifact_paths::validate_arch(&self.download_arch)?;
        validate_http_url("k8s_base_url", &self.k8s_base_url)?;
        validate_http_url("github_base_url", &self.github_base_url)?;
        validate_http_url("helm_base_url", &self.helm_base_url)?;
        validate_http_url("cilium_helm_base_url", &self.cilium_helm_base_url)?;
        for (registry_host, mirror_val) in &self.source_mirrors {
            if registry_host.trim().is_empty() {
                return Err(crate::error::RtkkError::Storage(
                    "source_mirrors registry host key cannot be empty".to_owned(),
                ));
            }
            let trimmed_val = mirror_val.trim();
            if !trimmed_val.is_empty() && trimmed_val.contains('@') {
                return Err(crate::error::RtkkError::Storage(format!(
                    "source_mirrors entry for '{registry_host}' must not embed credentials"
                )));
            }
        }
        if self.http_timeout_secs == 0 {
            return Err(crate::error::RtkkError::Storage(
                "http_timeout_secs must be >= 1".to_owned(),
            ));
        }
        if self.layer_concurrency == 0 {
            return Err(crate::error::RtkkError::Storage(
                "layer_concurrency must be >= 1".to_owned(),
            ));
        }
        Ok(())
    }

    /// Expands this configuration into inventory top-level variable keys (`download_*`, `image_sync.*`).
    #[must_use]
    pub fn to_inventory_vars(&self) -> Map<String, Value> {
        let mut out = Map::new();
        out.insert(
            "download_arch".to_owned(),
            Value::String(self.download_arch.trim().to_owned()),
        );
        out.insert(
            "download_k8s_base_url".to_owned(),
            Value::String(self.k8s_base_url.trim().to_owned()),
        );
        out.insert(
            "download_github_base_url".to_owned(),
            Value::String(self.github_base_url.trim().to_owned()),
        );
        out.insert(
            "download_helm_base_url".to_owned(),
            Value::String(self.helm_base_url.trim().to_owned()),
        );
        out.insert(
            "download_cilium_helm_base_url".to_owned(),
            Value::String(self.cilium_helm_base_url.trim().to_owned()),
        );

        let mut mirrors_map = Map::new();
        for (k, v) in &self.source_mirrors {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                mirrors_map.insert(k.trim().to_owned(), Value::String(trimmed.to_owned()));
            }
        }
        let mut image_sync = Map::new();
        image_sync.insert("source_mirrors".to_owned(), Value::Object(mirrors_map));
        image_sync.insert(
            "http_timeout_secs".to_owned(),
            Value::Number(self.http_timeout_secs.into()),
        );
        image_sync.insert("retries".to_owned(), Value::Number(self.retries.into()));
        image_sync.insert(
            "layer_concurrency".to_owned(),
            Value::Number(self.layer_concurrency.into()),
        );
        image_sync.insert("insecure".to_owned(), Value::Bool(self.insecure));

        out.insert("image_sync".to_owned(), Value::Object(image_sync));
        out
    }
}

fn validate_http_url(field: &str, raw: &str) -> Result<(), crate::error::RtkkError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(crate::error::RtkkError::Storage(format!(
            "{field} cannot be empty"
        )));
    }
    let after_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .ok_or_else(|| {
            crate::error::RtkkError::Storage(format!(
                "{field} must start with 'http://' or 'https://'"
            ))
        })?;
    let authority = after_scheme.split('/').next().unwrap_or("");
    if authority.is_empty() {
        return Err(crate::error::RtkkError::Storage(format!(
            "{field} must include a host"
        )));
    }
    if authority.contains('@') {
        return Err(crate::error::RtkkError::Storage(format!(
            "{field} must not contain embedded userinfo credentials"
        )));
    }
    Ok(())
}

/// Creation origin of an entry in `asset_overrides`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetOverrideSource {
    /// Edited directly in the `WebUI` editor.
    Webui,
    /// Batch-imported via `POST /api/v1/assets/import`.
    Import,
}

impl AssetOverrideSource {
    /// Returns the canonical database string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Webui => "webui",
            Self::Import => "import",
        }
    }

    /// Parses a database string value into an [`AssetOverrideSource`].
    #[must_use]
    pub fn parse_db(raw: &str) -> Option<Self> {
        match raw {
            "webui" => Some(Self::Webui),
            "import" => Some(Self::Import),
            _ => None,
        }
    }
}

/// Persistent row in `asset_overrides`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetOverrideRecord {
    /// Canonical official asset path primary key.
    pub asset_path: String,
    /// Asset kind matching `builtin_assets`.
    pub kind: AssetKind,
    /// Logical name matching `builtin_assets`.
    pub logical_name: String,
    /// Format (`yaml` or `gtmpl`).
    pub format: AssetFormat,
    /// Overridden UTF-8 content.
    pub content: String,
    /// Lowercase hex `SHA-256` digest of `content`.
    pub content_sha256: String,
    /// `builtin_assets.content_sha256` at the time this override was saved.
    pub base_builtin_sha256: String,
    /// Origin of this override (`webui` or `import`).
    pub source: AssetOverrideSource,
    /// Optional operator note.
    pub note: String,
    /// Last modification timestamp in Unix epoch milliseconds.
    pub updated_at_ms: i64,
}

/// Parameters for creating or updating an `asset_overrides` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertAssetOverrideInput {
    /// Canonical official asset path.
    pub asset_path: String,
    /// Asset kind.
    pub kind: AssetKind,
    /// Logical name.
    pub logical_name: String,
    /// Format (`yaml` or `gtmpl`).
    pub format: AssetFormat,
    /// Validated override content.
    pub content: String,
    /// Baseline `builtin_assets.content_sha256` recorded for drift detection.
    pub base_builtin_sha256: String,
    /// Override source (`webui` or `import`).
    pub source: AssetOverrideSource,
    /// Optional operator note.
    pub note: String,
}

/// Joined view of an official built-in asset and its optional user override.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveAssetDetail {
    /// Canonical asset path.
    pub asset_path: String,
    /// Asset category.
    pub kind: AssetKind,
    /// Logical name.
    pub logical_name: String,
    /// Document format (`yaml` or `gtmpl`).
    pub format: AssetFormat,
    /// Binary version that wrote the built-in baseline.
    pub builtin_version: String,
    /// Official built-in content.
    pub builtin_content: String,
    /// `SHA-256` digest of `builtin_content`.
    pub builtin_sha256: String,
    /// Active effective content (override if present, else built-in).
    pub effective_content: String,
    /// `SHA-256` digest of `effective_content`.
    pub effective_sha256: String,
    /// Whether an active user override exists in `asset_overrides`.
    pub is_overridden: bool,
    /// `true` when `is_overridden` and `base_builtin_sha256 != builtin_sha256` (binary upgraded).
    pub base_drifted: bool,
    /// Baseline `SHA-256` recorded when the override was written, if overridden.
    pub base_builtin_sha256: Option<String>,
    /// Override source, if overridden.
    pub override_source: Option<AssetOverrideSource>,
    /// Override operator note, if overridden.
    pub override_note: Option<String>,
    /// Last modification timestamp of the active version in Unix epoch milliseconds.
    pub updated_at_ms: i64,
}
