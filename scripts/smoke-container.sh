#!/usr/bin/env bash
set -euo pipefail

if [ ! -S /var/run/docker.sock ]; then
  if [ "${ETHER_REQUIRE_DOCKER:-0}" = "1" ]; then
    echo "docker socket /var/run/docker.sock is required (ETHER_REQUIRE_DOCKER=1)" >&2
    exit 1
  fi
  echo "Docker socket not available; skipping container smoke test"
  exit 0
fi

cargo build --workspace
BIN="$(pwd)/target/debug/ether"
SANDBOX="$(mktemp -d)"

cleanup() {
  status=$?
  set +e
  if [ -n "${SANDBOX:-}" ] && [ -d "$SANDBOX" ] && [ -x "$BIN" ]; then
    (cd "$SANDBOX" && "$BIN" prune --all --json >/dev/null 2>&1)
  fi
  rm -rf "$SANDBOX"
  if command -v docker >/dev/null 2>&1; then
    if docker ps -a --format '{{.Names}}' 2>/dev/null | grep -q '^ether-sandbox-'; then
      echo "orphaned ether-sandbox containers remain" >&2
      status=1
    fi
    if docker network ls --format '{{.Name}}' 2>/dev/null | grep -q '^ether-net-'; then
      echo "orphaned ether-net networks remain" >&2
      status=1
    fi
  fi
  exit "$status"
}
trap cleanup EXIT

cd "$SANDBOX"
unset DOCKER_HOST

echo "==> doctor"
"$BIN" doctor --json > doctor.json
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

echo "==> init"
"$BIN" init --json > init.json
python3 - init.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "init", resp
PY

echo "==> up"
timeout 180 "$BIN" up --json > up.json
python3 - up.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "up", resp
assert resp["data"]["status"] == "RUNNING", resp["data"]
assert resp["data"]["env"]["AWS_ENDPOINT_URL"].startswith("http://localhost:"), resp["data"]
PY

echo "==> status"
"$BIN" status --json > status.json
python3 - status.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "status", resp
assert resp["data"]["status"] == "RUNNING", resp["data"]
PY

echo "==> down"
"$BIN" down --json > down.json
python3 - down.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "down", resp
assert resp["data"]["status"] == "STOPPED", resp["data"]
PY

echo "==> prune"
"$BIN" prune --all --json > prune.json
python3 - prune.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "prune", resp
PY

echo "Container smoke passed"
