#!/usr/bin/env bash
# Stage B · Step 06 Gate: Built-in playbook catalog/outline/tagged run, diskless SQLite PKI lifecycle,
# and encrypted backup archive streaming (C26, C27).
set -euo pipefail

# shellcheck source=scripts/gate/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

gate_init "step06"
ensure_rtkk_bin

python3 "${REPO_ROOT}/scripts/check_routes.py"

TOKEN_FILE="${GATE_WORK_DIR}/admin.token"
"$RTKK_BIN" -l "${GATE_TMP_DIR}/daemon.log" \
  --listen "$GATE_BIND_ADDR" \
  --data-dir "$GATE_WORK_DIR" \
  --token-file "$TOKEN_FILE" &
DAEMON_PID=$!
gate_register_pid "$DAEMON_PID"
wait_daemon_ready "${GATE_BASE_URL}/api/v1/health" 20

ADMIN_TOKEN="$(tr -d '\r\n' < "$TOKEN_FILE")"
AUTH_HDR="Authorization: Bearer ${ADMIN_TOKEN}"
CID_FILE="${GATE_TMP_DIR}/step06.cid"

test_playbook_outline_and_tagged_run() {
  local cat_code
  cat_code="$(http_status GET "${GATE_BASE_URL}/api/v1/playbooks" -H "$AUTH_HDR")"
  assert_eq "$cat_code" "200" "GET /api/v1/playbooks must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.items | length')" "7" "must expose all 7 official read-only playbooks"

  local renew_outline_code
  renew_outline_code="$(http_status GET "${GATE_BASE_URL}/api/v1/playbooks/renew-certs/outline" -H "$AUTH_HDR")"
  assert_eq "$renew_outline_code" "200" "GET /api/v1/playbooks/renew-certs/outline must return 200"
  assert_contains "$(cat "$GATE_HTTP_BODY")" '"etcd"' "renew-certs outline must expose etcd tag"
  assert_contains "$(cat "$GATE_HTTP_BODY")" '"k8s"' "renew-certs outline must expose k8s tag"
  assert_contains "$(cat "$GATE_HTTP_BODY")" '"cilium"' "renew-certs outline must expose cilium tag"

  local code
  code="$(http_status GET "${GATE_BASE_URL}/api/v1/playbooks/deploy/outline" -H "$AUTH_HDR")"
  assert_eq "$code" "200" "GET /api/v1/playbooks/deploy/outline must return 200"
  local plays_len has_check_tag
  plays_len="$(json_field "$GATE_HTTP_BODY" '.plays | length')"
  has_check_tag="$(jq '[.all_tags[] | select(. == "check")] | length' "$GATE_HTTP_BODY")"
  if (( plays_len < 5 || has_check_tag < 1 )); then
    echo "Unexpected deploy.yaml outline: plays=${plays_len}, check_tag=${has_check_tag}" >&2
    return 1
  fi

  local ccode cid
  ccode="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"name":"step06-ops","fill_recommended_versions":true}')"
  assert_eq "$ccode" "201" "create cluster for step06 must return 201"
  cid="$(json_field "$GATE_HTTP_BODY" '.id')"
  printf '%s' "$cid" > "$CID_FILE"

  # Configure a local cluster so we can run a fast read-only/tagged job through the API
  local pcode
  pcode="$(http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{
      "vars": {
        "control_plane_endpoint": "127.0.0.1:6443",
        "vip_interface": "lo",
        "registry": {"url": "127.0.0.1:5000/rtkk", "host": "127.0.0.1:5000"}
      },
      "hosts": {"cp-local": {"ip": "127.0.0.1", "ansible_connection": "local"}},
      "roles": {"kube_control_plane": ["cp-local"], "etcd": ["cp-local"], "kube_node": ["cp-local"]}
    }')"
  assert_eq "$pcode" "200" "PATCH cluster config must return 200"

  # Reject running global-scoped 'download' on cluster operations endpoint
  local dl_block
  dl_block="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/operations/run" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"playbook":"download"}')"
  assert_eq "$dl_block" "400" "running download playbook via cluster operations/run must return 400"

  # Run deploy with a non-matching tag -> succeeds fast via diskless SQLite engine and persists job + logs
  local run_code job_id final_state
  run_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/operations/run" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"playbook":"deploy","tags":["nonexistent_noop_tag"],"forks":2}')"
  assert_eq "$run_code" "200" "POST operations/run must return 200"
  job_id="$(json_field "$GATE_HTTP_BODY" '.job_id')"
  final_state="$(wait_job_terminal "$job_id" "$ADMIN_TOKEN" 20)"
  assert_eq "$final_state" "succeeded" "tagged diskless playbook job must reach succeeded"

  local cj_code
  cj_code="$(http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}/jobs" -H "$AUTH_HDR")"
  assert_eq "$cj_code" "200" "GET cluster jobs must return 200"
  assert_contains "$(cat "$GATE_HTTP_BODY")" "$job_id" "cluster jobs listing must include spawned job_id"
}

test_pki_api_gen_inspect_verify() {
  local cid
  cid="$(cat "$CID_FILE")"

  local ca_code
  ca_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/pki/generate" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"name":"registry-ca","cn":"rtkk-api-ca","is_ca":true,"sans":[],"validity":"867240h"}')"
  assert_eq "$ca_code" "200" "POST pki/generate (CA) must return 200"

  local leaf_code
  leaf_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/pki/generate" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"name":"harbor-tls","cn":"10.0.0.10","is_ca":false,"ca_name":"registry-ca","sans":["10.0.0.10","harbor.internal"],"validity":"1y"}')"
  assert_eq "$leaf_code" "200" "POST pki/generate (leaf) must return 200"

  if [[ -d "${GATE_WORK_DIR}/pki" ]]; then
    echo "PKI private keys must remain encrypted in SQLite; unexpected pki/ dir on disk" >&2
    return 1
  fi

  local list_code
  list_code="$(http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}/pki/certificates" -H "$AUTH_HDR")"
  assert_eq "$list_code" "200" "GET pki/certificates must return 200"
  assert_not_contains "$(cat "$GATE_HTTP_BODY")" "PRIVATE KEY" "PKI list API must never leak private key PEM"
  assert_contains "$(cat "$GATE_HTTP_BODY")" "harbor.internal" "PKI list API must expose parsed SAN metadata"

  local ver_code
  ver_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/pki/verify" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"cert_rel_path":"custom/harbor-tls.crt","key_rel_path":"custom/harbor-tls.key","ca_rel_path":"custom/registry-ca.crt"}')"
  assert_eq "$ver_code" "200" "POST pki/verify must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.valid')" "true" "leaf cert + key + CA chain must verify valid=true"

  local live_code
  live_code="$(http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}/pki/live" -H "$AUTH_HDR")"
  assert_eq "$live_code" "200" "GET pki/live must return 200"
  json_field "$GATE_HTTP_BODY" '.summary.scanned_hosts' >/dev/null

  # Reject ca_cert_validity shorter than cert_validity
  local bad_ca_code
  bad_ca_code="$(http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"vars":{"ca_cert_validity":"1y","cert_validity":"3y"}}')"
  assert_eq "$bad_ca_code" "400" "ca_cert_validity < cert_validity must return 400"
}

test_backup_archive_stream() {
  local cid
  cid="$(cat "$CID_FILE")"

  local list_code
  list_code="$(http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}/backups" -H "$AUTH_HDR")"
  assert_eq "$list_code" "200" "GET cluster backups must return 200"

  local archive_tar="${GATE_TMP_DIR}/exported-backups.tar.gz"
  curl -fsS -H "$AUTH_HDR" -o "$archive_tar" "${GATE_BASE_URL}/api/v1/clusters/${cid}/backups/archive"
  assert_file_exists "$archive_tar"
  tar -tzf "$archive_tar" >/dev/null

  if [[ -d "${GATE_WORK_DIR}/rtkk_bak" ]]; then
    echo "Backups must remain encrypted in SQLite; unexpected rtkk_bak/ dir on disk" >&2
    return 1
  fi

  # Verify end-to-end encrypted backup fetch + decrypt roundtrip
  (
    cd "$REPO_ROOT"
    cargo test --test diskless_engine_tests diskless_gen_cert_copy_template_and_fetch_zero_host_artifacts --locked -- --exact
  )
}

test_cleanup_extra_vars_guard_and_state_reset() {
  local cid
  cid="$(cat "$CID_FILE")"

  local outline_code plays_len
  outline_code="$(http_status GET "${GATE_BASE_URL}/api/v1/playbooks/cleanup/outline" -H "$AUTH_HDR")"
  assert_eq "$outline_code" "200" "GET /api/v1/playbooks/cleanup/outline must return 200"
  plays_len="$(json_field "$GATE_HTTP_BODY" '.plays | length')"
  assert_eq "$plays_len" "6" "cleanup.yaml outline must contain 6 plays"
  local st
  for st in stage1 stage2 stage3 stage4 stage5 stage6; do
    assert_contains "$(cat "$GATE_HTTP_BODY")" "\"${st}\"" "cleanup.yaml outline must include tag ${st}"
  done

  local before_certs_code before_certs_count
  before_certs_code="$(http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}/pki/certificates" -H "$AUTH_HDR")"
  assert_eq "$before_certs_code" "200" "GET pki/certificates before cleanup guard checks must return 200"
  before_certs_count="$(json_field "$GATE_HTTP_BODY" '.items | length')"

  local before_cls_code before_monitor
  before_cls_code="$(http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}" -H "$AUTH_HDR")"
  assert_eq "$before_cls_code" "200" "GET cluster before cleanup guard checks must return 200"
  before_monitor="$(json_field "$GATE_HTTP_BODY" '.monitor_enabled | tostring')"

  local payload bad_code bad_err_code
  for payload in \
    '{"playbook":"cleanup","extra_vars":{"pki_dir":"/etc"}}' \
    '{"playbook":"cleanup","extra_vars":{"wipe_backups":"yes"}}' \
    '{"playbook":"cleanup","extra_vars":{"cleanup_profile":"rtkk","purge_docker":true}}' \
    '{"playbook":"cleanup","tags":["nonexistent_noop_tag"]}' \
    '{"playbook":"deploy","extra_vars":{"force_reinstall":"true"}}' \
    '{"playbook":"deploy","tags":["check"],"extra_vars":{"force_reinstall":true}}'
  do
    bad_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/operations/run" \
      -H "$AUTH_HDR" -H "Content-Type: application/json" \
      -d "$payload")"
    assert_eq "$bad_code" "400" "invalid operations/run payload must return 400: ${payload}"
    bad_err_code="$(json_field "$GATE_HTTP_BODY" '.code')"
    assert_eq "$bad_err_code" "INVALID_ARGUMENT" "invalid operations/run must return INVALID_ARGUMENT: ${payload}"
  done

  local after_certs_code after_certs_count after_cls_code after_monitor
  after_certs_code="$(http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}/pki/certificates" -H "$AUTH_HDR")"
  assert_eq "$after_certs_code" "200" "GET pki/certificates after cleanup guard checks must return 200"
  after_certs_count="$(json_field "$GATE_HTTP_BODY" '.items | length')"
  assert_eq "$after_certs_count" "$before_certs_count" "rejected cleanup requests must not alter stored certificates"

  after_cls_code="$(http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}" -H "$AUTH_HDR")"
  assert_eq "$after_cls_code" "200" "GET cluster after cleanup guard checks must return 200"
  after_monitor="$(json_field "$GATE_HTTP_BODY" '.monitor_enabled | tostring')"
  assert_eq "$after_monitor" "$before_monitor" "rejected cleanup requests must not alter monitor_enabled"

  (
    cd "$REPO_ROOT"
    cargo test --test daemon_core_tests cleanup_full_run_converges_sqlite_and_preserves_custom_certs --locked -- --exact
  )
}

run_assertion "playbook-outline-and-tagged-run" test_playbook_outline_and_tagged_run
run_assertion "pki-api-gen-inspect-verify" test_pki_api_gen_inspect_verify
run_assertion "backup-archive-stream" test_backup_archive_stream
run_assertion "cleanup-extra-vars-guard-and-state-reset" test_cleanup_extra_vars_guard_and_state_reset

gate_pass "step06"
