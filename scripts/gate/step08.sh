#!/usr/bin/env bash
# Phase 2 · Step 08 Gate: Zero-preset clean-slate bootstrap, Agent pure-cURL multi-cluster workflow,
# NTP/sysctl/kube-vip/etcd/kubelet, Cilium KPR/LRP/CoreDNS HA, and OpenEBS RBAC/metrics-server/9-template preview (C30..C34).
set -euo pipefail

# shellcheck source=scripts/gate/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

gate_init "step08"
ensure_rtkk_bin

python3 "${REPO_ROOT}/scripts/check_routes.py"
python3 "${REPO_ROOT}/scripts/check_traceability.py"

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
CID_FILE="${GATE_TMP_DIR}/step08.cid"

test_clean_slate_and_agent_curl_workflow() {
  # 1. Verify fresh instance boots with 0 clusters (zero preset test fixtures)
  local ov_code
  ov_code="$(http_status GET "${GATE_BASE_URL}/api/v1/system/overview" -H "$AUTH_HDR")"
  assert_eq "$ov_code" "200" "GET /api/v1/system/overview must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.clusters_total')" "0" "fresh platform must have 0 preset clusters"

  # 2. Create clean-slate cluster and verify unconfigured guard
  local ccode cid
  ccode="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"name":"agent-prod","description":"Clean-slate Agent cluster"}')"
  assert_eq "$ccode" "201" "POST /api/v1/clusters must return 201"
  cid="$(json_field "$GATE_HTTP_BODY" '.id')"
  printf '%s' "$cid" > "$CID_FILE"

  local block_code
  block_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/operations/run" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"playbook":"deploy","tags":[]}')"
  assert_eq "$block_code" "400" "deploy on unconfigured cluster must return 400"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.code')" "INVALID_ARGUMENT" "error code must be INVALID_ARGUMENT"

  block_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/operations/prep-hosts" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" -d '{}')"
  assert_eq "$block_code" "400" "prep-hosts on unconfigured cluster must return 400"

  # 3. Upload encrypted SSH private key + optional passphrase (zero disk file, zero echo)
  local key_code
  key_code="$(http_status PUT "${GATE_BASE_URL}/api/v1/clusters/${cid}/secrets/ssh-key" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"private_key_pem":"-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmU=\n-----END OPENSSH PRIVATE KEY-----","passphrase":"agent-passphrase-01"}')"
  assert_eq "$key_code" "200" "PUT secrets/ssh-key must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.saved')" "true" "ssh-key must report saved=true"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.has_passphrase')" "true" "ssh-key must report has_passphrase=true"

  http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" -H "$AUTH_HDR" >/dev/null
  assert_not_contains "$(cat "$GATE_HTTP_BODY")" "BEGIN OPENSSH PRIVATE KEY" "GET config must never echo private key PEM"
  assert_not_contains "$(cat "$GATE_HTTP_BODY")" "agent-passphrase-01" "GET config must never echo passphrase"
  json_field "$GATE_HTTP_BODY" '.secret_fingerprints.ssh_private_key' >/dev/null

  # 4. Incrementally configure cluster via PATCH /config (RFC 7396)
  local patch_code
  patch_code="$(http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{
      "vars": {
        "control_plane_endpoint": "192.168.26.30:6443",
        "vip_interface": "ens18",
        "dns_upstream": "192.168.26.1",
        "registry": {
          "url": "192.168.26.3/rtkk",
          "host": "192.168.26.3",
          "username": "admin",
          "password": "agent-secret-password-99"
        }
      },
      "hosts": {
        "cp-1": "192.168.26.31",
        "wk-1": "192.168.26.40"
      },
      "roles": {
        "kube_control_plane": ["cp-1"],
        "kube_node": ["wk-1"],
        "etcd": ["cp-1"]
      }
    }')"
  assert_eq "$patch_code" "200" "PATCH cluster config must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.configured')" "true" "PATCH must transition configured to true"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.hosts_count')" "2" "PATCH must report 2 hosts"

  # 5. Export sanitized YAML, modify dns_upstream, and PUT back as application/x-yaml
  local exp_yaml="${GATE_TMP_DIR}/exported.yaml"
  curl -fsS -H "$AUTH_HDR" "${GATE_BASE_URL}/api/v1/clusters/${cid}/config/export" > "$exp_yaml"
  sed -i 's/192.168.26.1/192.168.26.53/g' "$exp_yaml"
  local put_yaml_code
  put_yaml_code="$(http_status PUT "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" \
    -H "$AUTH_HDR" -H "Content-Type: application/x-yaml" \
    --data-binary "@${exp_yaml}")"
  assert_eq "$put_yaml_code" "200" "PUT cluster config with application/x-yaml must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.configured')" "true" "YAML PUT must keep configured=true"

  # 5b. Fill all 14 recommended component versions into agent-prod so deploy/templates render cleanly
  local src_code rec_versions patch_ver_code
  src_code="$(http_status GET "${GATE_BASE_URL}/api/v1/settings/artifact-sources" -H "$AUTH_HDR")"
  assert_eq "$src_code" "200" "GET artifact-sources for step08 must return 200"
  rec_versions="$(jq -c '.recommended_versions' "$GATE_HTTP_BODY")"
  patch_ver_code="$(http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d "$(jq -nc --argjson v "$rec_versions" '{vars: $v}')")"
  assert_eq "$patch_ver_code" "200" "patch recommended versions onto agent-prod must return 200"

  # 6. Trigger tagged diskless job & verify GET /api/v1/jobs/{id}/logs
  local run_code job_id state logs_code
  run_code="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/operations/run" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"playbook":"deploy","tags":["nonexistent_agent_smoke"]}')"
  assert_eq "$run_code" "200" "tagged deploy job must return 200"
  job_id="$(json_field "$GATE_HTTP_BODY" '.job_id')"
  state="$(wait_job_terminal "$job_id" "$ADMIN_TOKEN" 20)"
  assert_eq "$state" "succeeded" "tagged job must succeed"

  logs_code="$(http_status GET "${GATE_BASE_URL}/api/v1/jobs/${job_id}/logs?tail=20" -H "$AUTH_HDR")"
  assert_eq "$logs_code" "200" "GET /api/v1/jobs/{id}/logs must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.job_id')" "$job_id" "logs response must match job_id"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.exit_code')" "0" "logs exit_code must be 0"

  # 7. Verify GET .../backups/kubeconfig returns 404 before any encrypted backup exists
  local kc_code
  kc_code="$(http_status GET "${GATE_BASE_URL}/api/v1/clusters/${cid}/backups/kubeconfig" -H "$AUTH_HDR")"
  assert_eq "$kc_code" "404" "kubeconfig endpoint must return 404 before backup exists"

  # 8. Reset cluster config back to clean-slate via DELETE .../config
  local del_code
  del_code="$(http_status DELETE "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" -H "$AUTH_HDR")"
  assert_eq "$del_code" "200" "DELETE cluster config must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.reset')" "true" "DELETE must return reset=true"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.configured')" "false" "DELETE must reset configured=false"
}

test_preflight_ntp_and_sysctl_render() {
  (
    cd "$REPO_ROOT"
    cargo test --test configs_render_tests phase2_preflight_ntp_and_sysctl_render_and_conditions --locked -- --exact
  )
}

test_control_plane_kubevip_etcd_kubelet() {
  local cid
  cid="$(cat "$CID_FILE")"

  local src_code rec_versions
  src_code="$(http_status GET "${GATE_BASE_URL}/api/v1/settings/artifact-sources" -H "$AUTH_HDR")"
  assert_eq "$src_code" "200" "GET artifact-sources after config reset must return 200"
  rec_versions="$(jq -c '.recommended_versions' "$GATE_HTTP_BODY")"

  local patch_code
  patch_code="$(http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d "$(jq -nc --argjson rv "$rec_versions" '{
      vars: ($rv + {
        control_plane_endpoint: "192.168.26.30:6443",
        vip_interface: "ens18",
        dns_upstream: "192.168.26.1",
        registry: {url: "192.168.26.3/rtkk", host: "192.168.26.3", username: "admin", password: "secret"}
      }),
      role_vars: {
        kube_control_plane: {
          kubelet_system_reserved_memory: "512Mi",
          kubelet_kube_reserved_memory: "512Mi"
        },
        kube_node: {
          kubelet_system_reserved_memory: "1Gi",
          kubelet_kube_reserved_memory: "1Gi",
          kubelet_eviction_hard_memory_available: "1Gi"
        }
      },
      hosts: {
        "host-p31": "192.168.26.31",
        "host-p32": "192.168.26.32",
        "host-p33": "192.168.26.33",
        "host-p40": "192.168.26.40",
        "host-p41": "192.168.26.41",
        "host-p42": "192.168.26.42",
        "host-p43": "192.168.26.43",
        "host-p44": "192.168.26.44",
        "host-p45": "192.168.26.45",
        "host-p46": "192.168.26.46",
        "host-p47": "192.168.26.47",
        "host-p48": "192.168.26.48",
        "host-p49": "192.168.26.49"
      },
      roles: {
        kube_control_plane: ["host-p31", "host-p32", "host-p33"],
        kube_node: ["host-p40", "host-p41", "host-p42", "host-p43", "host-p44", "host-p45", "host-p46", "host-p47", "host-p48", "host-p49"],
        etcd: ["host-p31", "host-p32", "host-p33"]
      }
    }')")"
  assert_eq "$patch_code" "200" "PATCH 3M+10W topology must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.hosts_count')" "13" "3M+10W topology must report 13 hosts"

  local rcode
  rcode="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/templates/render" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"host":"host-p31","templates":["kube-vip.yaml","etcd.service","kubeadm-config.yaml"]}')"
  assert_eq "$rcode" "200" "template render for host-p31 must return 200"
  assert_eq "$(jq '[.files[] | select(.syntax_valid != true)] | length' "$GATE_HTTP_BODY")" "0" "all rendered control-plane files must be syntax_valid"

  local kv_content etcd_content ka_content
  kv_content="$(jq -r '.files[] | select(.name == "kube-vip.yaml") | .content' "$GATE_HTTP_BODY")"
  etcd_content="$(jq -r '.files[] | select(.name == "etcd.service") | .content' "$GATE_HTTP_BODY")"
  ka_content="$(jq -r '.files[] | select(.name == "kubeadm-config.yaml") | .content' "$GATE_HTTP_BODY")"

  assert_contains "$kv_content" 'value: '\''15'\''' "kube-vip lease duration must be 15"
  assert_contains "$kv_content" 'value: '\''10'\''' "kube-vip renew deadline must be 10"
  assert_contains "$kv_content" 'value: '\''2'\''' "kube-vip retry period must be 2"
  assert_contains "$etcd_content" "--quota-backend-bytes=4294967296" "etcd quota must be 4GiB"
  assert_contains "$etcd_content" "--auto-compaction-mode=periodic" "etcd auto compaction mode must be periodic"
  assert_contains "$etcd_content" "--auto-compaction-retention=1h" "etcd auto compaction retention must be 1h"
  assert_contains "$etcd_content" "LimitNOFILE=1048576" "etcd LimitNOFILE must be 1048576"
  assert_contains "$ka_content" 'memory: "512Mi"' "Master role var override (512Mi) must apply to host-p31"
  assert_contains "$ka_content" "maxParallelImagePulls: 3" "kubeadm-config must set maxParallelImagePulls: 3"
  assert_contains "$ka_content" "enable-aggregator-routing" "kubeadm-config must include enable-aggregator-routing"

  rcode="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/templates/render" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"host":"host-p40","templates":["kubeadm-config.yaml"]}')"
  assert_eq "$rcode" "200" "template render for host-p40 must return 200"
  local wk_ka
  wk_ka="$(jq -r '.files[0].content' "$GATE_HTTP_BODY")"
  assert_contains "$wk_ka" 'memory: "1Gi"' "Worker role var override (1Gi) must apply to host-p40"
  assert_contains "$wk_ka" 'memory.available: "1Gi"' "Worker evictionHard override (1Gi) must apply to host-p40"

  (
    cd "$REPO_ROOT"
    cargo test --test configs_render_tests phase2_control_plane_kubevip_etcd_kubelet_and_nonroot_sync --locked -- --exact
  )
}

test_cilium_kpr_lrp_and_coredns_ha() {
  local cid
  cid="$(cat "$CID_FILE")"

  local patch_code
  patch_code="$(http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{
      "vars": {
        "cilium_l2_announcements": true,
        "cilium_kube_proxy_replacement": true,
        "cilium_routing_mode": "native",
        "cilium_auto_direct_node_routes": true,
        "cilium_bpf_masquerade": true
      }
    }')"
  assert_eq "$patch_code" "200" "PATCH Cilium native/KPR/L2 must return 200"

  local rcode
  rcode="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/templates/render" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"host":"host-p31","templates":["cilium-values.yaml","nodelocaldns.yaml"]}')"
  assert_eq "$rcode" "200" "render cilium-values & nodelocaldns must return 200"
  assert_eq "$(jq '[.files[] | select(.syntax_valid != true)] | length' "$GATE_HTTP_BODY")" "0" "cilium & nodelocaldns must be syntax_valid"

  local cilium_content ndns_content
  cilium_content="$(jq -r '.files[] | select(.name == "cilium-values.yaml") | .content' "$GATE_HTTP_BODY")"
  ndns_content="$(jq -r '.files[] | select(.name == "nodelocaldns.yaml") | .content' "$GATE_HTTP_BODY")"

  assert_contains "$cilium_content" 'routingMode: "native"' "cilium-values must enable native routing"
  assert_contains "$cilium_content" "localRedirectPolicies:" "cilium-values must enable localRedirectPolicies"
  assert_contains "$cilium_content" "hostNamespaceOnly: true" "cilium-values must enable socketLB.hostNamespaceOnly"
  assert_contains "$cilium_content" "k8sClientRateLimit:" "cilium-values must configure k8sClientRateLimit"
  assert_contains "$cilium_content" "qps: 20" "cilium k8sClientRateLimit.qps must be 20"
  assert_contains "$cilium_content" "burst: 40" "cilium k8sClientRateLimit.burst must be 40"

  assert_contains "$ndns_content" "kind: CiliumLocalRedirectPolicy" "nodelocaldns must render CiliumLocalRedirectPolicy"
  assert_contains "$ndns_content" "dnsPolicy: Default" "nodelocaldns must keep dnsPolicy: Default"
  assert_not_contains "$ndns_content" "hostNetwork: true" "LRP nodelocaldns must not enable hostNetwork"

  (
    cd "$REPO_ROOT"
    cargo test --test configs_render_tests phase2_cilium_kpr_lrp_kubeproxy_skip_and_coredns_ha --locked -- --exact
  )
}

test_addons_rbac_metrics_and_preview() {
  local cid
  cid="$(cat "$CID_FILE")"

  local patch_code
  patch_code="$(http_status PATCH "${GATE_BASE_URL}/api/v1/clusters/${cid}/config" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"vars":{"addons":{"metrics_server":true}}}')"
  assert_eq "$patch_code" "200" "PATCH addons.metrics_server=true must return 200"

  local rcode
  rcode="$(http_status POST "${GATE_BASE_URL}/api/v1/clusters/${cid}/templates/render" \
    -H "$AUTH_HDR" -H "Content-Type: application/json" \
    -d '{"host":"host-p31","templates":["all"]}')"
  assert_eq "$rcode" "200" "render all 9 templates must return 200"
  assert_eq "$(json_field "$GATE_HTTP_BODY" '.files | length')" "9" "must render all 9 templates"
  assert_eq "$(jq '[.files[] | select(.syntax_valid != true)] | length' "$GATE_HTTP_BODY")" "0" "all 9 templates must pass syntax validation"

  local ms_content lv_content
  ms_content="$(jq -r '.files[] | select(.name == "metrics-server.yaml") | .content' "$GATE_HTTP_BODY")"
  lv_content="$(jq -r '.files[] | select(.name == "local-volume.yaml") | .content' "$GATE_HTTP_BODY")"
  assert_contains "$ms_content" "emptyDir: {}" "metrics-server must mount emptyDir for /tmp"
  assert_contains "$ms_content" "insecureSkipTLSVerify: true" "metrics-server APIService must set insecureSkipTLSVerify: true"
  assert_contains "$lv_content" "name: local-retain" "OpenEBS manifest must include local-retain StorageClass"
  assert_not_contains "$lv_content" '"secrets"' "OpenEBS ClusterRole must not grant secrets"
  assert_not_contains "$lv_content" '"pods/exec"' "OpenEBS ClusterRole must not grant pods/exec"
  assert_not_contains "$lv_content" '"*"' "OpenEBS ClusterRole must not contain wildcard permissions"

  local art_code
  art_code="$(http_status GET "${GATE_BASE_URL}/api/v1/artifacts/status?cluster_id=${cid}" -H "$AUTH_HDR")"
  assert_eq "$art_code" "200" "GET /api/v1/artifacts/status must return 200"
  assert_contains "$(cat "$GATE_HTTP_BODY")" '"metrics-server"' "artifacts status must dynamically include metrics-server image"

  (
    cd "$REPO_ROOT"
    cargo test --test configs_render_tests phase2_addons_rbac_metrics_server_and_kubectl_kubeconfig_hygiene --locked -- --exact
  )
}

run_assertion "clean-slate-and-agent-curl-workflow" test_clean_slate_and_agent_curl_workflow
run_assertion "preflight-ntp-and-sysctl-render" test_preflight_ntp_and_sysctl_render
run_assertion "control-plane-kubevip-etcd-kubelet" test_control_plane_kubevip_etcd_kubelet
run_assertion "cilium-kpr-lrp-and-coredns-ha" test_cilium_kpr_lrp_and_coredns_ha
run_assertion "addons-rbac-metrics-and-preview" test_addons_rbac_metrics_and_preview

gate_pass "step08"
