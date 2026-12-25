#!/usr/bin/env bash
# Fullstack E2E smoke: copies examples/fullstack-smoke into a temporary sandbox,
# runs `ether up --json`, executes app/run_smoke.py, runs `ether down --json`
# and `ether prune --all --json`, and asserts zero orphaned containers/networks/
# volumes plus redaction of custom secret values.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

if [ ! -S /var/run/docker.sock ]; then
  if [ "${ETHER_REQUIRE_DOCKER:-0}" = "1" ]; then
    echo "docker socket /var/run/docker.sock is required (ETHER_REQUIRE_DOCKER=1)" >&2
    exit 1
  fi
  echo "Docker socket not available; skipping fullstack smoke test"
  exit 0
fi

export ETHER_CONTAINER_SOCKET=/var/run/docker.sock
unset DOCKER_HOST

cargo build --manifest-path "$REPO_ROOT/Cargo.toml" --workspace
BIN="$REPO_ROOT/target/debug/ether"
SANDBOX="$(mktemp -d)"
VOLUMES_BEFORE="$SANDBOX/volumes.before"

cleanup() {
  status=$?
  set +e
  if [ -n "${SANDBOX:-}" ] && [ -d "$SANDBOX" ]; then
    (cd "$SANDBOX" && timeout 180 "$BIN" down --json >/dev/null 2>&1)
    (cd "$SANDBOX" && timeout 180 "$BIN" prune --all --json >/dev/null 2>&1)
  fi
  if command -v docker >/dev/null 2>&1; then
    if [ -n "$(docker ps -aq --filter label=ether.managed=true --filter label=ether.sandbox=fullstack 2>/dev/null || true)" ]; then
      echo "orphaned fullstack ether-managed container remains" >&2
      status=1
    fi
    if [ -n "$(docker ps -aq --filter label=ministack.instance=fullstack:4566 2>/dev/null || true)" ]; then
      echo "orphaned fullstack ministack container remains" >&2
      status=1
    fi
    if docker ps -a --format '{{.Names}}' 2>/dev/null | grep -Eq '^(ether-sandbox-fullstack|ministack-.*fullstack)'; then
      echo "orphaned fullstack named container remains" >&2
      status=1
    fi
    if docker network ls --format '{{.Name}}' 2>/dev/null | grep -q '^ether-net-fullstack$'; then
      echo "orphaned fullstack network remains" >&2
      status=1
    fi
    if [ -n "$(docker network ls -q --filter label=ether.sandbox=fullstack 2>/dev/null || true)" ]; then
      echo "orphaned fullstack labeled network remains" >&2
      status=1
    fi
    if [ -n "$(docker volume ls -q --filter label=ether.sandbox=fullstack 2>/dev/null || true)" ]; then
      echo "orphaned fullstack labeled volume remains" >&2
      status=1
    fi
    if [ -n "$(docker volume ls -q --filter label=ministack.instance=fullstack:4566 2>/dev/null || true)" ]; then
      echo "orphaned fullstack ministack volume remains" >&2
      status=1
    fi
    if [ -f "$VOLUMES_BEFORE" ]; then
      local new_volumes
      new_volumes="$(docker volume ls -q 2>/dev/null | sort | comm -13 "$VOLUMES_BEFORE" - || true)"
      if [ -n "$new_volumes" ]; then
        echo "orphaned fullstack volumes remain: $new_volumes" >&2
        status=1
      fi
    fi
  fi
  rm -rf "$SANDBOX"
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

docker volume ls -q 2>/dev/null | sort > "$VOLUMES_BEFORE" || true

cp -R "$REPO_ROOT/examples/fullstack-smoke/." "$SANDBOX/"
cd "$SANDBOX"
test -f .ether.toml
test -f migrations/001_init.sql
test -f app/run_smoke.py
test -f web/index.html

echo "==> fullstack up"
run_capture fullstack-up up.json timeout 420 "$BIN" up --json
python3 - up.json <<'PY'
import json
import sys

raw = open(sys.argv[1], encoding="utf-8").read()
assert "custom-fullstack-smoke-secret" not in raw, raw
resp = json.loads(raw)
assert resp["ok"] is True and resp["command"] == "up", resp
assert resp["sandbox_id"] == "fullstack", resp
data = resp["data"]
assert data["status"] == "RUNNING", data
assert data["container_name"] == "ether-sandbox-fullstack-ministack", data
assert data["network_name"] == "ether-net-fullstack", data
assert data["nested"]["ministack_hostname"] == "fullstack", data["nested"]
assert data["nested"]["rds_base_port"] == 15532, data["nested"]
assert data["nested"]["elasticache_base_port"] == 16539, data["nested"]
assert data["nested"]["opensearch_base_port"] == 14771, data["nested"]
assert data["nested"]["opensearch_dashboards_base_port"] == 15801, data["nested"]
services = data["services"]
assert services["postgres"]["port"] == 15532, services["postgres"]
assert services["redis"]["port"] == 16539, services["redis"]
assert services["memcached"]["port"] == 16540, services["memcached"]
assert services["opensearch"]["status"] == "available", services["opensearch"]
assert services["api_gateway"]["status"] == "available", services["api_gateway"]
assert services["lambda"]["functions"][0]["name"] == "fullstack-api", services["lambda"]
assert data["ecs"]["cluster"]["name"] == "ether-fullstack", data["ecs"]
assert data["ecs"]["services"][0]["name"] == "cache", data["ecs"]
env = data["env"]
for key in [
    "DATABASE_URL",
    "PGHOST", "PGPORT", "PGUSER", "PGPASSWORD", "PGDATABASE",
    "REDIS_URL", "REDIS_HOST", "REDIS_PORT",
    "MEMCACHED_SERVERS", "MEMCACHED_HOST", "MEMCACHED_PORT",
    "OPENSEARCH_ENDPOINT",
    "API_BASE_URL", "API_ID", "API_STAGE",
    "LAMBDA_FULLSTACK_API_NAME", "LAMBDA_FULLSTACK_API_ARN",
    "ECS_CLUSTER", "ECS_CLUSTER_ARN",
    "ECS_TASK_DEFINITION_CACHE", "ECS_SERVICE_CACHE", "ECS_SERVICE_CACHE_ARN",
    "ECS_SERVICE_URL_CACHE",
    "ETHER_SECRET_FULLSTACK_DUMMY", "ETHER_SECRET_FULLSTACK_CUSTOM",
    "ETHER_QUEUE_FULLSTACK_FIFO_FIFO_URL",
]:
    assert key in env, (key, sorted(env))
assert env["ETHER_SECRET_FULLSTACK_DUMMY"] == "ether-local", env
assert env["ETHER_SECRET_FULLSTACK_CUSTOM"] == "<redacted>", env
assert "custom-fullstack-smoke-secret" not in raw, raw
PY

echo "==> fullstack flow"
run_capture fullstack-flow flow.out timeout 420 python3 app/run_smoke.py --up up.json
grep -q 'fullstack smoke ok' flow.out

echo "==> fullstack down"
run_capture fullstack-down down.json timeout 180 "$BIN" down --json
python3 - down.json <<'PY'
import json
import sys

raw = open(sys.argv[1], encoding="utf-8").read()
assert "custom-fullstack-smoke-secret" not in raw, raw
resp = json.loads(raw)
assert resp["ok"] is True and resp["command"] == "down", resp
assert resp["data"]["status"] == "STOPPED", resp["data"]
assert resp["data"]["rds_instance"] == "ether-fullstack-postgres", resp["data"]
assert resp["data"]["redis_instance"] == "ether-fullstack-redis", resp["data"]
assert resp["data"]["memcached_instance"] == "ether-fullstack-memcached", resp["data"]
assert resp["data"]["api_gateway"]["status"] == "deleted", resp["data"]
assert resp["data"]["lambda"]["functions"][0]["status"] == "deleted", resp["data"]
assert resp["data"]["opensearch"]["status"] == "deleted", resp["data"]
assert resp["data"]["ecs"]["cluster"]["status"] == "deleted", resp["data"]
PY
if grep -q "custom-fullstack-smoke-secret" \
  .ether/sandboxes/fullstack.json .ether/sandboxes/fullstack.events.jsonl down.json up.json; then
  echo "custom fullstack secret leaked into state, events, or JSON output" >&2
  exit 1
fi

echo "==> fullstack prune"
run_capture fullstack-prune prune.json timeout 180 "$BIN" prune --all --json
python3 - prune.json <<'PY'
import json
import sys

raw = open(sys.argv[1], encoding="utf-8").read()
assert "custom-fullstack-smoke-secret" not in raw, raw
resp = json.loads(raw)
assert resp["ok"] is True and resp["command"] == "prune", resp
data = resp["data"]
assert "fullstack" in data["removed_sandboxes"], data
assert "ether-fullstack-postgres" in data["removed_rds_instances"], data
assert {"ether-fullstack-redis", "ether-fullstack-memcached"} <= set(data["removed_cache_instances"]), data
assert set(data["removed_secrets"]) == {"fullstack/dummy", "fullstack/custom"}, data
assert "fullstack-jobs" in data["removed_queues"], data
assert "fullstack-fifo.fifo" in data["removed_queues"], data
assert "fullstack-topic" in data["removed_topics"], data
assert "fullstack-bus" in data["removed_event_buses"], data
assert "ether-fullstack" in data["removed_ecs_clusters"], data
assert "fullstack-search" in data["removed_opensearch_domains"], data
assert len(data["removed_api_gateway_apis"]) == 1, data
assert data["removed_lambda_functions"] == ["fullstack-api"], data
PY
python3 - .ether/sandboxes/fullstack.events.jsonl <<'PY'
import json
import sys

raw = open(sys.argv[1], encoding="utf-8").read()
assert "custom-fullstack-smoke-secret" not in raw, raw
kinds = [json.loads(line)["kind"] for line in raw.splitlines() if line.strip()]
for required in [
    "DATABASE_PROVISIONED",
    "CACHE_PROVISIONED",
    "RESOURCES_PROVISIONED",
    "ECS_PROVISIONED",
    "OPENSEARCH_PROVISIONED",
    "LAMBDA_PROVISIONED",
    "API_GATEWAY_PROVISIONED",
    "SEED_COMPLETED",
    "API_GATEWAY_CLEANED",
    "LAMBDA_CLEANED",
    "OPENSEARCH_CLEANED",
    "ECS_CLEANED",
    "RESOURCES_CLEANED",
    "CACHE_CLEANED",
    "DATABASE_CLEANED",
    "NESTED_CLEANUP_VERIFIED",
    "SANDBOX_STOPPED",
    "SANDBOX_PRUNED",
]:
    assert required in kinds, (required, kinds)
assert kinds.index("SEED_COMPLETED") < kinds.index("SANDBOX_STOPPED") < kinds.index("SANDBOX_PRUNED")
PY

if [ -n "$(docker ps -aq --filter label=ether.managed=true --filter label=ether.sandbox=fullstack 2>/dev/null || true)" ]; then
  echo "orphaned fullstack container remains" >&2
  exit 1
fi
if [ -n "$(docker ps -aq --filter label=ministack.instance=fullstack:4566 2>/dev/null || true)" ]; then
  echo "orphaned fullstack ministack container remains" >&2
  exit 1
fi
if docker ps -a --format '{{.Names}}' | grep -Eq '^(ether-sandbox-fullstack|ministack-.*fullstack)'; then
  echo "orphaned fullstack named container remains" >&2
  exit 1
fi
if docker network ls --format '{{.Name}}' | grep -q '^ether-net-fullstack$'; then
  echo "orphaned fullstack network remains" >&2
  exit 1
fi
if [ -n "$(docker volume ls -q --filter label=ether.sandbox=fullstack 2>/dev/null || true)" ]; then
  echo "orphaned fullstack volume remains" >&2
  exit 1
fi

echo "Fullstack smoke passed"
