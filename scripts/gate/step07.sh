#!/usr/bin/env bash
# Stage B · Step 07 Gate: Single-volume /data Docker Compose (:19912) lifecycle & offline multi-cluster Park UI E2E (C28, C29, C42).
set -euo pipefail

# shellcheck source=scripts/gate/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib.sh"

gate_init "step07"

assert_file_exists "${REPO_ROOT}/deploy/docker/Dockerfile"
assert_file_exists "${REPO_ROOT}/deploy/compose/config/.env"
assert_file_exists "${REPO_ROOT}/deploy/compose/config/compose.yml"
assert_file_exists "${REPO_ROOT}/deploy/compose/lib/common.sh"
bash -n "${REPO_ROOT}/deploy/compose/lib/common.sh"
for s in env start stop down status remove; do
  assert_file_exists "${REPO_ROOT}/deploy/compose/scripts/${s}.sh"
  bash -n "${REPO_ROOT}/deploy/compose/scripts/${s}.sh"
done

python3 "${REPO_ROOT}/scripts/configs-guard.py"
python3 "${REPO_ROOT}/scripts/web-guard.py"

(
  cd "${REPO_ROOT}/web"
  npm run typecheck
  npm run build
)

(
  cd "$REPO_ROOT"
  cargo build --locked
)

test_playwright_parkui_offline_e2e() {
  local token_file="${GATE_WORK_DIR}/admin.token"
  "$RTKK_BIN" -l "${GATE_TMP_DIR}/daemon-e2e.log" \
    --listen "$GATE_BIND_ADDR" \
    --data-dir "$GATE_WORK_DIR" \
    --token-file "$token_file" &
  local pid=$!
  trap "kill -TERM ${pid} 2>/dev/null || true; wait ${pid} 2>/dev/null || true" EXIT
  wait_daemon_ready "${GATE_BASE_URL}/api/v1/health" 20

  local admin_token
  admin_token="$(tr -d '\r\n' < "$token_file")"

  (
    cd "${REPO_ROOT}/web"
    RTKK_E2E_BASE_URL="$GATE_BASE_URL" \
    RTKK_E2E_TOKEN="$admin_token" \
    npx playwright test e2e/parkui-and-journey.spec.ts
  )

  kill -TERM "$pid"
  wait "$pid" || true
}

test_compose_lifecycle_19912() {
  if ! command -v docker >/dev/null 2>&1; then
    echo "Docker daemon CLI is required for compose-lifecycle-19912 gate" >&2
    return 1
  fi

  local compose_sb="${GATE_TMP_DIR}/compose-stack"
  cp -R "${REPO_ROOT}/deploy/compose" "$compose_sb"

  (
    cd "$REPO_ROOT"
    cargo build --release --locked
    docker build -f deploy/docker/Dockerfile -t dex2all/rtkk:gate-local .
  )

  cat > "${compose_sb}/config/.env" <<EOF
RTKK_VERSION=gate-local
RTKK_PORT=${GATE_PORT}
TZ=Asia/Shanghai
EOF

  docker rm -f rtkk-daemon >/dev/null 2>&1 || true
  docker network rm rtkk-net >/dev/null 2>&1 || true
  trap 'bash "${compose_sb}/scripts/remove.sh" >/dev/null 2>&1 || true' EXIT

  bash "${compose_sb}/scripts/start.sh"
  wait_daemon_ready "http://127.0.0.1:${GATE_PORT}/api/v1/health" 30

  local status_out
  status_out="$(bash "${compose_sb}/scripts/status.sh")"
  assert_contains "$status_out" "${GATE_PORT}" "status.sh must report mapped host port"

  # Inspect /data security invariants inside the single-volume container
  docker exec rtkk-daemon test -f /data/rtkk.db
  docker exec rtkk-daemon test -f /data/master.key
  docker exec rtkk-daemon test -f /data/admin.token
  docker exec rtkk-daemon test -f /data/known_hosts
  docker exec rtkk-daemon test -d /data/downloads

  local data_mode db_mode key_mode token_mode
  data_mode="$(docker exec rtkk-daemon stat -c '%a' /data)"
  db_mode="$(docker exec rtkk-daemon stat -c '%a' /data/rtkk.db)"
  key_mode="$(docker exec rtkk-daemon stat -c '%a' /data/master.key)"
  token_mode="$(docker exec rtkk-daemon stat -c '%a' /data/admin.token)"
  assert_eq "$data_mode" "700" "/data inside container must be mode 700"
  assert_eq "$db_mode" "600" "/data/rtkk.db inside container must be mode 600"
  assert_eq "$key_mode" "600" "/data/master.key inside container must be mode 600"
  assert_eq "$token_mode" "600" "/data/admin.token inside container must be mode 600"

  # Ensure zero legacy configs/pki/rtkk_bak directories exist inside /data
  local legacy
  for legacy in configs pki rtkk_bak; do
    if docker exec rtkk-daemon test -e "/data/${legacy}"; then
      echo "Forbidden legacy path /data/${legacy} found in container" >&2
      return 1
    fi
  done

  bash "${compose_sb}/scripts/down.sh"
  bash "${compose_sb}/scripts/remove.sh"
  trap - EXIT
}

run_assertion "playwright-parkui-offline-e2e" test_playwright_parkui_offline_e2e
run_assertion "compose-lifecycle-19912" test_compose_lifecycle_19912

gate_pass "step07"
