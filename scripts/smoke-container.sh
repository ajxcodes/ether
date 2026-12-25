#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

if [ ! -S /var/run/docker.sock ]; then
  if [ "${ETHER_REQUIRE_DOCKER:-0}" = "1" ]; then
    echo "docker socket /var/run/docker.sock is required (ETHER_REQUIRE_DOCKER=1)" >&2
    exit 1
  fi
  echo "Docker socket not available; skipping container smoke test"
  exit 0
fi

export ETHER_CONTAINER_SOCKET=/var/run/docker.sock
unset DOCKER_HOST

cargo build --manifest-path "$REPO_ROOT/Cargo.toml" --workspace
BIN="$REPO_ROOT/target/debug/ether"
SANDBOX="$(mktemp -d)"
VOLUMES_BEFORE="$(mktemp)"
docker volume ls -q 2>/dev/null | sort > "$VOLUMES_BEFORE" || true
PG_SANDBOX=""
PGVECTOR_SANDBOX=""
CACHE_SANDBOX=""
MESSAGING_SANDBOX=""
ECS_SANDBOX=""
OPENSEARCH_SANDBOX=""
LAMBDA_SANDBOX=""

cleanup() {
  status=$?
  set +e
  for sandbox_dir in "$SANDBOX" "$PG_SANDBOX" "$PGVECTOR_SANDBOX" "$CACHE_SANDBOX" "$MESSAGING_SANDBOX" "$ECS_SANDBOX" "$OPENSEARCH_SANDBOX" "$LAMBDA_SANDBOX"; do
    if [ -n "$sandbox_dir" ] && [ -d "$sandbox_dir" ] && [ -x "$BIN" ]; then
      (cd "$sandbox_dir" && "$BIN" down --json >/dev/null 2>&1)
      (cd "$sandbox_dir" && "$BIN" prune --all --json >/dev/null 2>&1)
    fi
  done
  rm -rf "$SANDBOX"
  if [ -n "$PG_SANDBOX" ]; then
    rm -rf "$PG_SANDBOX"
  fi
  if [ -n "$PGVECTOR_SANDBOX" ]; then
    rm -rf "$PGVECTOR_SANDBOX"
  fi
  if [ -n "$CACHE_SANDBOX" ]; then
    rm -rf "$CACHE_SANDBOX"
  fi
  if [ -n "$MESSAGING_SANDBOX" ]; then
    rm -rf "$MESSAGING_SANDBOX"
  fi
  if [ -n "$ECS_SANDBOX" ]; then
    rm -rf "$ECS_SANDBOX"
  fi
  if [ -n "$OPENSEARCH_SANDBOX" ]; then
    rm -rf "$OPENSEARCH_SANDBOX"
  fi
  if [ -n "$LAMBDA_SANDBOX" ]; then
    rm -rf "$LAMBDA_SANDBOX"
  fi
  if command -v docker >/dev/null 2>&1; then
    local container_names=""
    local network_names=""
    container_names="$(docker ps -a --format '{{.Names}}' 2>/dev/null || true)"
    network_names="$(docker network ls --format '{{.Name}}' 2>/dev/null || true)"
    if grep -q '^ether-sandbox-' <<<"$container_names"; then
      echo "orphaned ether-sandbox containers remain" >&2
      status=1
    fi
    if grep -Eq 'ether-.*-postgres' <<<"$container_names"; then
      echo "orphaned ether RDS containers remain" >&2
      status=1
    fi
    if grep -Eq 'ministack-elasticache|ether-.*-(redis|memcached)' <<<"$container_names"; then
      echo "orphaned ether ElastiCache containers remain" >&2
      status=1
    fi
    if grep -q '^ministack-ecs-' <<<"$container_names"; then
      echo "orphaned ecs smoke container remains" >&2
      status=1
    fi
    if grep -Eq 'ministack-opensearch|ministack-opensearch-dashboards' <<<"$container_names"; then
      echo "orphaned OpenSearch smoke container remains" >&2
      status=1
    fi
    if grep -Eq 'ministack=lambda' <<<"$container_names"; then
      echo "orphaned Lambda smoke container remains" >&2
      status=1
    fi
    if [ -n "$(docker ps -aq --filter label=ministack=lambda 2>/dev/null || true)" ]; then
      echo "orphaned Lambda smoke container remains" >&2
      status=1
    fi
    if grep -q 'ether-net-smokeecs' <<<"$network_names"; then
      echo "orphaned ecs smoke network remains" >&2
      status=1
    fi
    if grep -q 'ether-net-smokeos' <<<"$network_names"; then
      echo "orphaned OpenSearch smoke network remains" >&2
      status=1
    fi
    if grep -q 'ether-net-smokeapi' <<<"$network_names"; then
      echo "orphaned API Gateway/Lambda smoke network remains" >&2
      status=1
    fi
    if grep -q '^ether-net-' <<<"$network_names"; then
      echo "orphaned ether-net networks remain" >&2
      status=1
    fi
    if [ -n "$(docker ps -aq --filter label=ether.managed=true 2>/dev/null || true)" ]; then
      echo "orphaned ether.managed=true containers remain" >&2
      status=1
    fi
    if [ -n "$(docker ps -aq --filter label=ministack.instance 2>/dev/null || true)" ]; then
      echo "orphaned ministack.instance containers remain" >&2
      status=1
    fi
    if [ -n "$(docker network ls -q --filter label=ether.sandbox 2>/dev/null || true)" ]; then
      echo "orphaned ether.sandbox networks remain" >&2
      status=1
    fi
    if [ -n "$(docker network ls -q --filter label=ministack.instance 2>/dev/null || true)" ]; then
      echo "orphaned ministack.instance networks remain" >&2
      status=1
    fi
    local volume_names=""
    volume_names="$(docker volume ls --format '{{.Name}}' 2>/dev/null || true)"
    if grep -q '^ministack-' <<<"$volume_names"; then
      echo "orphaned ministack volumes remain" >&2
      status=1
    fi
    if [ -n "$(docker volume ls -q --filter label=ether.sandbox 2>/dev/null || true)" ]; then
      echo "orphaned ether.sandbox volumes remain" >&2
      status=1
    fi
    if [ -n "$(docker volume ls -q --filter label=ministack.instance 2>/dev/null || true)" ]; then
      echo "orphaned ministack.instance volumes remain" >&2
      status=1
    fi
    if [ -f "$VOLUMES_BEFORE" ]; then
      local new_volumes=""
      new_volumes="$(docker volume ls -q 2>/dev/null | sort | comm -13 "$VOLUMES_BEFORE" - || true)"
      if [ -n "$new_volumes" ]; then
        echo "orphaned container smoke volumes remain: $new_volumes" >&2
        status=1
      fi
    fi
  fi
  rm -f "$VOLUMES_BEFORE"
  echo "unrelated user containers, networks, and volumes are preserved by scoped cleanup" >&2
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
    else
      echo "no output captured in $output_file" >&2
    fi
    return "$exit_status"
  fi
}

cd "$SANDBOX"
unset DOCKER_HOST

echo "==> init"
run_capture init init.json "$BIN" init --json
python3 - init.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "init", resp
assert resp["data"]["manifest"] == ".ether.toml", resp["data"]
PY
python3 - .ether.toml <<'PY'
import re
import sys

path = sys.argv[1]
text = open(path, encoding="utf-8").read()
assert "[sandbox]" in text and 'name = "ether"' in text, text
lines = text.splitlines(keepends=True)
in_sandbox = False
rewritten = False
for index, line in enumerate(lines):
    stripped = line.strip()
    if stripped.startswith("[") and stripped.endswith("]"):
        in_sandbox = stripped == "[sandbox]"
        continue
    if in_sandbox and not rewritten and re.match(r'^name\s*=\s*"ether"\s*$', stripped):
        newline = "\n" if line.endswith("\n") else ""
        lines[index] = 'name = "default"' + newline
        rewritten = True
assert rewritten, "generated manifest did not contain [sandbox].name = \"ether\""
open(path, "w", encoding="utf-8").write("".join(lines))
PY

echo "==> doctor"
run_capture doctor doctor.json "$BIN" doctor --json
python3 - doctor.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "doctor", resp
assert resp["data"]["status"] in {"ok", "degraded"}, resp["data"]
assert resp["data"]["engine"] in {
    "docker",
    "podman",
    "podman-machine",
    "orbstack",
    "colima",
}, resp["data"]
PY

echo "==> up"
run_capture up up.json timeout 180 "$BIN" up --json
python3 - doctor.json up.json <<'PY'
import json, sys

doctor = json.load(open(sys.argv[1], encoding="utf-8"))
resp = json.load(open(sys.argv[2], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "up", resp
assert resp["sandbox_id"] == "default", resp
assert resp["data"]["status"] == "RUNNING", resp["data"]
assert resp["data"]["manifest_source"] == "file", resp["data"]
assert resp["data"]["env"]["AWS_ENDPOINT_URL"].startswith("http://localhost:"), resp["data"]
for key in [
    "AWS_ENDPOINT_URL",
    "AWS_DEFAULT_REGION",
    "AWS_REGION",
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "ETHER_SANDBOX_ID",
]:
    assert key in resp["data"]["env"], key
assert resp["data"]["env"]["ETHER_SANDBOX_ID"] == "default", resp["data"]["env"]
assert resp["data"]["image"] == "ministackorg/ministack:latest", resp["data"]
nested = resp["data"]["nested"]
assert nested["enabled"] is True, nested
assert nested["runtime_socket"] == doctor["data"]["socket_path"], nested
assert nested["full_image"] is False, nested
assert nested["docker_network"] == "ether-net-default", nested
assert nested["ministack_hostname"] == "default", nested
assert nested["services"] == "s3,dynamodb,sqs,eventbridge,lambda", nested
assert nested["rds_base_port"] == 15432, nested
assert nested["elasticache_base_port"] == 16379, nested
assert nested["opensearch_base_port"] == 14571, nested
assert nested["opensearch_dataplane"] is False, nested
assert nested["opensearch_dashboards"] is False, nested
assert nested["lambda_executor"] == "local", nested
assert nested["lambda_strict"] is False, nested
assert nested["elasticache_cluster_mode_real"] is False, nested
assert nested["ministack_rds_public_endpoint"] is False, nested
assert resp["data"]["warnings"] == [], resp["data"]["warnings"]
PY

ENGINE_SOCKET="$(python3 - doctor.json <<'PY'
import json, sys

print(json.load(open(sys.argv[1], encoding="utf-8"))["data"]["socket_path"] or "")
PY
)"
if [ -n "$ENGINE_SOCKET" ] && [ "$ENGINE_SOCKET" != "/var/run/docker.sock" ] && [ -S "$ENGINE_SOCKET" ]; then
  export DOCKER_HOST="unix://$ENGINE_SOCKET"
fi

echo "==> nested socket mount and env"
docker inspect ether-sandbox-default-ministack > inspect.json
python3 - doctor.json inspect.json <<'PY'
import json, sys

doctor = json.load(open(sys.argv[1], encoding="utf-8"))
container = json.load(open(sys.argv[2], encoding="utf-8"))[0]
mounts = [
    mount
    for mount in container["Mounts"]
    if mount["Destination"] == "/var/run/docker.sock"
]
assert len(mounts) == 1, container["Mounts"]
expected_source = doctor["data"]["socket_path"] or "/var/run/docker.sock"
assert mounts[0]["Source"] == expected_source, mounts
env = set(container["Config"]["Env"])
for expected in [
    "DOCKER_HOST=unix:///var/run/docker.sock",
    "DOCKER_NETWORK=ether-net-default",
    "MINISTACK_HOSTNAME=default",
    "SERVICES=s3,dynamodb,sqs,eventbridge,lambda",
    "RDS_BASE_PORT=15432",
    "ELASTICACHE_BASE_PORT=16379",
    "OPENSEARCH_BASE_PORT=14571",
    "OPENSEARCH_DATAPLANE=0",
    "OPENSEARCH_DASHBOARDS=0",
    "LAMBDA_EXECUTOR=local",
    "LAMBDA_STRICT=0",
    "ELASTICACHE_CLUSTER_MODE_REAL=0",
    "MINISTACK_RDS_PUBLIC_ENDPOINT=0",
]:
    assert expected in env, (expected, sorted(env))
PY

echo "==> nested docker daemon reachability"
docker exec -i ether-sandbox-default-ministack python3 - <<'PY'
import socket

sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
sock.settimeout(5)
sock.connect("/var/run/docker.sock")
sock.sendall(b"GET /_ping HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
data = b""
while True:
    chunk = sock.recv(4096)
    if not chunk:
        break
    data += chunk
assert data.startswith(b"HTTP/1.1 200"), data[:200]
PY

echo "==> s3 round trip"
run_capture s3 s3.txt python3 "$REPO_ROOT/scripts/s3-smoke.py" up.json "ether-e2e-bucket" "e2e/object.txt" "ether-e2e-payload"

echo "==> status"
run_capture status status.json "$BIN" status --json
python3 - status.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "status", resp
assert resp["data"]["status"] == "RUNNING", resp["data"]
assert resp["data"]["sandbox_id"] == "default", resp["data"]
PY

echo "==> down"
run_capture down down.json "$BIN" down --json
python3 - down.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "down", resp
assert resp["data"]["status"] == "STOPPED", resp["data"]
assert resp["data"]["sandbox_id"] == "default", resp["data"]
PY

echo "==> prune"
run_capture prune prune.json "$BIN" prune --all --json
python3 - prune.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "prune", resp
assert "default" in resp["data"]["removed_sandboxes"], resp["data"]
PY

python3 - "$SANDBOX/.ether/sandboxes/default.events.jsonl" "$SANDBOX/.ether/sandboxes/default.json" <<'PY'
import json
import re
import sys

events_path, checkpoint_path = sys.argv[1], sys.argv[2]
lines = open(events_path, encoding="utf-8").read().splitlines()
expected_kinds = [
    "SANDBOX_INITIALIZED",
    "IMAGE_VERIFIED",
    "CONTAINER_STARTED",
    "HEALTHCHECK_PASSED",
    "SEED_COMPLETED",
    "SANDBOX_STOPPED",
    "SANDBOX_PRUNED",
]
assert len(lines) == len(expected_kinds), lines
events = [json.loads(line) for line in lines]
assert [event["kind"] for event in events] == expected_kinds, events
for event in events:
    assert list(event.keys()) == [
        "schema_version",
        "sandbox_id",
        "kind",
        "timestamp",
        "duration_ms",
        "detail",
    ], list(event.keys())
    assert event["schema_version"] == 1, event
    assert event["sandbox_id"] == "default", event
    assert re.match(
        r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$", event["timestamp"]
    ), event
import os

assert not os.path.exists(checkpoint_path), checkpoint_path
PY


echo "==> postgres RDS provision, query, status, down, and prune"
PG_SANDBOX="$(mktemp -d)"
cd "$PG_SANDBOX"
cat > .ether.toml <<'TOML'
[sandbox]
name = "default"
startup_timeout_ms = 60000

[cloud.ministack]
port = 4566
rds_base_port = 15532

[services.postgres]
enabled = true
TOML
run_capture pg-up up.json timeout 180 "$BIN" up --json
python3 - up.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "up", resp
data = resp["data"]
postgres = data["services"]["postgres"]
assert postgres["engine"] == "postgres", postgres
assert postgres["engine_version"] == "16", postgres
assert postgres["instance_class"] == "db.t3.micro", postgres
assert postgres["allocated_storage"] == 20, postgres
assert postgres["instance_identifier"] == "ether-default-postgres", postgres
assert postgres["host"] == "127.0.0.1", postgres
assert postgres["port"] == 15532, postgres
assert postgres["database"] == "ether", postgres
assert postgres["user"] == "ether", postgres
assert postgres["password"] == "ether-local", postgres
assert postgres["local_dummy_credentials"] is True, postgres
assert postgres["status"] == "available", postgres
assert postgres["available"] is True, postgres
assert postgres["extensions"] == [], postgres
assert postgres["init_sql_applied"] is False, postgres
env = data["env"]
assert env["DATABASE_URL"] == "postgres://ether:ether-local@127.0.0.1:15532/ether", env
for key, expected in [
    ("PGHOST", "127.0.0.1"),
    ("PGPORT", "15532"),
    ("PGUSER", "ether"),
    ("PGPASSWORD", "ether-local"),
    ("PGDATABASE", "ether"),
]:
    assert env[key] == expected, env
keys = list(env.keys())
expected_tail = [
    "DATABASE_URL",
    "PGHOST",
    "PGPORT",
    "PGUSER",
    "PGPASSWORD",
    "PGDATABASE",
]
assert keys[-len(expected_tail):] == expected_tail, keys
PY
python3 - "$PG_SANDBOX/.ether/sandboxes/default.json" <<'PY'
import json, sys

checkpoint = json.load(open(sys.argv[1], encoding="utf-8"))
database = checkpoint["database"]
assert database["instance_identifier"] == "ether-default-postgres", database
assert database["port"] == 15532, database
assert database["status"] == "available", database
PY
docker inspect ether-sandbox-default-ministack > inspect-pg.json
python3 - inspect-pg.json <<'PY'
import json, sys

container = json.load(open(sys.argv[1], encoding="utf-8"))[0]
env = set(container["Config"]["Env"])
assert "RDS_BASE_PORT=15532" in env, sorted(env)
assert "DOCKER_NETWORK=ether-net-default" in env, sorted(env)
PY
run_capture pg-query query.out python3 "$REPO_ROOT/scripts/pg-smoke.py" \
  --host 127.0.0.1 --port 15532 --database ether --user ether \
  --password ether-local --query "SELECT 1"
grep -q '1' query.out
run_capture pg-status status.json "$BIN" status --json
python3 - status.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "status", resp
database = resp["data"]["database"]
assert database["engine"] == "postgres", database
assert database["instance_identifier"] == "ether-default-postgres", database
assert database["port"] == 15532, database
assert database["status"] == "available", database
assert database["available"] is True, database
PY
run_capture pg-down down.json "$BIN" down --json
python3 - down.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "down", resp
assert resp["data"]["status"] == "STOPPED", resp["data"]
assert resp["data"]["rds_instance"] == "ether-default-postgres", resp["data"]
PY
run_capture pg-prune prune.json "$BIN" prune --all --json
python3 - prune.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "prune", resp
assert "default" in resp["data"]["removed_sandboxes"], resp["data"]
assert "ether-default-postgres" in resp["data"]["removed_rds_instances"], resp["data"]
PY
if docker ps -a --format '{{.Names}}' | grep -Eq 'ether-sandbox-default|ether-default-postgres'; then
  echo "orphaned postgres smoke container remains" >&2
  exit 1
fi
if docker network ls --format '{{.Name}}' | grep -Eq '^ether-net-default$'; then
  echo "orphaned postgres smoke network remains" >&2
  exit 1
fi
python3 - <<'PY'
import socket
import time

last_error = None
for _ in range(20):
    sock = socket.socket()
    sock.settimeout(1)
    try:
        sock.connect(("127.0.0.1", 15532))
    except OSError as error:
        last_error = error
        break
    finally:
        sock.close()
    time.sleep(0.5)
else:
    raise AssertionError("RDS host port 15532 is still accepting connections")
assert last_error is not None
PY

if [ "${ETHER_SMOKE_FULL_IMAGE:-0}" = "1" ]; then
  echo "==> full-image pgvector extension and init_sql seeding"
  PGVECTOR_SANDBOX="$(mktemp -d)"
  cd "$PGVECTOR_SANDBOX"
  cat > .ether.toml <<'TOML'
[sandbox]
name = "defaultpg"
startup_timeout_ms = 120000

[cloud.ministack]
port = 4566
full_image = true
rds_base_port = 15533

[services.postgres]
enabled = true
extensions = ["vector"]
init_sql = "CREATE TABLE IF NOT EXISTS ether_smoke(id int); INSERT INTO ether_smoke VALUES (1);"
TOML
  run_capture pgvector-up up.json timeout 300 "$BIN" up --json
  python3 - up.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "up", resp
postgres = resp["data"]["services"]["postgres"]
assert postgres["instance_identifier"] == "ether-defaultpg-postgres", postgres
assert postgres["port"] == 15533, postgres
assert postgres["extensions"] == ["vector"], postgres
assert postgres["init_sql_applied"] is True, postgres
PY
  run_capture pgvector-ext vector.out python3 "$REPO_ROOT/scripts/pg-smoke.py" \
    --host 127.0.0.1 --port 15533 --database ether --user ether \
    --password ether-local --query "SELECT extversion FROM pg_extension WHERE extname='vector'"
  test -s vector.out
  run_capture pgvector-table table.out python3 "$REPO_ROOT/scripts/pg-smoke.py" \
    --host 127.0.0.1 --port 15533 --database ether --user ether \
    --password ether-local --query "SELECT count(*) FROM ether_smoke"
  grep -q '1' table.out
  run_capture pgvector-down down.json "$BIN" down --json
  run_capture pgvector-prune prune.json "$BIN" prune --all --json
  python3 - prune.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "prune", resp
assert "ether-defaultpg-postgres" in resp["data"]["removed_rds_instances"], resp["data"]
PY
  if docker ps -a --format '{{.Names}}' | grep -Eq 'ether-sandbox-defaultpg|ether-defaultpg-postgres'; then
    echo "orphaned pgvector smoke container remains" >&2
    exit 1
  fi
  if docker network ls --format '{{.Name}}' | grep -Eq '^ether-net-defaultpg$'; then
    echo "orphaned pgvector smoke network remains" >&2
    exit 1
  fi
fi

echo "==> ElastiCache Redis and Memcached provision, smoke, status, down, and prune"
CACHE_SANDBOX="$(mktemp -d)"
cd "$CACHE_SANDBOX"
cat > .ether.toml <<'TOML'
[sandbox]
name = "defaultcache"
startup_timeout_ms = 60000

[cloud.ministack]
port = 4566
elasticache_base_port = 16539

[services.redis]
enabled = true

[services.memcached]
enabled = true
TOML
run_capture cache-up up.json timeout 180 "$BIN" up --json
python3 - up.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "up", resp
data = resp["data"]
assert data["status"] == "RUNNING", data
redis = data["services"]["redis"]
memcached = data["services"]["memcached"]
assert redis["engine"] == "redis", redis
assert redis["instance_identifier"] == "ether-defaultcache-redis", redis
assert redis["host"] == "127.0.0.1" and redis["port"] == 16539, redis
assert redis["cluster_mode"] is False and redis["cluster_endpoints"] == [], redis
assert redis["status"] == "available" and redis["available"] is True, redis
assert memcached["engine"] == "memcached", memcached
assert memcached["instance_identifier"] == "ether-defaultcache-memcached", memcached
assert memcached["host"] == "127.0.0.1" and memcached["port"] == 16540, memcached
assert memcached["endpoints"] == ["127.0.0.1:16540"], memcached
assert memcached["status"] == "available" and memcached["available"] is True, memcached
env = data["env"]
assert env["REDIS_URL"] == "redis://127.0.0.1:16539/0", env
assert env["REDIS_HOST"] == "127.0.0.1" and env["REDIS_PORT"] == "16539", env
assert env["MEMCACHED_SERVERS"] == "127.0.0.1:16540", env
assert env["MEMCACHED_HOST"] == "127.0.0.1" and env["MEMCACHED_PORT"] == "16540", env
keys = list(env.keys())
expected_tail = [
    "REDIS_URL", "REDIS_HOST", "REDIS_PORT",
    "MEMCACHED_SERVERS", "MEMCACHED_HOST", "MEMCACHED_PORT",
]
assert keys[-len(expected_tail):] == expected_tail, keys
PY
python3 - "$CACHE_SANDBOX/.ether/sandboxes/defaultcache.json" <<'PY'
import json, sys

checkpoint = json.load(open(sys.argv[1], encoding="utf-8"))
assert checkpoint["redis"]["instance_identifier"] == "ether-defaultcache-redis", checkpoint
assert checkpoint["memcached"]["instance_identifier"] == "ether-defaultcache-memcached", checkpoint
PY
docker inspect ether-sandbox-defaultcache-ministack > inspect-cache.json
python3 - inspect-cache.json <<'PY'
import json, sys

container = json.load(open(sys.argv[1], encoding="utf-8"))[0]
env = set(container["Config"]["Env"])
for expected in [
    "DOCKER_NETWORK=ether-net-defaultcache",
    "ELASTICACHE_BASE_PORT=16539",
    "ELASTICACHE_CLUSTER_MODE_REAL=0",
]:
    assert expected in env, (expected, sorted(env))
assert any(item.startswith("SERVICES=") and "elasticache" in item for item in env), sorted(env)
PY
run_capture cache-redis redis.out python3 "$REPO_ROOT/scripts/redis-smoke.py" \
  --host 127.0.0.1 --port 16539 --key ether:smoke --value ok
grep -q '^ok$' redis.out
run_capture cache-memcached memcached.out python3 "$REPO_ROOT/scripts/memcached-smoke.py" \
  --host 127.0.0.1 --port 16540 --key ether:smoke --value ok
grep -q '^ok$' memcached.out
run_capture cache-status status.json "$BIN" status --json
python3 - status.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "status", resp
assert resp["data"]["redis"]["instance_identifier"] == "ether-defaultcache-redis", resp["data"]
assert resp["data"]["redis"]["status"] == "available", resp["data"]
assert resp["data"]["memcached"]["instance_identifier"] == "ether-defaultcache-memcached", resp["data"]
assert resp["data"]["memcached"]["status"] == "available", resp["data"]
PY
run_capture cache-down down.json "$BIN" down --json
python3 - down.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "down", resp
assert resp["data"]["status"] == "STOPPED", resp["data"]
assert resp["data"]["redis_instance"] == "ether-defaultcache-redis", resp["data"]
assert resp["data"]["memcached_instance"] == "ether-defaultcache-memcached", resp["data"]
PY
run_capture cache-prune prune.json "$BIN" prune --all --json
python3 - prune.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "prune", resp
assert "defaultcache" in resp["data"]["removed_sandboxes"], resp["data"]
removed = set(resp["data"]["removed_cache_instances"])
assert {"ether-defaultcache-redis", "ether-defaultcache-memcached"} <= removed, resp["data"]
PY
if docker ps -a --format '{{.Names}}' | grep -Eq 'ether-sandbox-defaultcache|ministack-elasticache.*defaultcache|ether-defaultcache-(redis|memcached)'; then
  echo "orphaned cache smoke container remains" >&2
  exit 1
fi
if docker network ls --format '{{.Name}}' | grep -Eq '^ether-net-defaultcache$'; then
  echo "orphaned cache smoke network remains" >&2
  exit 1
fi
python3 - <<'PY'
import socket
import time

for port in (16539, 16540):
    for _ in range(20):
        sock = socket.socket()
        sock.settimeout(1)
        try:
            sock.connect(("127.0.0.1", port))
        except OSError:
            break
        finally:
            sock.close()
        time.sleep(0.5)
    else:
        raise AssertionError(f"cache host port {port} is still accepting connections")
PY

echo "==> messaging secrets, SQS, SNS fanout, EventBridge provision and cleanup"
MESSAGING_SANDBOX="$(mktemp -d)"
cd "$MESSAGING_SANDBOX"
export ETHER_SMOKE_MESSAGING_ENV_SECRET="env-messaging-smoke-secret"
export ETHER_SMOKE_MESSAGING_CUSTOM_SECRET="custom-messaging-smoke-secret"
cat > .ether.toml <<'TOML'
[sandbox]
name = "defaultmsg"
startup_timeout_ms = 120000

[cloud.ministack]
port = 4566
services = ["s3", "dynamodb"]

[[secrets]]
name = "ether/smoke/dummy"
description = "local dummy secret"
value = "ether-local"

[[secrets]]
name = "ether/smoke/custom"
description = "custom redacted secret"
value = "custom-messaging-smoke-secret"

[[secrets]]
name = "ether/smoke/from-env"
value_env = "ETHER_SMOKE_MESSAGING_ENV_SECRET"

[[queues]]
name = "ether-smoke-dlq"

[[queues]]
name = "ether-smoke-queue"
visibility_timeout_seconds = 45
dead_letter_queue = "ether-smoke-dlq"
max_receive_count = 3

[[queues]]
name = "ether-smoke-fifo.fifo"
fifo = true
content_based_deduplication = true

[[queues]]
name = "ether-smoke-fanout"

[[queues]]
name = "ether-smoke-events"

[[topics]]
name = "ether-smoke-topic"

[[subscriptions]]
topic = "ether-smoke-topic"
queue = "ether-smoke-queue"
raw_message_delivery = true

[[subscriptions]]
topic = "ether-smoke-topic"
queue = "ether-smoke-fanout"
raw_message_delivery = true

[[event_buses]]
name = "ether-smoke-bus"

[[event_rules]]
bus = "ether-smoke-bus"
name = "ether-smoke-rule"
event_pattern = '{"source":["ether.smoke"]}'

[[event_targets]]
bus = "ether-smoke-bus"
rule = "ether-smoke-rule"
id = "ether-smoke-target"
queue = "ether-smoke-events"
TOML
run_capture messaging-up up.json timeout 180 "$BIN" up --json
python3 - up.json <<'PY'
import json, sys

raw = open(sys.argv[1], encoding="utf-8").read()
assert "custom-messaging-smoke-secret" not in raw, raw
assert "env-messaging-smoke-secret" not in raw, raw
resp = json.loads(raw)
assert resp["ok"] is True and resp["command"] == "up", resp
data = resp["data"]
assert "ether-local" in raw, data
resources = data["resources"]
assert list(resources.keys()) == [
    "secrets", "queues", "topics", "subscriptions",
    "event_buses", "event_rules", "event_targets",
], list(resources.keys())
assert [entry["name"] for entry in resources["secrets"]] == [
    "ether/smoke/custom", "ether/smoke/dummy", "ether/smoke/from-env"
], resources["secrets"]
assert [entry["name"] for entry in resources["queues"]][0] == "ether-smoke-dlq", resources["queues"]
for key in ("secrets", "queues", "topics", "subscriptions", "event_buses", "event_rules", "event_targets"):
    assert all(entry["status"] == "available" for entry in resources[key]), (key, resources[key])
env = data["env"]
assert env["ETHER_SECRET_ETHER_SMOKE_DUMMY"] == "ether-local", env
assert env["ETHER_SECRET_ETHER_SMOKE_CUSTOM"] == "<redacted>", env
assert env["ETHER_SECRET_ETHER_SMOKE_FROM_ENV"] == "<redacted>", env
assert env["ETHER_SECRET_ETHER_SMOKE_DUMMY_ARN"].startswith("arn:aws:secretsmanager:"), env
assert env["ETHER_QUEUE_ETHER_SMOKE_QUEUE_URL"].startswith("http://"), env
assert env["ETHER_QUEUE_ETHER_SMOKE_QUEUE_ARN"].startswith("arn:aws:sqs:"), env
assert env["ETHER_TOPIC_ETHER_SMOKE_TOPIC_ARN"].startswith("arn:aws:sns:"), env
assert env["ETHER_EVENT_BUS_ETHER_SMOKE_BUS"] == "ether-smoke-bus", env
PY
if grep -q "custom-messaging-smoke-secret\|env-messaging-smoke-secret" \
  .ether/sandboxes/defaultmsg.json .ether/sandboxes/defaultmsg.events.jsonl up.json; then
  echo "custom messaging secret leaked into checkpoint, events, or up JSON" >&2
  exit 1
fi
docker inspect ether-sandbox-defaultmsg-ministack > inspect-msg.json
python3 - inspect-msg.json <<'PY'
import json, sys

container = json.load(open(sys.argv[1], encoding="utf-8"))[0]
env = set(container["Config"]["Env"])
services = [item for item in env if item.startswith("SERVICES=")]
assert services, sorted(env)
names = services[0].split("=", 1)[1].split(",")
for required in ("sqs", "sns", "secretsmanager", "eventbridge"):
    assert required in names, names
PY
run_capture messaging-scripts messaging.out python3 "$REPO_ROOT/scripts/messaging-smoke.py" \
  --up up.json \
  --expect-secret ether/smoke/dummy=ether-local \
  --expect-secret ether/smoke/custom=custom-messaging-smoke-secret \
  --expect-secret ether/smoke/from-env=env-messaging-smoke-secret \
  --sqs-queue ether-smoke-queue \
  --sqs-queue ether-smoke-dlq \
  --sqs-queue ether-smoke-fanout \
  --sqs-queue ether-smoke-events \
  --fifo-queue ether-smoke-fifo.fifo \
  --fanout-topic ether-smoke-topic \
  --event-bus ether-smoke-bus \
  --event-rule ether-smoke-rule \
  --event-queue ether-smoke-events \
  --event-source ether.smoke \
  --event-detail-type EtherSmoke \
  --event-detail '{"ping":1}'
run_capture messaging-status status.json "$BIN" status --json
python3 - status.json <<'PY'
import json, sys

raw = open(sys.argv[1], encoding="utf-8").read()
assert "custom-messaging-smoke-secret" not in raw, raw
assert "env-messaging-smoke-secret" not in raw, raw
resp = json.loads(raw)
assert resp["ok"] is True and resp["command"] == "status", resp
resources = resp["data"]["resources"]
assert len(resources["secrets"]) == 3, resources["secrets"]
assert all(item["status"] == "available" for item in resources["queues"]), resources["queues"]
PY
run_capture messaging-down down.json "$BIN" down --json
python3 - down.json <<'PY'
import json, sys

raw = open(sys.argv[1], encoding="utf-8").read()
assert "custom-messaging-smoke-secret" not in raw, raw
assert "env-messaging-smoke-secret" not in raw, raw
resp = json.loads(raw)
assert resp["ok"] is True and resp["command"] == "down", resp
assert resp["data"]["status"] == "STOPPED", resp["data"]
resources = resp["data"]["resources"]
for key in ("secrets", "queues", "topics", "subscriptions", "event_buses", "event_rules", "event_targets"):
    assert all(item["status"] == "deleted" for item in resources[key]), (key, resources[key])
PY
python3 - .ether/sandboxes/defaultmsg.events.jsonl <<'PY'
import json, sys

raw = open(sys.argv[1], encoding="utf-8").read()
assert "custom-messaging-smoke-secret" not in raw, raw
assert "env-messaging-smoke-secret" not in raw, raw
events = [json.loads(line) for line in raw.splitlines() if line.strip()]
kinds = [event["kind"] for event in events]
assert "RESOURCES_PROVISIONED" in kinds, kinds
assert "RESOURCES_CLEANED" in kinds, kinds
assert kinds.index("RESOURCES_PROVISIONED") < kinds.index("SEED_COMPLETED"), kinds
assert kinds.index("RESOURCES_CLEANED") < kinds.index("SANDBOX_STOPPED"), kinds
PY
run_capture messaging-prune prune.json "$BIN" prune --all --json
python3 - prune.json <<'PY'
import json, sys

raw = open(sys.argv[1], encoding="utf-8").read()
assert "custom-messaging-smoke-secret" not in raw, raw
assert "env-messaging-smoke-secret" not in raw, raw
resp = json.loads(raw)
assert resp["ok"] is True and resp["command"] == "prune", resp
assert "defaultmsg" in resp["data"]["removed_sandboxes"], resp["data"]
assert set(resp["data"]["removed_secrets"]) == {
    "ether/smoke/custom", "ether/smoke/dummy", "ether/smoke/from-env"
}, resp["data"]
assert "ether-smoke-queue" in resp["data"]["removed_queues"], resp["data"]
assert "ether-smoke-topic" in resp["data"]["removed_topics"], resp["data"]
assert "ether-smoke-topic->ether-smoke-queue" in resp["data"]["removed_subscriptions"], resp["data"]
assert "ether-smoke-bus" in resp["data"]["removed_event_buses"], resp["data"]
assert "ether-smoke-bus/ether-smoke-rule" in resp["data"]["removed_event_rules"], resp["data"]
assert "ether-smoke-bus/ether-smoke-rule/ether-smoke-target" in resp["data"]["removed_event_targets"], resp["data"]
PY
if docker ps -a --format '{{.Names}}' | grep -q 'ether-sandbox-defaultmsg-ministack'; then
  echo "orphaned messaging smoke container remains" >&2
  exit 1
fi
if docker network ls --format '{{.Name}}' | grep -q '^ether-net-defaultmsg$'; then
  echo "orphaned messaging smoke network remains" >&2
  exit 1
fi

echo "==> ECS cluster, task definitions, real task containers, status, down, and prune"
ECS_SANDBOX="$(mktemp -d)"
cd "$ECS_SANDBOX"
unset DOCKER_HOST
export ETHER_CONTAINER_SOCKET=/var/run/docker.sock

cat > .ether.toml <<'TOML'
[sandbox]
name = "smokeecs"
startup_timeout_ms = 120000

[cloud.ministack]
port = 4566
services = ["s3", "dynamodb"]

[services.ecs]
cluster_name = "ether-smokeecs"
subnets = ["subnet-smokeecs"]
security_groups = ["sg-smokeecs"]

[[services.ecs.task_definitions]]
family = "web"
launch = "service"
desired_count = 1
network_mode = "bridge"

[[services.ecs.task_definitions.containers]]
name = "web"
image = "redis:7-alpine"
command = ["redis-server", "--port", "18080", "--save", ""]
ports = [18080]
essential = true
env = { ETHER_ECS_SMOKE = "ok" }
health_check = { command = ["CMD-SHELL", "redis-cli -p 18080 ping || exit 1"], interval_seconds = 5, timeout_seconds = 3, retries = 3, start_period_seconds = 0 }

[[services.ecs.task_definitions]]
family = "worker"
launch = "run"
desired_count = 1
network_mode = "bridge"

[[services.ecs.task_definitions.containers]]
name = "worker"
image = "redis:7-alpine"
command = ["redis-server", "--port", "18081", "--save", ""]
ports = [18081]
essential = true
TOML

run_capture ecs-up up.json timeout 240 "$BIN" up --json
python3 - up.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "up", resp
data = resp["data"]
ecs = data["ecs"]
assert ecs["cluster"]["name"] == "ether-smokeecs", ecs
assert ecs["cluster"]["status"] == "available" and ecs["cluster"]["available"] is True, ecs["cluster"]
assert [td["family"] for td in ecs["task_definitions"]] == ["web", "worker"], ecs["task_definitions"]
assert [svc["family"] for svc in ecs["services"]] == ["web"], ecs["services"]
assert [task["family"] for task in ecs["tasks"]] == ["web", "worker"], ecs["tasks"]
assert all(task["last_status"] == "RUNNING" and task["status"] == "available" for task in ecs["tasks"]), ecs["tasks"]
env = data["env"]
assert env["ECS_CLUSTER"] == "ether-smokeecs", env
assert env["ECS_CLUSTER_ARN"] == ecs["cluster"]["arn"], env
assert env["ECS_TASK_DEFINITION_WEB"] == ecs["task_definitions"][0]["arn"], env
assert env["ECS_SERVICE_WEB"] == "web" and env["ECS_SERVICE_WEB_ARN"] == ecs["services"][0]["arn"], env
assert env["ECS_TASK_WEB_ARN"] == ecs["tasks"][0]["arn"], env
assert env["ECS_SERVICE_URL_WEB"] == "http://127.0.0.1:18080", env
assert env["ECS_TASK_DEFINITION_WORKER"] == ecs["task_definitions"][1]["arn"], env
assert env["ECS_TASK_WORKER_ARN"] == ecs["tasks"][1]["arn"], env
assert env["ECS_TASK_URL_WORKER"] == "http://127.0.0.1:18081", env
PY
python3 - .ether/sandboxes/smokeecs.json <<'PY'
import json, sys

checkpoint = json.load(open(sys.argv[1], encoding="utf-8"))
assert checkpoint["ecs"]["cluster"]["name"] == "ether-smokeecs", checkpoint["ecs"]
assert [svc["name"] for svc in checkpoint["ecs"]["services"]] == ["web"], checkpoint["ecs"]
assert len(checkpoint["ecs"]["tasks"]) == 2, checkpoint["ecs"]
PY
docker inspect ether-sandbox-smokeecs-ministack > inspect-mini.json
python3 - inspect-mini.json <<'PY'
import json, sys

container = json.load(open(sys.argv[1], encoding="utf-8"))[0]
env = set(container["Config"]["Env"])
assert "DOCKER_NETWORK=ether-net-smokeecs" in env, sorted(env)
services = [item for item in env if item.startswith("SERVICES=")]
assert services and "ecs" in services[0].split("=", 1)[1].split(","), sorted(env)
PY
WEB_TASK_ARN="$(python3 - <<'PY'
import json
print(json.load(open("up.json"))["data"]["ecs"]["tasks"][0]["arn"])
PY
)"
WEB_CONTAINER_ID="$(docker ps -q --filter "label=com.amazonaws.ecs.task-arn=$WEB_TASK_ARN" | head -1)"
test -n "$WEB_CONTAINER_ID"
docker inspect "$WEB_CONTAINER_ID" > inspect-web.json
python3 - inspect-web.json up.json <<'PY'
import json, sys

container = json.load(open(sys.argv[1], encoding="utf-8"))[0]
cluster_arn = json.load(open(sys.argv[2]))["data"]["ecs"]["cluster"]["arn"]
labels = container["Config"]["Labels"]
assert labels.get("com.amazonaws.ecs.cluster") == cluster_arn, labels
assert labels.get("com.amazonaws.ecs.task-definition-family") == "web", labels
assert labels.get("com.amazonaws.ecs.task-arn", "").startswith("arn:aws:ecs:"), labels
assert labels.get("ministack") == "ecs" and labels.get("ministack.instance") == "smokeecs:4566", labels
networks = container["NetworkSettings"]["Networks"]
assert "ether-net-smokeecs" in networks and networks["ether-net-smokeecs"].get("IPAddress"), networks
PY
docker exec "$WEB_CONTAINER_ID" sh -c 'wget -q -O - "$AWS_ENDPOINT_URL/_ministack/health"' > task-health.json
grep -q '"ecs"' task-health.json
run_capture ecs-web-redis web-redis.out python3 "$REPO_ROOT/scripts/redis-smoke.py" \
  --host 127.0.0.1 --port 18080 --key ether:ecs:web --value ok
grep -q '^ok$' web-redis.out
run_capture ecs-worker-redis worker-redis.out python3 "$REPO_ROOT/scripts/redis-smoke.py" \
  --host 127.0.0.1 --port 18081 --key ether:ecs:worker --value ok
grep -q '^ok$' worker-redis.out
run_capture ecs-status status.json "$BIN" status --json
python3 - status.json up.json <<'PY'
import json, sys

status = json.load(open(sys.argv[1], encoding="utf-8"))
up = json.load(open(sys.argv[2], encoding="utf-8"))
assert status["ok"] is True and status["data"]["status"] == "RUNNING", status
assert status["data"]["ecs"] == up["data"]["ecs"], status["data"]["ecs"]
PY
run_capture ecs-down down.json "$BIN" down --json
python3 - down.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "down", resp
assert resp["data"]["status"] == "STOPPED", resp["data"]
ecs = resp["data"]["ecs"]
assert ecs["cluster"]["status"] == "deleted", ecs["cluster"]
assert all(td["status"] == "deleted" for td in ecs["task_definitions"]), ecs["task_definitions"]
assert all(svc["status"] == "deleted" for svc in ecs["services"]), ecs["services"]
assert all(task["status"] == "deleted" for task in ecs["tasks"]), ecs["tasks"]
PY
python3 - .ether/sandboxes/smokeecs.events.jsonl <<'PY'
import json, sys

events = [json.loads(line) for line in open(sys.argv[1], encoding="utf-8") if line.strip()]
kinds = [event["kind"] for event in events]
assert "ECS_PROVISIONED" in kinds and "ECS_CLEANED" in kinds, kinds
assert kinds.index("ECS_PROVISIONED") < kinds.index("SEED_COMPLETED"), kinds
assert kinds.index("ECS_CLEANED") < kinds.index("SANDBOX_STOPPED"), kinds
PY
if [ "$(docker ps -aq --filter label=ministack.instance=smokeecs:4566 | wc -l)" -ne 0 ]; then
  echo "orphaned ecs smoke container remains" >&2
  exit 1
fi
if docker ps -a --format '{{.Names}}' | grep -q '^ministack-ecs-'; then
  echo "orphaned ecs smoke container remains" >&2
  exit 1
fi
if docker ps -a --format '{{.Names}}' | grep -q '^ether-sandbox-smokeecs-ministack$'; then
  echo "orphaned ECS smoke MiniStack container remains" >&2
  exit 1
fi
if docker network ls --format '{{.Name}}' | grep -q '^ether-net-smokeecs$'; then
  echo "orphaned ecs smoke network remains" >&2
  exit 1
fi
run_capture ecs-prune prune.json "$BIN" prune --all --json
python3 - prune.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "prune", resp
data = resp["data"]
assert "smokeecs" in data["removed_sandboxes"], data
assert "ether-smokeecs" in data["removed_ecs_clusters"], data
assert "ether-smokeecs/web" in data["removed_ecs_services"], data
assert len(data["removed_ecs_tasks"]) == 2, data
assert len(data["removed_ecs_task_definitions"]) == 2, data
PY

echo "==> OpenSearch real dataplane with Dashboards, _cluster/health and index/search smoke, down, and prune"
OPENSEARCH_SANDBOX="$(mktemp -d)"
cd "$OPENSEARCH_SANDBOX"
unset DOCKER_HOST
export ETHER_CONTAINER_SOCKET=/var/run/docker.sock
cat > .ether.toml <<'TOML'
[sandbox]
name = "smokeos"
startup_timeout_ms = 180000

[cloud.ministack]
port = 4566
services = ["s3"]
opensearch_base_port = 14772
opensearch_dashboards_base_port = 15802

[services.opensearch]
enabled = true
domain_name = "ether-smokeos-search"
dashboards = true
TOML
run_capture opensearch-up up.json timeout 300 "$BIN" up --json
python3 - up.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "up", resp
data = resp["data"]
opensearch = data["services"]["opensearch"]
assert opensearch["domain_name"] == "ether-smokeos-search", opensearch
assert opensearch["endpoint_url"] == "http://127.0.0.1:14772", opensearch
assert opensearch["dashboards_url"] == "http://127.0.0.1:15802", opensearch
assert opensearch["status"] == "available" and opensearch["available"] is True, opensearch
env = data["env"]
assert env["OPENSEARCH_ENDPOINT"] == "http://127.0.0.1:14772", env
assert env["OPENSEARCH_DASHBOARDS_URL"] == "http://127.0.0.1:15802", env
assert data["nested"]["opensearch_dataplane"] is True, data["nested"]
assert data["nested"]["opensearch_dashboards"] is True, data["nested"]
assert data["nested"]["opensearch_dashboards_base_port"] == 15802, data["nested"]
PY
docker inspect ether-sandbox-smokeos-ministack > inspect.json
python3 - inspect.json <<'PY'
import json, sys

container = json.load(open(sys.argv[1], encoding="utf-8"))[0]
env = set(container["Config"]["Env"])
for expected in [
    "SERVICES=s3,opensearch",
    "OPENSEARCH_BASE_PORT=14772",
    "OPENSEARCH_DASHBOARDS_BASE_PORT=15802",
    "OPENSEARCH_DATAPLANE=1",
    "OPENSEARCH_DASHBOARDS=1",
]:
    assert expected in env, (expected, sorted(env))
PY
run_capture opensearch-smoke opensearch-smoke.out python3 "$REPO_ROOT/scripts/opensearch-smoke.py" --endpoint "http://127.0.0.1:14772"
grep -q 'search hits' opensearch-smoke.out
run_capture opensearch-status status.json "$BIN" status --json
python3 - status.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True, resp
assert resp["data"]["opensearch"]["status"] == "available", resp["data"]
PY
run_capture opensearch-down down.json "$BIN" down --json
python3 - down.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "down", resp
assert resp["data"]["opensearch"]["status"] == "deleted", resp["data"]
PY
python3 - .ether/sandboxes/smokeos.events.jsonl <<'PY'
import json, sys

kinds = [json.loads(line)["kind"] for line in open(sys.argv[1], encoding="utf-8") if line.strip()]
assert "OPENSEARCH_PROVISIONED" in kinds and "OPENSEARCH_CLEANED" in kinds, kinds
assert kinds.index("OPENSEARCH_PROVISIONED") < kinds.index("SEED_COMPLETED"), kinds
assert kinds.index("OPENSEARCH_CLEANED") < kinds.index("SANDBOX_STOPPED"), kinds
PY
run_capture opensearch-prune prune.json "$BIN" prune --all --json
python3 - prune.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "prune", resp
assert "ether-smokeos-search" in resp["data"]["removed_opensearch_domains"], resp["data"]
PY
if docker ps -a --format '{{.Names}}' | grep -Eq 'ministack-opensearch|ether-sandbox-smokeos'; then
  echo "orphaned OpenSearch smoke container remains" >&2
  exit 1
fi
if docker network ls --format '{{.Name}}' | grep -q '^ether-net-smokeos$'; then
  echo "orphaned OpenSearch smoke network remains" >&2
  exit 1
fi

echo "==> Lambda Docker execution and API Gateway v2 Lambda proxy, down, and prune"
LAMBDA_SANDBOX="$(mktemp -d)"
cd "$LAMBDA_SANDBOX"
unset DOCKER_HOST
export ETHER_CONTAINER_SOCKET=/var/run/docker.sock
cat > .ether.toml <<'TOML'
[sandbox]
name = "smokeapi"
startup_timeout_ms = 240000

[cloud.ministack]
port = 4566
services = ["s3"]

[services.lambda]
strict = true

[[services.lambda.functions]]
name = "echo"
runtime = "python3.12"
handler = "index.handler"
inline_code = "import os\ndef handler(event, context):\n    return {'statusCode': 200, 'headers': {'content-type': 'text/plain'}, 'body': os.environ.get('ETHER_SMOKE', 'missing')}\n"
env = { ETHER_SMOKE = "docker-ok" }
warm = true

[services.api_gateway]
name = "ether-smoke-api"
stage_name = "dev"

[[services.api_gateway.routes]]
route_key = "GET /hello"
lambda = "echo"
TOML
run_capture lambda-up up.json timeout 360 "$BIN" up --json
python3 - up.json <<'PY'
import json, re, sys

raw = open(sys.argv[1], encoding="utf-8").read()
assert "docker-ok" not in raw, raw
resp = json.loads(raw)
assert resp["ok"] is True and resp["command"] == "up", resp
data = resp["data"]
lam = data["services"]["lambda"]["functions"][0]
assert lam["name"] == "echo" and lam["package_type"] == "Zip", lam
assert lam["status"] == "available" and lam["available"] is True, lam
assert lam["arn"].startswith("arn:aws:lambda:"), lam
api = data["services"]["api_gateway"]
assert api["stage_name"] == "dev" and api["status"] == "available", api
assert re.fullmatch(r"[0-9a-f]{8}", api["api_id"]), api
assert api["base_url"] == f"http://localhost:4566/_aws/execute-api/{api['api_id']}/dev", api
assert api["routes"][0]["route_key"] == "GET /hello", api["routes"]
assert api["routes"][0]["url"] == api["base_url"] + "/hello", api["routes"]
env = data["env"]
assert env["API_BASE_URL"] == api["base_url"], env
assert env["API_ID"] == api["api_id"] and env["API_STAGE"] == "dev", env
assert env["LAMBDA_ECHO_NAME"] == "echo" and env["LAMBDA_ECHO_ARN"] == lam["arn"], env
assert data["nested"]["lambda_executor"] == "docker", data["nested"]
assert data["nested"]["lambda_strict"] is True, data["nested"]
assert "OPENSEARCH_ENDPOINT" not in env, env
PY
docker inspect ether-sandbox-smokeapi-ministack > inspect.json
python3 - inspect.json <<'PY'
import json, sys

container = json.load(open(sys.argv[1], encoding="utf-8"))[0]
env = set(container["Config"]["Env"])
services = [item.split("=", 1)[1].split(",") for item in env if item.startswith("SERVICES=")][0]
assert "lambda" in services and "apigateway" in services, services
assert "LAMBDA_EXECUTOR=docker" in env, sorted(env)
assert "LAMBDA_STRICT=1" in env, sorted(env)
PY
run_capture lambda-apigw-smoke lambda-apigw-smoke.out python3 "$REPO_ROOT/scripts/lambda-apigw-smoke.py" \
  --up up.json --function echo --route /hello --expected-body docker-ok
if [ -z "$(docker ps -aq --filter label=ministack=lambda --filter label=ministack.instance=smokeapi:4566)" ]; then
  echo "expected Docker Lambda execution container was not observed" >&2
  exit 1
fi
run_capture lambda-status status.json "$BIN" status --json
python3 - status.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True, resp
assert resp["data"]["api_gateway"]["status"] == "available", resp["data"]
assert resp["data"]["lambda"]["functions"][0]["status"] == "available", resp["data"]
PY
run_capture lambda-down down.json "$BIN" down --json
python3 - down.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "down", resp
assert resp["data"]["api_gateway"]["status"] == "deleted", resp["data"]
assert resp["data"]["lambda"]["functions"][0]["status"] == "deleted", resp["data"]
PY
python3 - .ether/sandboxes/smokeapi.events.jsonl <<'PY'
import json, sys

kinds = [json.loads(line)["kind"] for line in open(sys.argv[1], encoding="utf-8") if line.strip()]
assert kinds.index("LAMBDA_PROVISIONED") < kinds.index("API_GATEWAY_PROVISIONED") < kinds.index("SEED_COMPLETED"), kinds
assert kinds.index("API_GATEWAY_CLEANED") < kinds.index("LAMBDA_CLEANED") < kinds.index("SANDBOX_STOPPED"), kinds
PY
run_capture lambda-prune prune.json "$BIN" prune --all --json
python3 - prune.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "prune", resp
data = resp["data"]
assert len(data["removed_api_gateway_apis"]) == 1, data
assert data["removed_lambda_functions"] == ["echo"], data
PY
if docker ps -a --format '{{.Names}}' | grep -Eq '^ministack-opensearch|^ether-sandbox-smokeapi'; then
  echo "orphaned API Gateway/Lambda smoke container remains" >&2
  exit 1
fi
if [ -n "$(docker ps -aq --filter label=ministack=lambda --filter label=ministack.instance=smokeapi:4566)" ]; then
  echo "orphaned lambda smoke container remains" >&2
  exit 1
fi
if docker network ls --format '{{.Name}}' | grep -q '^ether-net-smokeapi$'; then
  echo "orphaned API Gateway/Lambda smoke network remains" >&2
  exit 1
fi

echo "Container smoke passed"
