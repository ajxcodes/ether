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

cargo build --manifest-path "$REPO_ROOT/Cargo.toml" --workspace
BIN="$REPO_ROOT/target/debug/ether"
SANDBOX="$(mktemp -d)"
PG_SANDBOX=""
PGVECTOR_SANDBOX=""

cleanup() {
  status=$?
  set +e
  for sandbox_dir in "$SANDBOX" "$PG_SANDBOX" "$PGVECTOR_SANDBOX"; do
    if [ -n "$sandbox_dir" ] && [ -d "$sandbox_dir" ] && [ -x "$BIN" ]; then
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
    if grep -q '^ether-net-' <<<"$network_names"; then
      echo "orphaned ether-net networks remain" >&2
      status=1
    fi
  fi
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

echo "Container smoke passed"
