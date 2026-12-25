#!/usr/bin/env bash
# Cleanup/recovery smoke: failed/partial up, externally killed nested
# containers, MiniStack crash, and cross-sandbox isolation. Unrelated user
# resources are preserved while managed resources are removed with zero
# orphaned containers, networks, or volumes. Each case uses `ether up --json`,
# `ether down --json`, and `ether prune --all --json`.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

if [ ! -S /var/run/docker.sock ]; then
  if [ "${ETHER_REQUIRE_DOCKER:-0}" = "1" ]; then
    echo "docker socket /var/run/docker.sock is required (ETHER_REQUIRE_DOCKER=1)" >&2
    exit 1
  fi
  echo "Docker socket not available; skipping cleanup recovery smoke test"
  exit 0
fi

export ETHER_CONTAINER_SOCKET=/var/run/docker.sock
unset DOCKER_HOST

cargo build --manifest-path "$REPO_ROOT/Cargo.toml" --workspace
BIN="$REPO_ROOT/target/debug/ether"

SANDBOX_ROOT="$(mktemp -d)"
SENTINEL_SUFFIX="$$"
SENTINEL_CONTAINER="user-sentinel-container-$SENTINEL_SUFFIX"
SENTINEL_NETWORK="user-sentinel-network-$SENTINEL_SUFFIX"
SENTINEL_VOLUME="user-sentinel-volume-$SENTINEL_SUFFIX"
LISTENER_PID=""

cleanup() {
  status=$?
  set +e
  if [ -n "${LISTENER_PID:-}" ]; then
    kill "$LISTENER_PID" >/dev/null 2>&1 || true
  fi
  docker rm -f "$SENTINEL_CONTAINER" >/dev/null 2>&1 || true
  docker network rm "$SENTINEL_NETWORK" >/dev/null 2>&1 || true
  docker volume rm "$SENTINEL_VOLUME" >/dev/null 2>&1 || true
  rm -rf "$SANDBOX_ROOT"
  exit "$status"
}
trap cleanup EXIT

run_capture() {
  local step="$1"
  local output_file="$2"
  shift 2
  local exit_status=0
  "$@" > "$output_file" || exit_status=$?
  if [ "$exit_status" -ne 0 ]; then
    echo "==> $step failed (exit $exit_status)" >&2
    if [ -s "$output_file" ]; then
      echo "--- $output_file ---" >&2
      cat "$output_file" >&2
      printf '\n' >&2
    fi
    return "$exit_status"
  fi
}

assert_sentinel_intact() {
  docker inspect "$SENTINEL_CONTAINER" >/dev/null
  docker network inspect "$SENTINEL_NETWORK" >/dev/null
  docker volume inspect "$SENTINEL_VOLUME" >/dev/null
}

assert_zero_orphans() {
  local sandbox="$1"
  local before_volumes="$2"
  local failed=0
  if [ -n "$(docker ps -aq --filter label=ether.managed=true --filter label=ether.sandbox="$sandbox" 2>/dev/null || true)" ]; then
    echo "orphaned $sandbox managed container remains" >&2
    failed=1
  fi
  if [ -n "$(docker ps -aq --filter label=ministack.instance="$sandbox":4566 2>/dev/null || true)" ]; then
    echo "orphaned $sandbox ministack container remains" >&2
    failed=1
  fi
  if docker ps -a --format '{{.Names}}' | grep -Eq "^(ether-sandbox-${sandbox}|ministack-.*${sandbox})"; then
    echo "orphaned $sandbox named container remains" >&2
    failed=1
  fi
  if docker network ls --format '{{.Name}}' | grep -q "^ether-net-${sandbox}$"; then
    echo "orphaned $sandbox network remains" >&2
    failed=1
  fi
  if [ -n "$(docker network ls -q --filter label=ether.sandbox="$sandbox" 2>/dev/null || true)" ]; then
    echo "orphaned $sandbox labeled network remains" >&2
    failed=1
  fi
  if [ -n "$(docker volume ls -q --filter label=ether.sandbox="$sandbox" 2>/dev/null || true)" ]; then
    echo "orphaned $sandbox labeled volume remains" >&2
    failed=1
  fi
  if [ -f "$before_volumes" ]; then
    local new_volumes
    new_volumes="$(docker volume ls -q 2>/dev/null | sort | comm -13 "$before_volumes" - || true)"
    if [ -n "$new_volumes" ]; then
      echo "orphaned $sandbox volumes remain: $new_volumes" >&2
      failed=1
    fi
  fi
  if [ "$failed" -ne 0 ]; then
    return 1
  fi
}

create_sentinel() {
  docker run -d --name "$SENTINEL_CONTAINER" \
    --label "ether.sandbox=other-sandbox" \
    --label "user.sentinel=true" \
    redis:7-alpine redis-server --port 16399 --save "" >/dev/null
  docker network create --label "user.sentinel=true" "$SENTINEL_NETWORK" >/dev/null
  docker volume create --label "user.sentinel=true" "$SENTINEL_VOLUME" >/dev/null
}

create_sentinel

echo "==> case 1: failed/partial up with nested service error then prune --all"
FAIL_DIR="$SANDBOX_ROOT/failup"
mkdir -p "$FAIL_DIR"
cat > "$FAIL_DIR/.ether.toml" <<'TOML'
[sandbox]
name = "failup"
startup_timeout_ms = 120000

[cloud.ministack]
port = 4566
full_image = true
rds_base_port = 15632

[services.postgres]
enabled = true
init_sql = "CREATE TABLE broken("
TOML
docker volume ls -q | sort > "$FAIL_DIR/volumes.before"
set +e
(cd "$FAIL_DIR" && timeout 300 "$BIN" up --json > up.json)
up_status=$?
set -e
if [ "$up_status" -eq 0 ]; then
  echo "expected failed up for invalid nested init_sql" >&2
  exit 1
fi
python3 - "$FAIL_DIR/up.json" <<'PY'
import json, sys
resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is False, resp
assert resp["command"] == "up", resp
PY
run_capture failup-prune "$FAIL_DIR/prune.json" \
  bash -c "cd '$FAIL_DIR' && timeout 180 '$BIN' prune --all --json"
python3 - "$FAIL_DIR/prune.json" <<'PY'
import json, sys
resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "prune", resp
assert "failup" in resp["data"]["removed_sandboxes"], resp["data"]
PY
if [ -f "$FAIL_DIR/.ether/sandboxes/failup.events.jsonl" ]; then
  python3 - "$FAIL_DIR/.ether/sandboxes/failup.events.jsonl" <<'PY'
import json, sys
kinds = [json.loads(line)["kind"] for line in open(sys.argv[1], encoding="utf-8") if line.strip()]
assert "SANDBOX_ERROR" in kinds, kinds
assert "SEED_COMPLETED" not in kinds, kinds
PY
fi
assert_zero_orphans failup "$FAIL_DIR/volumes.before"
assert_sentinel_intact

echo "==> case 2: externally killed RDS/cache/ECS/Lambda nested containers then down/prune"
KILL_DIR="$SANDBOX_ROOT/killnested"
mkdir -p "$KILL_DIR"
cat > "$KILL_DIR/.ether.toml" <<'TOML'
[sandbox]
name = "killnested"
startup_timeout_ms = 180000

[cloud.ministack]
port = 4566
rds_base_port = 15633
elasticache_base_port = 16639

[services.postgres]
enabled = true

[services.redis]
enabled = true

[services.lambda]
strict = true

[[services.lambda.functions]]
name = "echo"
runtime = "python3.12"
handler = "index.handler"
inline_code = "def handler(event, context):\n    return {'statusCode': 200, 'body': 'ok'}\n"
warm = true

[services.ecs]
cluster_name = "ether-killnested"
subnets = ["subnet-killnested"]
security_groups = ["sg-killnested"]

[[services.ecs.task_definitions]]
family = "cache"
launch = "service"
desired_count = 1
network_mode = "bridge"

[[services.ecs.task_definitions.containers]]
name = "cache"
image = "redis:7-alpine"
command = ["redis-server", "--port", "18091", "--save", ""]
ports = [18091]
essential = true
TOML
docker volume ls -q | sort > "$KILL_DIR/volumes.before"
run_capture killnested-up "$KILL_DIR/up.json" \
  bash -c "cd '$KILL_DIR' && timeout 360 '$BIN' up --json"
python3 - "$KILL_DIR/up.json" <<'PY'
import json, sys
resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True, resp
assert resp["sandbox_id"] == "killnested", resp
PY
NESTED_IDS="$(docker ps -aq --filter label=ministack.instance=killnested:4566)"
if [ -z "$NESTED_IDS" ]; then
  echo "no nested containers found to kill for killnested" >&2
  exit 1
fi
docker rm -f -v $NESTED_IDS >/dev/null
set +e
(cd "$KILL_DIR" && timeout 240 "$BIN" down --json > down.json)
down_status=$?
set -e
if [ "$down_status" -ne 0 ]; then
  echo "down reported recoverable error after nested container kill; continuing to prune" >&2
fi
run_capture killnested-prune "$KILL_DIR/prune.json" \
  bash -c "cd '$KILL_DIR' && timeout 240 '$BIN' prune --all --json"
python3 - "$KILL_DIR/prune.json" <<'PY'
import json, sys
resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "prune", resp
assert "killnested" in resp["data"]["removed_sandboxes"], resp["data"]
PY
assert_zero_orphans killnested "$KILL_DIR/volumes.before"
assert_sentinel_intact

echo "==> case 3: MiniStack crash then down/prune"
CRASH_DIR="$SANDBOX_ROOT/crashmini"
mkdir -p "$CRASH_DIR"
cat > "$CRASH_DIR/.ether.toml" <<'TOML'
[sandbox]
name = "crashmini"
startup_timeout_ms = 90000

[cloud.ministack]
port = 4566
rds_base_port = 15634
elasticache_base_port = 16640

[services.postgres]
enabled = true

[services.redis]
enabled = true

[services.memcached]
enabled = true
TOML
docker volume ls -q | sort > "$CRASH_DIR/volumes.before"
run_capture crashmini-up "$CRASH_DIR/up.json" \
  bash -c "cd '$CRASH_DIR' && timeout 240 '$BIN' up --json"
docker kill "ether-sandbox-crashmini-ministack" >/dev/null
run_capture crashmini-down "$CRASH_DIR/down.json" \
  bash -c "cd '$CRASH_DIR' && timeout 180 '$BIN' down --json"
python3 - "$CRASH_DIR/down.json" <<'PY'
import json, sys
resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "down", resp
assert resp["data"]["status"] == "STOPPED", resp["data"]
PY
run_capture crashmini-prune "$CRASH_DIR/prune.json" \
  bash -c "cd '$CRASH_DIR' && timeout 180 '$BIN' prune --all --json"
python3 - "$CRASH_DIR/prune.json" <<'PY'
import json, sys
resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "prune", resp
assert "crashmini" in resp["data"]["removed_sandboxes"], resp["data"]
PY
assert_zero_orphans crashmini "$CRASH_DIR/volumes.before"
assert_sentinel_intact

echo "Cleanup recovery smoke passed"
