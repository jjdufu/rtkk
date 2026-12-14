//! Quantitative `0..=100` infrastructure health scoring and structured remediation mapping.

use crate::db::models::InspectionStatus;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Severity outcome of an individual infrastructure health probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeSeverity {
    /// Target matches baseline without drift.
    Pass,
    /// Non-critical drift or threshold warning detected.
    Warn,
    /// Critical failure or unavailability detected.
    Fail,
}

/// Automated or manual remediation category associated with a probe finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FixKind {
    /// Converge automatically via `harden` playbook with `fix_target` tags.
    HardenTags,
    /// Resolve via platform-level global artifacts or registry management.
    GlobalArtifacts,
    /// Requires manual operator investigation or node recovery.
    Manual,
}

/// Result emitted by one of the 12 golden read-only infrastructure probes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeFinding {
    /// Canonical probe code (e.g. `ETCD_QUORUM_AND_DB`, `CILIUM_KPR_CLEANLINESS`).
    pub code: String,
    /// Display title of the check.
    pub title: String,
    /// Severity level.
    pub severity: ProbeSeverity,
    /// Score deduction applied when not `Pass` (`0` when `Pass`).
    pub penalty: i64,
    /// Observed runtime value summary.
    pub actual: String,
    /// Expected baseline target summary.
    pub expected: String,
    /// Human-readable diagnostic detail.
    pub detail: String,
    /// Affected hostnames, if host-specific.
    pub affected_hosts: Vec<String>,
    /// Remediation classification.
    pub fix_kind: FixKind,
    /// Target `harden` tags when `fix_kind == FixKind::HardenTags`.
    pub fix_target: Vec<String>,
    /// Probe execution time in milliseconds.
    pub duration_ms: u64,
}

/// Compact summary persisted in `cluster_inspections.summary_json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InspectionSummary {
    /// Count of probes reporting `Pass`.
    pub passed: usize,
    /// Count of probes reporting `Warn`.
    pub warned: usize,
    /// Count of probes reporting `Fail`.
    pub failed: usize,
    /// Deduplicated sorted list of `harden` tags suggested by `Warn`/`Fail` findings.
    pub recommended_harden_tags: Vec<String>,
    /// Whether global artifacts or registry remediation is recommended.
    pub needs_global_artifacts: bool,
    /// Total hosts checked.
    pub total_hosts: usize,
    /// Hosts unreachable over SSH/Local during this inspection.
    pub unreachable_hosts: Vec<String>,
}

/// Evaluated aggregate verdict ready for `SQLite` persistence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectionEvaluation {
    /// Aggregate health status (`healthy`, `warn`, `critical`, `unreachable`).
    pub status: InspectionStatus,
    /// Clamped `0..=100` health score.
    pub score: i64,
    /// Aggregated summary metrics and deduplicated remediation tags.
    pub summary: InspectionSummary,
    /// All 12 probe findings.
    pub findings: Vec<ProbeFinding>,
}

/// Computes the aggregate `0..=100` score, health verdict, and deduplicated `harden_tags`.
#[must_use]
pub fn evaluate_findings(
    findings: Vec<ProbeFinding>,
    total_hosts: usize,
    unreachable_hosts: Vec<String>,
) -> InspectionEvaluation {
    let all_unreachable = total_hosts > 0 && unreachable_hosts.len() >= total_hosts;

    let mut passed = 0_usize;
    let mut warned = 0_usize;
    let mut failed = 0_usize;
    let mut total_penalty = 0_i64;
    let mut harden_tags = BTreeSet::new();
    let mut needs_global_artifacts = false;

    for f in &findings {
        match f.severity {
            ProbeSeverity::Pass => passed += 1,
            ProbeSeverity::Warn => {
                warned += 1;
                total_penalty = total_penalty.saturating_add(f.penalty.max(0));
            }
            ProbeSeverity::Fail => {
                failed += 1;
                total_penalty = total_penalty.saturating_add(f.penalty.max(0));
            }
        }
        if f.severity != ProbeSeverity::Pass {
            match f.fix_kind {
                FixKind::HardenTags => {
                    for tag in &f.fix_target {
                        harden_tags.insert(tag.clone());
                    }
                }
                FixKind::GlobalArtifacts => {
                    needs_global_artifacts = true;
                }
                FixKind::Manual => {}
            }
        }
    }

    let (status, score) = if all_unreachable {
        (InspectionStatus::Unreachable, 0)
    } else {
        let clamped = 100_i64.saturating_sub(total_penalty).clamp(0, 100);
        let verdict = if failed > 0 || clamped < 70 {
            InspectionStatus::Critical
        } else if warned > 0 {
            InspectionStatus::Warn
        } else {
            InspectionStatus::Healthy
        };
        (verdict, clamped)
    };

    InspectionEvaluation {
        status,
        score,
        summary: InspectionSummary {
            passed,
            warned,
            failed,
            recommended_harden_tags: harden_tags.into_iter().collect(),
            needs_global_artifacts,
            total_hosts,
            unreachable_hosts,
        },
        findings,
    }
}
