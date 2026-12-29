#!/usr/bin/env bash
# Phase 3 · Step 09 Gate: Embedded SQLite WAL & AES-256-GCM zero-plaintext at rest, built-in asset reconciliation,
# multi-cluster two-tier lock isolation & streaming upload, rolling harden/scale guards & secret-preserving rollback,
# 12-probe cluster inspection & write-lock avoidance, and v0.0.7 YAML one-click import (C35..C41).
set -euo pipefail

# shellcheck source=scripts/gate/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

gate_init "step09"
ensure_rtkk_bin

python3 "${REPO_ROOT}/scripts/check_routes.py"
python3 "${REPO_ROOT}/scripts/check_traceability.py"

DATA_DIR="${GATE_WORK_DIR}"
TOKEN_FILE="${DATA_DIR}/admin.token"
MASTER_KEY_FILE="${DATA_DIR}/master.key"
DAEMON_LOG="${GATE_TMP_DIR}/daemon-step09.log"
DAEMON_PID=""

start_step09_daemon() {
  "$RTKK_BIN" -l "$DAEMON_LOG" \
    --listen "$GATE_BIND_ADDR" \
    --data-dir "$DATA_DIR" \
    --token-file "$TOKEN_FILE" \
    --master-key-file "$MASTER_KEY_FILE" &
  DAEMON_PID=$!
  trap 'stop_step09_daemon' EXIT
  wait_daemon_ready "${GATE_BASE_URL}/api/v1/health" 20
}

stop_step09_daemon() {
  if [[ -n "${DAEMON_PID:-}" ]] && kill -0 "$DAEMON_PID" 2>/dev/null; then
    kill -TERM "$DAEMON_PID"
    local waited=0
    while kill -0 "$DAEMON_PID" 2>/dev/null && (( waited < 50 )); do
      sleep 0.1
      waited=$((waited + 1))
    done
  fi
  DAEMON_PID=""
}

test_sqlite_wal_and_encrypted_at_rest() {
  start_step09_daemon
  local token auth_hdr
  token="$(tr -d '\r\n' < "$TOKEN_FILE")"
  auth_hdr="Authorization: Bearer ${token}"

  assert_file_mode "$DATA_DIR" "700"
  assert_file_mode "${DATA_DIR}/rtkk.db" "600"
  assert_file_mode "$MASTER_KEY_FILE" "600"
  assert_file_mode "$TOKEN_FILE" "600"
  assert_file_mode "${DATA_DIR}/known_hosts" "600"

  local secret_ssh_pw="ULTRA-SECRET-SSH-PW-STEP09-9981"
  local secret_reg_pw="ULTRA-SECRET-REG-PW-STEP09-7721"
  local secret_passphrase="ULTRA-SECRET-KEY-PASSPHRASE-5519"
  local secret_key_marker="STEP09-PRIVATE-KEY-UNIQUE-MATERIAL-ABCD1234"
  local ca_pem_file="${GATE_TMP_DIR}/step09-reg-ca.crt"
  local ca_key_file="${GATE_TMP_DIR}/step09-reg-ca.key"
  local leaf_pem_file="${GATE_TMP_DIR}/step09-reg-leaf.crt"
  local leaf_key_file="${GATE_TMP_DIR}/step09-reg-leaf.key"
  openssl req -x509 -newkey rsa:2048 -nodes -days 365 \
    -keyout "$ca_key_file" -out "$ca_pem_file" \
    -subj "/CN=step09-registry-ca" \
    -addext "basicConstraints=critical,CA:TRUE" >/dev/null 2>&1
  openssl req -x509 -newkey rsa:2048 -nodes -days 365 \
    -keyout "$leaf_key_file" -out "$leaf_pem_file" \
    -subj "/CN=10.0.1.3" \
    -addext "basicConstraints=critical,CA:FALSE" >/dev/null 2>&1
  local secret_ca_marker
  secret_ca_marker="$(sed -n '2p' "$ca_pem_file" | tr -d '\r\n')"

  local ccode cid
  ccode="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{"name":"enc-check"}')"
  assert_eq "$ccode" "201" "create enc-check cluster must return 201"
  cid="$(json_field "$GATE_HTTP_BODY" '.id')"

  http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d "$(jq -nc --arg sp "$secret_ssh_pw" --arg rp "$secret_reg_pw" '{
      vars: {
        ansible_ssh_pass: $sp,
        control_plane_endpoint: "10.0.1.10:6443",
        registry: {url: "10.0.1.3/rtkk", host: "10.0.1.3", username: "admin", password: $rp}
      },
      hosts: {"cp-1": "10.0.1.11"},
      roles: {kube_control_plane: ["cp-1"], etcd: ["cp-1"], kube_node: ["cp-1"]}
    }')" >/dev/null

  local kcode
  kcode="$(http_status PUT "${GATE_BASE_URL}/api/v1/clusters/${cid}/secrets/ssh-key" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d "$(jq -nc --arg m "$secret_key_marker" --arg pp "$secret_passphrase" '{
      private_key_pem: ("-----BEGIN OPENSSH PRIVATE KEY-----\n" + $m + "\n-----END OPENSSH PRIVATE KEY-----"),
      passphrase: $pp
    }')")"
  assert_eq "$kcode" "200" "PUT ssh-key with passphrase must return 200"

  local bad_cacode
  bad_cacode="$(http_status PUT "${GATE_BASE_URL}/api/v1/clusters/${cid}/secrets/registry-ca" \
    -H "$auth_hdr" -H "Content-Type: text/plain" \
    --data-binary "@${leaf_pem_file}")"
  assert_eq "$bad_cacode" "400" "PUT registry-ca with non-CA leaf cert must return 400"

  local cacode
  cacode="$(http_status PUT "${GATE_BASE_URL}/api/v1/clusters/${cid}/secrets/registry-ca" \
    -H "$auth_hdr" -H "Content-Type: text/plain" \
    --data-binary "@${ca_pem_file}")"
  assert_eq "$cacode" "200" "PUT registry-ca with CA:TRUE cert must return 200"

  local pki_code
  pki_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/pki/generate" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{"name":"enc-ca","cn":"step09-ca","is_ca":true,"sans":[],"validity":"867240h"}')"
  assert_eq "$pki_code" "200" "POST pki/generate must return 200"

  stop_step09_daemon

  # Force WAL checkpoint and scan raw SQLite binary bytes for zero plaintext secret hits
  python3 - "${DATA_DIR}/rtkk.db" "$secret_ssh_pw" "$secret_reg_pw" "$secret_passphrase" "$secret_key_marker" "$secret_ca_marker" <<'PYEOF'
import sqlite3, sys
db_path = sys.argv[1]
needles = [s.encode("utf-8") for s in sys.argv[2:]] + [b"BEGIN PRIVATE KEY", b"BEGIN EC PRIVATE KEY", b"BEGIN OPENSSH PRIVATE KEY"]
conn = sqlite3.connect(db_path)
conn.execute("PRAGMA wal_checkpoint(TRUNCATE);")
conn.close()
raw = open(db_path, "rb").read()
for n in needles:
    if n in raw:
        raise SystemExit(f"PLAINTEXT LEAK DETECTED IN rtkk.db: {n!r}")
PYEOF

  # Swapping to a wrong 32-byte master.key must cause rtkk to refuse startup
  local wrong_key="${GATE_TMP_DIR}/wrong-master.key"
  python3 -c 'import os, pathlib; pathlib.Path("'"$wrong_key"'").write_bytes(os.urandom(32)); os.chmod("'"$wrong_key"'", 0o600)'
  if "$RTKK_BIN" --listen "$GATE_BIND_ADDR" --data-dir "$DATA_DIR" --token-file "$TOKEN_FILE" --master-key-file "$wrong_key" >/dev/null 2>&1; then
    echo "Daemon MUST refuse startup when master.key does not match cipher_canary" >&2
    return 1
  fi
}

test_builtin_assets_reconcile() {
  # Tamper builtin_assets and inject an obsolete row while daemon is stopped
  python3 - "${DATA_DIR}/rtkk.db" <<'PYEOF'
import sqlite3, sys
conn = sqlite3.connect(sys.argv[1])
conn.execute("UPDATE builtin_assets SET content = 'TAMPERED_CONTENT', content_sha256 = 'deadbeef' WHERE asset_path = 'playbooks/harden.yaml'")
conn.execute("""
INSERT INTO builtin_assets (asset_path, kind, logical_name, format, builtin_version, content, content_sha256, updated_at_ms)
VALUES ('playbooks/obsolete-phantom.yaml', 'playbook', 'obsolete-phantom', 'yaml', '0.0.1', 'obsolete', '0000', 1)
""")
conn.commit()
conn.close()
PYEOF

  start_step09_daemon
  local token auth_hdr
  token="$(tr -d '\r\n' < "$TOKEN_FILE")"
  auth_hdr="Authorization: Bearer ${token}"

  # Verify harden.yaml outline compiles cleanly and obsolete asset was purged
  local ocode
  ocode="$(http_status GET "${GATE_BASE_URL}/api/v1/playbooks/harden/outline" -H "$auth_hdr")"
  assert_eq "$ocode" "200" "reconciled harden.yaml outline must return 200"
  assert_contains "$(cat "$GATE_HTTP_BODY")" '"etcd"' "harden outline must include etcd tag"

  python3 - "${DATA_DIR}/rtkk.db" <<'PYEOF'
import sqlite3, sys
conn = sqlite3.connect(sys.argv[1])
row = conn.execute("SELECT content, content_sha256 FROM builtin_assets WHERE asset_path = 'playbooks/harden.yaml'").fetchone()
assert row is not None and row[0] != "TAMPERED_CONTENT" and row[1] != "deadbeef", f"harden.yaml not healed: {row}"
obs = conn.execute("SELECT COUNT(*) FROM builtin_assets WHERE asset_path = 'playbooks/obsolete-phantom.yaml'").fetchone()[0]
assert obs == 0, f"obsolete asset was not pruned: {obs}"
conn.close()
PYEOF

  stop_step09_daemon
}

test_multicluster_lock_isolation() {
  start_step09_daemon
  local token auth_hdr
  token="$(tr -d '\r\n' < "$TOKEN_FILE")"
  auth_hdr="Authorization: Bearer ${token}"

  # Create cls-a & cls-b
  local c1 c2 cid_a cid_b
  c1="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters" \
    -H "$auth_hdr" -H "Content-Type: application/json" -d '{"name":"cls-a"}')"
  assert_eq "$c1" "201" "create cls-a must return 201"
  cid_a="$(json_field "$GATE_HTTP_BODY" '.id')"

  c2="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters" \
    -H "$auth_hdr" -H "Content-Type: application/json" -d '{"name":"cls-b"}')"
  assert_eq "$c2" "201" "create cls-b must return 201"
  cid_b="$(json_field "$GATE_HTTP_BODY" '.id')"

  # Verify streaming upload SHA-256 verification (good succeeds, mismatch rejects with 400 and leaves zero temp files)
  local payload_file="${GATE_TMP_DIR}/bundle.tar.gz"
  printf 'rtkk-streaming-upload-payload-bytes-0123456789' > "$payload_file"
  local good_sha
  good_sha="$(sha256_hex "$payload_file")"

  local bad_up
  bad_up="$(http_status POST "${GATE_BASE_URL}/api/v1/artifacts/upload?category=tar&arch=amd64&component=containerd&version=2.4.2&sha256=0000000000000000000000000000000000000000000000000000000000000000" \
    -H "$auth_hdr" --data-binary "@${payload_file}")"
  assert_eq "$bad_up" "400" "upload with mismatched sha256 must return 400"
  if [[ -e "${DATA_DIR}/downloads/v2/amd64/tar/containerd/2.4.2/containerd.tar.gz" ]]; then
    echo "Failed upload must not commit target file" >&2
    return 1
  fi

  local good_up
  good_up="$(http_status POST "${GATE_BASE_URL}/api/v1/artifacts/upload?category=tar&arch=amd64&component=containerd&version=2.4.2&sha256=${good_sha}" \
    -H "$auth_hdr" --data-binary "@${payload_file}")"
  assert_eq "$good_up" "200" "upload with valid sha256 must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.sha256')" "$good_sha" "upload response sha256 must match"
  assert_file_exists "${DATA_DIR}/downloads/v2/amd64/tar/containerd/2.4.2/containerd.tar.gz"

  # Delete cls-b and verify cls-a remains unaffected
  local del_b
  del_b="$(http_status DELETE "${GATE_BASE_URL}/api/v1/clusters/${cid_b}" -H "$auth_hdr")"
  assert_eq "$del_b" "200" "DELETE cls-b must return 200"
  local get_a
  get_a="$(http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid_a}" -H "$auth_hdr")"
  assert_eq "$get_a" "200" "cls-a must remain intact after deleting cls-b"

  # Verify two-tier lock matrix under active contention (409 on busy cluster delete & global artifact write, parallel clusters allowed)
  (
    cd "$REPO_ROOT"
    cargo test --test daemon_core_tests two_tier_scoped_locks_allow_parallel_clusters_and_guard_artifacts --locked -- --exact
  )

  stop_step09_daemon
}

test_harden_and_scale_playbooks() {
  start_step09_daemon
  local token auth_hdr
  token="$(tr -d '\r\n' < "$TOKEN_FILE")"
  auth_hdr="Authorization: Bearer ${token}"

  local pb code
  for pb in harden scale-add scale-remove; do
    code="$(http_status GET "${GATE_BASE_URL}/api/v1/playbooks/${pb}/outline" -H "$auth_hdr")"
    assert_eq "$code" "200" "GET /api/v1/playbooks/${pb}/outline must return 200"
  done

  local ccode cid
  ccode="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters" \
    -H "$auth_hdr" -H "Content-Type: application/json" -d '{"name":"harden-scale-cls"}')"
  assert_eq "$ccode" "201" "create harden-scale-cls must return 201"
  cid="$(json_field "$GATE_HTTP_BODY" '.id')"

  local p1
  p1="$(http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{
      "vars": {
        "control_plane_endpoint": "10.0.2.10:6443",
        "dns_upstream": "10.0.2.1",
        "ansible_ssh_pass": "rollback-keep-me-123",
        "registry": {"url": "10.0.2.3/rtkk", "host": "10.0.2.3", "username": "admin", "password": "reg-keep-me-456"}
      },
      "hosts": {"cp-1": "10.0.2.11", "cp-2": "10.0.2.12", "cp-3": "10.0.2.13", "wk-1": "10.0.2.21", "wk-2": "10.0.2.22"},
      "roles": {"kube_control_plane": ["cp-1", "cp-2", "cp-3"], "etcd": ["cp-1", "cp-2", "cp-3"], "kube_node": ["wk-1", "wk-2"]}
    }')"
  assert_eq "$p1" "200" "initial topology PATCH must return 200"
  local rev1 ssh_fp1
  rev1="$(json_field "$GATE_HTTP_BODY" '.revision')"
  ssh_fp1="$(json_field "$GATE_HTTP_BODY" '.secret_fingerprints.ssh_password')"

  # Control-plane scale-remove & scale-add must be hard-rejected with 400
  local bad_rm bad_add
  bad_rm="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/operations/run" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{"playbook":"scale-remove","target_hosts":["cp-1"]}')"
  assert_eq "$bad_rm" "400" "scale-remove on control-plane node must return 400"

  bad_add="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/operations/run" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{"playbook":"scale-add","target_hosts":["cp-1"]}')"
  assert_eq "$bad_add" "400" "scale-add targeting control-plane node must return 400"

  # Update dns_upstream (rev2) then rollback to rev1 and verify topology reverted while secret_fingerprints preserved
  local p2
  p2="$(http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{"vars":{"dns_upstream":"10.0.2.99"}}')"
  assert_eq "$p2" "200" "second PATCH must return 200"

  local rb
  rb="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/config/rollback" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d "$(jq -nc --argjson r "$rev1" '{revision: $r}')")"
  assert_eq "$rb" "200" "config rollback must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.rolled_back')" "true" "rollback must report rolled_back=true"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.secret_fingerprints.ssh_password')" "$ssh_fp1" "rollback must preserve active encrypted secrets"

  http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" -H "$auth_hdr" >/dev/null
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.inventory.vars.dns_upstream')" "10.0.2.1" "rollback must restore previous dns_upstream"

  (
    cd "$REPO_ROOT"
    cargo test --test harden_and_scale_tests --locked
  )

  stop_step09_daemon
}

test_cluster_inspect_and_lock_avoidance() {
  start_step09_daemon
  local token auth_hdr
  token="$(tr -d '\r\n' < "$TOKEN_FILE")"
  auth_hdr="Authorization: Bearer ${token}"

  local ccode cid
  ccode="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters" \
    -H "$auth_hdr" -H "Content-Type: application/json" -d '{"name":"inspect-cls"}')"
  assert_eq "$ccode" "201" "create inspect-cls must return 201"
  cid="$(json_field "$GATE_HTTP_BODY" '.id')"

  http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{
      "vars": {
        "control_plane_endpoint": "127.0.0.1:6443",
        "registry": {"url": "127.0.0.1:5000/rtkk", "host": "127.0.0.1:5000"}
      },
      "hosts": {"local-cp": {"ip": "127.0.0.1", "ansible_connection": "local"}},
      "roles": {"kube_control_plane": ["local-cp"], "etcd": ["local-cp"], "kube_node": ["local-cp"]}
    }' >/dev/null

  # PATCH monitoring must reject < 300s and accept >= 300s
  local bad_mon ok_mon
  bad_mon="$(http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${cid}/monitoring" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{"monitor_enabled":true,"monitor_interval_s":120}')"
  assert_eq "$bad_mon" "400" "monitor_interval_s < 300 must return 400"

  ok_mon="$(http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${cid}/monitoring" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{"monitor_enabled":true,"monitor_interval_s":300}')"
  assert_eq "$ok_mon" "200" "monitor_interval_s == 300 must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.monitor_enabled')" "true" "monitor_enabled must be true"

  # Trigger 12-probe inspection on local cluster and verify score, 12 findings & persistence
  local run_code
  run_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/inspections/run" -H "$auth_hdr")"
  assert_eq "$run_code" "200" "POST inspections/run must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.findings_json | length')" "13" "inspection must record all 13 probe findings"

  local score
  score="$(json_field "$GATE_HTTP_BODY" '.score')"
  if (( score < 0 || score > 100 )); then
    echo "Inspection score out of range 0..100: ${score}" >&2
    return 1
  fi

  local latest_code
  latest_code="$(http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}/inspections/latest" -H "$auth_hdr")"
  assert_eq "$latest_code" "200" "GET inspections/latest must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.inspection.score')" "$score" "latest inspection must match persisted score"

  (
    cd "$REPO_ROOT"
    cargo test --test monitor_tests --locked
  )

  stop_step09_daemon
}

test_v007_yaml_import_and_agent_curl() {
  start_step09_daemon
  local token auth_hdr
  token="$(tr -d '\r\n' < "$TOKEN_FILE")"
  auth_hdr="Authorization: Bearer ${token}"

  local fixture="${REPO_ROOT}/test/fixtures/inventory-ha-sample.yaml"
  assert_file_exists "$fixture"

  # One-click v0.0.7 YAML import via POST /api/v1/clusters
  local imp_code cid
  imp_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters?name=imported-v007-ha" \
    -H "$auth_hdr" \
    -H "Content-Type: application/x-yaml" \
    --data-binary "@${fixture}")"
  assert_eq "$imp_code" "201" "YAML import POST /api/v1/clusters must return 201"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.configured')" "true" "imported v0.0.7 HA cluster must report configured=true"
  cid="$(json_field "$GATE_HTTP_BODY" '.id')"

  local cfg_code
  cfg_code="$(http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" -H "$auth_hdr")"
  assert_eq "$cfg_code" "200" "GET imported cluster config must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.hosts_count')" "6" "imported HA fixture must resolve 6 hosts"
  json_field "$GATE_HTTP_BODY" '.secret_fingerprints.ssh_password' >/dev/null
  json_field "$GATE_HTTP_BODY" '.secret_fingerprints.registry_password' >/dev/null
  assert_not_contains "$(cat "$GATE_HTTP_BODY")" "YWRtaW46Y2hhbmdlLW1l" "imported config API must never echo plaintext auth_basic"

  # Attach SSH private key, Registry CA, custom manifest & monitoring, then verify 1-click full export -> re-import round-trip
  local key_code ca_code mf_code mon_code
  key_code="$(http_status PUT "${GATE_BASE_URL}/api/v1/clusters/${cid}/secrets/ssh-key" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{"private_key_pem":"-----BEGIN OPENSSH PRIVATE KEY-----\nUk9VTkRUUklQLUtFWS0xMjM=\n-----END OPENSSH PRIVATE KEY-----","passphrase":"roundtrip-pass"}')"
  assert_eq "$key_code" "200" "PUT ssh-key before export must return 200"

  local rt_ca_file="${GATE_TMP_DIR}/step09-rt-ca.crt"
  local rt_ca_key="${GATE_TMP_DIR}/step09-rt-ca.key"
  openssl req -x509 -newkey rsa:2048 -nodes -days 365 \
    -keyout "$rt_ca_key" -out "$rt_ca_file" \
    -subj "/CN=step09-roundtrip-ca" \
    -addext "basicConstraints=critical,CA:TRUE" >/dev/null 2>&1
  local rt_ca_marker
  rt_ca_marker="$(sed -n '2p' "$rt_ca_file" | tr -d '\r\n')"
  ca_code="$(http_status PUT "${GATE_BASE_URL}/api/v1/clusters/${cid}/secrets/registry-ca" \
    -H "$auth_hdr" -H "Content-Type: text/plain" \
    --data-binary "@${rt_ca_file}")"
  assert_eq "$ca_code" "200" "PUT registry-ca before export must return 200"

  mf_code="$(http_status PUT "${GATE_BASE_URL}/api/v1/clusters/${cid}/manifests/10-roundtrip.yaml" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{"content":"apiVersion: v1\nkind: Namespace\nmetadata:\n  name: roundtrip-ns\n","enabled":true,"apply_order":50,"is_template":false}')"
  assert_eq "$mf_code" "200" "PUT custom manifest before export must return 200"

  mon_code="$(http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${cid}/monitoring" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{"monitor_enabled":true,"monitor_interval_s":600}')"
  assert_eq "$mon_code" "200" "PATCH monitoring before export must return 200"

  local exp_code exp_file
  exp_file="${GATE_TMP_DIR}/full-export-roundtrip.yaml"
  exp_code="$(http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}/config/export" -H "$auth_hdr")"
  assert_eq "$exp_code" "200" "GET full config export must return 200"
  cp "$GATE_HTTP_BODY" "$exp_file"
  assert_contains "$(cat "$exp_file")" "10.0.0.68:6443" "exported YAML must preserve control_plane_endpoint"
  assert_contains "$(cat "$exp_file")" "change-me" "exported YAML must preserve passwords for 1-click re-import"
  assert_contains "$(cat "$exp_file")" "Uk9VTkRUUklQLUtFWS0xMjM=" "exported YAML must preserve ssh_private_key_pem"
  assert_contains "$(cat "$exp_file")" "roundtrip-pass" "exported YAML must preserve ssh_private_key_passphrase"
  assert_contains "$(cat "$exp_file")" "$rt_ca_marker" "exported YAML must preserve registry.ca_cert_pem"
  assert_contains "$(cat "$exp_file")" "10-roundtrip.yaml" "exported YAML must preserve custom manifests"
  assert_not_contains "$(cat "$exp_file")" "********" "exported YAML must not contain mask placeholders"

  local reimp_code reimp_cid
  reimp_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters?name=reimported-full-ha" \
    -H "$auth_hdr" -H "Content-Type: application/x-yaml" --data-binary "@${exp_file}")"
  assert_eq "$reimp_code" "201" "1-click re-import of exported YAML must return 201"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.configured')" "true" "re-imported cluster must immediately report configured=true"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.monitor_enabled')" "true" "re-imported cluster must restore monitor_enabled"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.monitor_interval_s')" "600" "re-imported cluster must restore monitor_interval_s"
  reimp_cid="$(json_field "$GATE_HTTP_BODY" '.id')"

  http_status GET "${GATE_BASE_URL}/api/v1/clusters/${reimp_cid}/config" -H "$auth_hdr" >/dev/null
  json_field "$GATE_HTTP_BODY" '.secret_fingerprints.ssh_password' >/dev/null
  json_field "$GATE_HTTP_BODY" '.secret_fingerprints.registry_password' >/dev/null
  json_field "$GATE_HTTP_BODY" '.secret_fingerprints.ssh_private_key' >/dev/null
  json_field "$GATE_HTTP_BODY" '.secret_fingerprints.ssh_private_key_passphrase' >/dev/null
  json_field "$GATE_HTTP_BODY" '.secret_fingerprints.registry_ca_crt' >/dev/null

  http_status GET "${GATE_BASE_URL}/api/v1/clusters/${reimp_cid}/manifests" -H "$auth_hdr" >/dev/null
  assert_contains "$(cat "$GATE_HTTP_BODY")" "10-roundtrip.yaml" "re-imported cluster must restore custom manifests"

  # Verify Clone defaults copy_secrets=false
  local clone_code clone_id
  clone_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/clone" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{"name":"cloned-ha-nosecrets"}')"
  assert_eq "$clone_code" "201" "clone cluster must return 201"
  clone_id="$(json_field "$GATE_HTTP_BODY" '.id')"

  http_status GET "${GATE_BASE_URL}/api/v1/clusters/${clone_id}/config" -H "$auth_hdr" >/dev/null
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.secret_fingerprints | length')" "0" "default clone must not copy cluster_secrets"

  stop_step09_daemon
}

test_v2_versioned_artifact_upload() {
  start_step09_daemon
  local token auth_hdr
  token="$(tr -d '\r\n' < "$TOKEN_FILE")"
  auth_hdr="Authorization: Bearer ${token}"

  # 1) Upload v2 binary (kubectl) & offline debian13-deps.tar.gz
  local kbin="${GATE_TMP_DIR}/v2-kubectl"
  printf 'v2-kubectl-payload' > "$kbin"
  local up_bin
  up_bin="$(http_status POST "${GATE_BASE_URL}/api/v1/artifacts/upload?category=bin&arch=amd64&component=kubectl&version=v1.37.2" \
    -H "$auth_hdr" --data-binary "@${kbin}")"
  assert_eq "$up_bin" "200" "v2 binary upload must return 200"
  assert_file_exists "${DATA_DIR}/downloads/v2/amd64/bin/kubectl/v1.37.2/kubectl"

  local debs="${GATE_TMP_DIR}/v2-debs.tar.gz"
  printf 'v2-debs-payload' > "$debs"
  local up_debs
  up_debs="$(http_status POST "${GATE_BASE_URL}/api/v1/artifacts/upload?category=debs&arch=amd64" \
    -H "$auth_hdr" --data-binary "@${debs}")"
  assert_eq "$up_debs" "200" "v2 debs upload must return 200"
  assert_file_exists "${DATA_DIR}/downloads/v2/amd64/debs/debian13-deps.tar.gz"

  # 2) Build a valid minimal OCI/docker-save tar for pause:3.10.2 and upload to v2 images
  local pause_tar="${GATE_TMP_DIR}/pause-3.10.2.tar"
  python3 - "$pause_tar" <<'PYEOF'
import io, json, sys, tarfile
out_path = sys.argv[1]
cfg = json.dumps({"architecture": "amd64", "os": "linux"}).encode()
layer = b"fake-layer-bytes"
manifest = json.dumps([{
    "Config": "cfg.json",
    "RepoTags": ["registry.k8s.io/pause:3.10.2"],
    "Layers": ["layer.tar"],
}]).encode()
with tarfile.open(out_path, "w") as tf:
    for name, data in [("cfg.json", cfg), ("layer.tar", layer), ("manifest.json", manifest)]:
        info = tarfile.TarInfo(name=name)
        info.size = len(data)
        tf.addfile(info, io.BytesIO(data))
PYEOF
  local up_img
  up_img="$(http_status POST "${GATE_BASE_URL}/api/v1/artifacts/upload?category=images&arch=amd64&component=pause&tag=3.10.2" \
    -H "$auth_hdr" --data-binary "@${pause_tar}")"
  assert_eq "$up_img" "200" "v2 image tar upload must return 200"
  assert_file_exists "${DATA_DIR}/downloads/v2/amd64/images/pause/3.10.2/pause.tar"

  # 3) Place a legacy flat binary (runc) without v2 counterpart and confirm legacy_path=true fallback
  mkdir -p "${DATA_DIR}/downloads/bin"
  printf 'legacy-runc-bin' > "${DATA_DIR}/downloads/bin/runc"

  # 4) Verify cross-cluster shared cache_ready + debs_bundle_ready + legacy_path on a cluster with a different registry.url
  local cls_code cid
  cls_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{"name":"step09-cross-reg","fill_recommended_versions":true}')"
  assert_eq "$cls_code" "201" "create cross-registry cluster must return 201"
  cid="$(json_field "$GATE_HTTP_BODY" '.id')"
  http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" \
    -H "$auth_hdr" -H "Content-Type: application/json" \
    -d '{"vars":{"registry":{"url":"10.99.0.50:5000/corp"}}}' >/dev/null

  local st_code
  st_code="$(http_status GET "${GATE_BASE_URL}/api/v1/artifacts/status?cluster_id=${cid}" -H "$auth_hdr")"
  assert_eq "$st_code" "200" "GET artifacts/status for cross-reg cluster must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.summary.debs_bundle_ready')" "true" "debs_bundle_ready must be true"
  assert_eq "$(jq '[.images[] | select(.name == "pause") | .cache_ready][0]' "$GATE_HTTP_BODY")" "true" "pause image must be cache_ready across registries"
  assert_eq "$(jq '[.images[] | select(.name == "pause") | .repo_tags_matched][0]' "$GATE_HTTP_BODY")" "false" "cross-registry pause image must report repo_tags_matched=false"
  assert_eq "$(jq '[.binaries[] | select(.name == "runc") | .legacy_path][0]' "$GATE_HTTP_BODY")" "true" "flat legacy runc must report legacy_path=true"

  stop_step09_daemon
}

test_v12_sqlite_migration_upgrade() {
  (
    cd "$REPO_ROOT"
    cargo test --test db_store_tests migration_0002_cold_start_and_legacy_v12_upgrade --locked -- --exact
  )
}

run_assertion "sqlite-wal-and-encrypted-at-rest" test_sqlite_wal_and_encrypted_at_rest
run_assertion "builtin-assets-reconcile" test_builtin_assets_reconcile
run_assertion "multicluster-lock-isolation" test_multicluster_lock_isolation
run_assertion "harden-and-scale-playbooks" test_harden_and_scale_playbooks
run_assertion "cluster-inspect-and-lock-avoidance" test_cluster_inspect_and_lock_avoidance
run_assertion "v007-yaml-import-and-agent-curl" test_v007_yaml_import_and_agent_curl
run_assertion "v2-versioned-artifact-upload" test_v2_versioned_artifact_upload
run_assertion "v12-sqlite-migration-upgrade" test_v12_sqlite_migration_upgrade

gate_pass "step09"
