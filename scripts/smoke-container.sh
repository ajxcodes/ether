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
    local container_names=""
    local network_names=""
    container_names="$(docker ps -a --format '{{.Names}}' 2>/dev/null || true)"
    network_names="$(docker network ls --format '{{.Name}}' 2>/dev/null || true)"
    if grep -q '^ether-sandbox-' <<<"$container_names"; then
      echo "orphaned ether-sandbox containers remain" >&2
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

echo "==> init"
run_capture init init.json "$BIN" init --json
python3 - init.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "init", resp
PY

echo "==> up"
run_capture up up.json timeout 180 "$BIN" up --json
python3 - up.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "up", resp
assert resp["data"]["status"] == "RUNNING", resp["data"]
assert resp["data"]["env"]["AWS_ENDPOINT_URL"].startswith("http://localhost:"), resp["data"]
PY

echo "==> status"
run_capture status status.json "$BIN" status --json
python3 - status.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "status", resp
assert resp["data"]["status"] == "RUNNING", resp["data"]
PY

echo "==> down"
run_capture down down.json "$BIN" down --json
python3 - down.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "down", resp
assert resp["data"]["status"] == "STOPPED", resp["data"]
PY

echo "==> prune"
run_capture prune prune.json "$BIN" prune --all --json
python3 - prune.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
assert resp["ok"] is True and resp["command"] == "prune", resp
PY

echo "Container smoke passed"
