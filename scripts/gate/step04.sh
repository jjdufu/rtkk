#!/usr/bin/env bash
# Stage B · Step 04 Gate: Multi-cluster secret masking/fingerprints, unmodified secret preservation,
# DNS hijack hosts.toml, and live cluster template + manifest preview (C21, C22, C23).
set -euo pipefail

# shellcheck source=scripts/gate/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

gate_init "step04"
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

SEED_SSH_SECRET="gate-ssh-secret-do-not-leak-9182"
SEED_REG_SECRET="gate-reg-secret-do-not-leak-7364"
CID_FILE="${GATE_TMP_DIR}/step04.cid"
FP_SSH_FILE="${GATE_TMP_DIR}/step04-ssh.fp"
FP_REG_FILE="${GATE_TMP_DIR}/step04-reg.fp"

test_inventory_secret_masked() {
  local ccode
  ccode="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"name":"step04-cls","description":"Step04 Masking Gate"}')"
  assert_eq "$ccode" "201" "POST /api/v1/clusters must return 201"
  local cid
  cid="$(json_field "$GATE_HTTP_BODY" '.id')"
  printf '%s' "$cid" > "$CID_FILE"

  local init_code
  init_code="$(http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" -H "$AUTH_HDR")"
  assert_eq "$init_code" "200" "initial GET cluster config must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.configured')" "false" "fresh cluster must have configured=false"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.hosts_count')" "0" "fresh cluster must have 0 hosts"
  assert_not_contains "$(cat "$GATE_HTTP_BODY")" "********" "clean-slate empty passwords must not produce false masks"

  local patch_code
  patch_code="$(http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" \
    -H "$AUTH_HDR" \
    -H "Content-Type: application/json" \
    -d "$(jq -nc \
      --arg ssh "$SEED_SSH_SECRET" \
      --arg reg "$SEED_REG_SECRET" \
      '{
        vars: {
          ansible_ssh_pass: $ssh,
          control_plane_endpoint: "10.0.0.68:6443",
          vip_interface: "ens33",
          dns_upstream: "10.0.0.111",
          registry: {
            url: "10.0.0.10/rtkk",
            host: "10.0.0.10",
            username: "admin",
            password: $reg
          }
        },
        hosts: {"cp-1": "10.0.0.61", "wk-1": "10.0.0.64"},
        roles: {
          kube_control_plane: ["cp-1"],
          kube_node: ["wk-1"],
          etcd: ["cp-1"]
        }
      }')")"
  assert_eq "$patch_code" "200" "PATCH cluster config must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.configured')" "true" "seeded cluster must report configured=true"

  local code
  code="$(http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" -H "$AUTH_HDR")"
  assert_eq "$code" "200" "GET cluster config must return 200"

  local raw_body
  raw_body="$(cat "$GATE_HTTP_BODY")"
  assert_not_contains "$raw_body" "$SEED_SSH_SECRET" "API response must never leak ansible_ssh_pass"
  assert_not_contains "$raw_body" "$SEED_REG_SECRET" "API response must never leak registry.password"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.inventory.vars.ansible_ssh_pass')" "********" "ansible_ssh_pass must be masked"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.inventory.vars.registry.password')" "********" "registry.password must be masked"

  local ssh_fp reg_fp
  ssh_fp="$(json_field "$GATE_HTTP_BODY" '.secret_fingerprints.ssh_password')"
  reg_fp="$(json_field "$GATE_HTTP_BODY" '.secret_fingerprints.registry_password')"
  assert_eq "${#ssh_fp}" "12" "ssh_password fingerprint must be 12 hex chars"
  assert_eq "${#reg_fp}" "12" "registry_password fingerprint must be 12 hex chars"
  printf '%s' "$ssh_fp" > "$FP_SSH_FILE"
  printf '%s' "$reg_fp" > "$FP_REG_FILE"
}

test_inventory_preserve_unmodified_secret() {
  local cid ssh_fp_before reg_fp_before
  cid="$(cat "$CID_FILE")"
  ssh_fp_before="$(cat "$FP_SSH_FILE")"
  reg_fp_before="$(cat "$FP_REG_FILE")"

  http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" -H "$AUTH_HDR" >/dev/null
  local masked_yaml updated_yaml
  masked_yaml="$(json_field "$GATE_HTTP_BODY" '.masked_yaml')"
  updated_yaml="${masked_yaml/10.0.0.111/10.0.0.222}"

  local put_code
  put_code="$(http_status PUT "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" \
    -H "$AUTH_HDR" \
    -H "Content-Type: application/json" \
    -d "$(jq -nc --arg y "$updated_yaml" '{mode: "yaml", raw_yaml: $y}')")"
  assert_eq "$put_code" "200" "PUT cluster config must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.secret_fingerprints.ssh_password')" "$ssh_fp_before" "unmodified ssh secret fingerprint must remain identical"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.secret_fingerprints.registry_password')" "$reg_fp_before" "unmodified registry secret fingerprint must remain identical"

  # Export must preserve real credentials (no mask placeholders) for 1-click full re-import
  local exp_code
  exp_code="$(http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}/config/export" -H "$AUTH_HDR")"
  assert_eq "$exp_code" "200" "GET config export must return 200"
  assert_contains "$(cat "$GATE_HTTP_BODY")" "10.0.0.222" "export must reflect updated dns_upstream"
  assert_contains "$(cat "$GATE_HTTP_BODY")" "$SEED_SSH_SECRET" "export must include real ssh password for full re-import"
  assert_not_contains "$(cat "$GATE_HTTP_BODY")" "********" "export must not contain mask placeholders"

  local val_code
  val_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/config/validate" \
    -H "$AUTH_HDR" \
    -H "Content-Type: application/json" \
    -d "$(jq -nc --arg y "$updated_yaml" '{mode: "yaml", raw_yaml: $y}')")"
  assert_eq "$val_code" "200" "POST config validate must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.valid')" "true" "candidate config must validate cleanly"
}

test_public_registries_hijack_hosts_toml() {
  (
    cd "$REPO_ROOT"
    cargo test --test configs_render_tests public_registries_hijack_hosts_toml --locked -- --exact
  )
}

test_template_preview_render_ok() {
  local cid
  cid="$(cat "$CID_FILE")"

  # Add one custom manifest and verify preview includes 9 built-in + 1 custom = 10 valid files
  local mcode
  mcode="$(http_status PUT "${GATE_BASE_URL}/api/v1/clusters/${cid}/manifests/01-custom-cm.yaml" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"enabled":true,"apply_order":10,"is_template":true,"content":"apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: {{ .inventory_hostname }}-meta\n"}')"
  assert_eq "$mcode" "200" "PUT custom manifest must return 200"

  local code
  code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/templates/render" \
    -H "$AUTH_HDR" \
    -H "Content-Type: application/json" \
    -d '{"host":"cp-1","templates":["all"]}')"
  assert_eq "$code" "200" "POST templates/render must return 200"

  local count invalid_count
  count="$(json_field "$GATE_HTTP_BODY" '.files | length')"
  if (( count < 10 )); then
    echo "Expected >= 10 rendered files (8 .gtmpl + images.yaml + custom manifest), got ${count}" >&2
    return 1
  fi
  invalid_count="$(jq '[.files[] | select(.syntax_valid != true)] | length' "$GATE_HTTP_BODY")"
  assert_eq "$invalid_count" "0" "all rendered preview files must pass syntax validation"
  assert_contains "$(cat "$GATE_HTTP_BODY")" "cp-1-meta" "custom gtmpl manifest must render host variable"
}

run_assertion "inventory-secret-masked" test_inventory_secret_masked
run_assertion "inventory-preserve-unmodified-secret" test_inventory_preserve_unmodified_secret
run_assertion "public-registries-hijack-hosts-toml" test_public_registries_hijack_hosts_toml
run_assertion "template-preview-render-ok" test_template_preview_render_ok

gate_pass "step04"
