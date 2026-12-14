#!/usr/bin/env bash
# Stage B · Step 01 Gate: Scoped EventSink concurrency isolation & asset reconciliation (C15, C16).
set -euo pipefail

# shellcheck source=scripts/gate/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

gate_init "step01"

test_concurrent_sink_isolated() {
  (
    cd "$REPO_ROOT"
    cargo test --test workspace_and_events_tests concurrent_sink_isolated --locked -- --exact
  )
}

test_workspace_bootstrap_idempotent() {
  (
    cd "$REPO_ROOT"
    cargo test --test workspace_and_events_tests workspace_bootstrap_idempotent --locked -- --exact
    cargo test --test db_store_tests builtin_assets_reconcile_and_crash_job_recovery --locked -- --exact
  )
}

run_assertion "concurrent-sink-isolated" test_concurrent_sink_isolated
run_assertion "workspace-bootstrap-idempotent" test_workspace_bootstrap_idempotent

gate_pass "step01"
