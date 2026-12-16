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

test_cluster_version_preset_and_copy() {
  local cid
  cid="$(cat "$CID_FILE")"

  # Render before filling 14 required versions must fail 400
  local uncfg_code
  uncfg_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/templates/render" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"host":"cp-1","templates":["all"]}')"
  assert_eq "$uncfg_code" "400" "templates/render without 14 versions must return 400"

  # Read official recommended_versions from GET /api/v1/settings/artifact-sources
  local src_code rec_versions
  src_code="$(http_status GET "${GATE_BASE_URL}/api/v1/settings/artifact-sources" -H "$AUTH_HDR")"
  assert_eq "$src_code" "200" "GET /api/v1/settings/artifact-sources must return 200"
  rec_versions="$(jq -c '.recommended_versions' "$GATE_HTTP_BODY")"
  assert_eq "$(jq -r '.recommended_versions.kube_version' "$GATE_HTTP_BODY")" "v1.37.2" "recommended preset kube_version must be v1.37.2"

  # Create a cluster with one-shot fill_recommended_versions=true, customize kube_version, and copy to another cluster
  local rec_code rec_cid
  rec_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"name":"step04-rec-cls","fill_recommended_versions":true}')"
  assert_eq "$rec_code" "201" "POST /api/v1/clusters with fill_recommended_versions must return 201"
  rec_cid="$(json_field "$GATE_HTTP_BODY" '.id')"

  local mod_code
  mod_code="$(http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${rec_cid}/config" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"vars":{"kube_version":"v1.37.3"}}')"
  assert_eq "$mod_code" "200" "PATCH customized kube_version must return 200"

  local copy_code copy_cid
  copy_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d "$(jq -nc --arg src "$rec_cid" '{name:"step04-copy-cls", copy_versions_from_cluster_id: $src}')")"
  assert_eq "$copy_code" "201" "POST /api/v1/clusters with copy_versions_from_cluster_id must return 201"
  copy_cid="$(json_field "$GATE_HTTP_BODY" '.id')"

  local copy_cfg
  copy_cfg="$(http_status GET "${GATE_BASE_URL}/api/v1/clusters/${copy_cid}/config" -H "$AUTH_HDR")"
  assert_eq "$copy_cfg" "200" "GET copied cluster config must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.inventory.vars.kube_version')" "v1.37.3" "copied cluster must inherit source kube_version"

  # Patch step04-cls with the 14 recommended versions so templates/render succeeds cleanly
  local patch_ver_code
  patch_ver_code="$(http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d "$(jq -nc --argjson v "$rec_versions" '{vars: $v}')")"
  assert_eq "$patch_ver_code" "200" "PATCH 14 versions onto step04-cls must return 200"
}

test_asset_override_validate_and_reset() {
  local cid
  cid="$(cat "$CID_FILE")"

  local list_code
  list_code="$(http_status GET "${GATE_BASE_URL}/api/v1/assets" -H "$AUTH_HDR")"
  assert_eq "$list_code" "200" "GET /api/v1/assets must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.total')" "32" "official orchestration catalog must contain 32 assets"

  # Fetch kube-vip template, add safe comment marker, save override, verify live preview reflects override
  local get_code orig_tpl mod_tpl
  get_code="$(http_status GET "${GATE_BASE_URL}/api/v1/assets/templates/kube-vip.yaml.gtmpl" -H "$AUTH_HDR")"
  assert_eq "$get_code" "200" "GET single asset must return 200"
  orig_tpl="$(json_field "$GATE_HTTP_BODY" '.builtin_content')"
  mod_tpl="# step04-override-marker-ok
${orig_tpl}"

  local put_ok
  put_ok="$(http_status PUT "${GATE_BASE_URL}/api/v1/assets/templates/kube-vip.yaml.gtmpl" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d "$(jq -nc --arg c "$mod_tpl" '{content: $c, note: "step04 test"}')")"
  assert_eq "$put_ok" "200" "valid template override must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.is_overridden')" "true" "override must set is_overridden=true"

  local prev_code
  prev_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/templates/render" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"host":"cp-1","templates":["kube-vip.yaml"]}')"
  assert_eq "$prev_code" "200" "preview with override must return 200"
  assert_contains "$(cat "$GATE_HTTP_BODY")" "step04-override-marker-ok" "live template preview must reflect active override"

  # Reset single override and verify baseline restored
  local del_ok
  del_ok="$(http_status DELETE "${GATE_BASE_URL}/api/v1/assets/templates/kube-vip.yaml.gtmpl" -H "$AUTH_HDR")"
  assert_eq "$del_ok" "200" "DELETE asset override must return 200"

  prev_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/templates/render" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"host":"cp-1","templates":["kube-vip.yaml"]}')"
  assert_eq "$prev_code" "200" "preview after reset must return 200"
  assert_not_contains "$(cat "$GATE_HTTP_BODY")" "step04-override-marker-ok" "preview after reset must revert to built-in baseline"

  # Negative 1: malformed Role defaults (non-mapping YAML)
  local bad_role
  bad_role="$(http_status PUT "${GATE_BASE_URL}/api/v1/assets/roles/addon-metrics-server/defaults/main.yaml" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"content":"- invalid-sequence-not-a-map\n"}')"
  assert_eq "$bad_role" "400" "non-mapping role defaults override must return 400"

  # Negative 2: specs/images.yaml sandbox escape attempt via tpl
  local bad_img
  bad_img="$(http_status PUT "${GATE_BASE_URL}/api/v1/assets/specs/images.yaml" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"content":"images:\n  - name: bad\n    source: {{ tpl \"{{ fileExists \\\"/etc/passwd\\\" }}\" . }}\n    target: x/y:1\n"}')"
  assert_eq "$bad_img" "400" "specs/images.yaml tpl sandbox escape must return 400"

  # Negative 3: hosts.toml task with non-0600 mode in playbooks/deploy.yaml
  local dep_code dep_orig dep_bad bad_mode
  dep_code="$(http_status GET "${GATE_BASE_URL}/api/v1/assets/playbooks/deploy.yaml" -H "$AUTH_HDR")"
  assert_eq "$dep_code" "200" "GET playbooks/deploy.yaml must return 200"
  dep_orig="$(json_field "$GATE_HTTP_BODY" '.builtin_content')"
  dep_bad="${dep_orig/mode: \"0600\"/mode: \"0644\"}"
  bad_mode="$(http_status PUT "${GATE_BASE_URL}/api/v1/assets/playbooks/deploy.yaml" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d "$(jq -nc --arg c "$dep_bad" '{content: $c}')")"
  assert_eq "$bad_mode" "400" "deploy.yaml hosts.toml with mode 0644 must return 400"

  # Negative 4: inline private key PEM in asset override
  local bad_pem
  bad_pem="$(http_status PUT "${GATE_BASE_URL}/api/v1/assets/templates/kube-vip.yaml.gtmpl" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"content":"# -----BEGIN PRIVATE KEY-----\n"}')"
  assert_eq "$bad_pem" "400" "inline private key PEM in override must return 400"
}

run_assertion "inventory-secret-masked" test_inventory_secret_masked
run_assertion "inventory-preserve-unmodified-secret" test_inventory_preserve_unmodified_secret
run_assertion "public-registries-hijack-hosts-toml" test_public_registries_hijack_hosts_toml
run_assertion "cluster-version-preset-and-copy" test_cluster_version_preset_and_copy
run_assertion "template-preview-render-ok" test_template_preview_render_ok
run_assertion "asset-override-validate-and-reset" test_asset_override_validate_and_reset

gate_pass "step04"
