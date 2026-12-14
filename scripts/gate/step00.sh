#!/usr/bin/env bash
# Stage A · Step 00 Gate: Pure Daemon version/healthcheck/fail-fast, 99y PKI API & diskless local idempotency (C01, C07, C14).
set -euo pipefail

# shellcheck source=scripts/gate/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

gate_init "step00"
ensure_rtkk_bin

test_cli_version() {
  local cargo_ver
  cargo_ver="$(sed -n 's/^version = "\([^"]*\)".*/\1/p' "${REPO_ROOT}/Cargo.toml" | head -n 1)"
  local out
  out="$("$RTKK_BIN" --version)"
  assert_contains "$out" "rtkk ${cargo_ver}" "--version must match Cargo.toml version"

  # Legacy removed CLI subcommands must fail fast
  if "$RTKK_BIN" run --help >/dev/null 2>&1; then
    echo "Legacy 'run' subcommand must not exist in pure Daemon binary" >&2
    return 1
  fi

  # --healthcheck against an unbound port must exit non-zero
  if "$RTKK_BIN" --healthcheck "http://127.0.0.1:1/api/v1/health" >/dev/null 2>&1; then
    echo "--healthcheck against unreachable endpoint must return non-zero" >&2
    return 1
  fi
}

test_cert_99y_and_verify() {
  local data_dir="${GATE_TMP_DIR}/pki-data"
  local token_file="${data_dir}/admin.token"
  "$RTKK_BIN" -l "${GATE_TMP_DIR}/step00-pki.log" \
    --listen "$GATE_BIND_ADDR" \
    --data-dir "$data_dir" \
    --token-file "$token_file" &
  local pid=$!
  trap "kill -TERM ${pid} 2>/dev/null || true; wait ${pid} 2>/dev/null || true" EXIT
  wait_daemon_ready "${GATE_BASE_URL}/api/v1/health" 20

  local token auth_hdr cid
  token="$(tr -d '\r\n' < "$token_file")"
  auth_hdr="Authorization: Bearer ${token}"

  local ccode
  ccode="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{"name":"step00-pki"}')"
  assert_eq "$ccode" "201" "create cluster for step00 PKI must return 201"
  cid="$(json_field "$GATE_HTTP_BODY" '.id')"

  local ca_code
  ca_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/pki/generate" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{"name":"ca","cn":"rtkk-gate-root-ca","is_ca":true,"sans":[],"validity":"867240h"}')"
  assert_eq "$ca_code" "200" "99y CA generation must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.validity_hours')" "867240" "default CA validity must be 867240h"

  local leaf_code
  leaf_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/pki/generate" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{"name":"registry","cn":"127.0.0.1","is_ca":false,"ca_name":"ca","sans":["127.0.0.1","registry.internal"],"validity":"1y"}')"
  assert_eq "$leaf_code" "200" "1y leaf generation must return 200"

  local vcode
  vcode="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/pki/verify" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{"cert_rel_path":"custom/registry.crt","key_rel_path":"custom/registry.key","ca_rel_path":"custom/ca.crt"}')"
  assert_eq "$vcode" "200" "PKI verify must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.valid')" "true" "leaf cert + key + CA chain must verify valid=true"

  # Zero host pki/ directory created on disk
  if [[ -d "${data_dir}/pki" ]]; then
    echo "Unexpected legacy pki/ directory created under ${data_dir}" >&2
    return 1
  fi

  kill -TERM "$pid"
  wait "$pid" || true
}

test_cli_local_playbook() {
  (
    cd "$REPO_ROOT"
    cargo test --test diskless_engine_tests diskless_gen_cert_copy_template_and_fetch_zero_host_artifacts --locked -- --exact
  )
}

test_fail_fast_bad_inv() {
  # 1. Invalid --listen address must exit non-zero immediately
  local bad_listen_dir="${GATE_TMP_DIR}/bad-listen"
  if "$RTKK_BIN" --listen "999.999.999.999:99999" --data-dir "$bad_listen_dir" >/dev/null 2>&1; then
    echo "Expected invalid --listen address to fail fast" >&2
    return 1
  fi

  # 2. Corrupted --master-key-file must fail fast before listening
  local bad_key_dir="${GATE_TMP_DIR}/bad-key"
  mkdir -p -m 0700 "$bad_key_dir"
  printf 'too-short-invalid-key' > "${bad_key_dir}/master.key"
  chmod 0600 "${bad_key_dir}/master.key"
  if "$RTKK_BIN" --listen "$GATE_BIND_ADDR" --data-dir "$bad_key_dir" --master-key-file "${bad_key_dir}/master.key" >/dev/null 2>&1; then
    echo "Expected corrupted --master-key-file to fail fast" >&2
    return 1
  fi

  # 3. Cyclic inventory & forks=0 guards verified via Rust unit/integration suite
  (
    cd "$REPO_ROOT"
    cargo test --test inventory_tests cycle_detection_rejects_circular_group_hierarchy --locked -- --exact
    cargo test --test prep_and_cli_tests daemon_args_parses_flat_root_flags_and_rejects_removed_subcommands --locked -- --exact
  )
}

run_assertion "cli-version" test_cli_version
run_assertion "cert-99y-and-verify" test_cert_99y_and_verify
run_assertion "cli-local-playbook" test_cli_local_playbook
run_assertion "fail-fast-bad-inv" test_fail_fast_bad_inv

gate_pass "step00"
