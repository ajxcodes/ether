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
python3 - up.json <<'PY'
import json, sys

resp = json.load(open(sys.argv[1], encoding="utf-8"))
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

echo "Container smoke passed"
