//! Strongly-typed records and DTOs for the embedded `SQLite` multi-cluster store.

use serde::{Deserialize, Serialize};
use serde_json::Value;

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
    /// Clean-slate inventory skeleton (`skeletons/inventory.yaml`).
    Skeleton,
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
            Self::Skeleton => "skeleton",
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
            "skeleton" => Some(Self::Skeleton),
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
