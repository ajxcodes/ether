#!/usr/bin/env bash
set -euo pipefail

feature="${1:-oss}"
case "$feature" in
  oss)
    build_args=(--workspace)
    expected_edition="oss"
    ;;
  pro)
    build_args=(--workspace --features pro)
    expected_edition="pro"
    ;;
  *)
    echo "usage: $0 [oss|pro]" >&2
    exit 2
    ;;
esac

cargo build "${build_args[@]}"
binary="$(pwd)/target/debug/ether"

version="$("$binary" --version)"
test "$version" = "ether 0.1.0"

help_output="$("$binary" --help)"
for token in --json --worktree doctor init up down status prune; do
  grep -q -- "$token" <<<"$help_output"
done

doctor_json="$("$binary" --json doctor)"
test "$doctor_json" = "$("$binary" --json doctor)"
python3 - "$doctor_json" "$expected_edition" <<'PY'
import json
import sys

raw = sys.argv[1]
resp = json.loads(raw)
expected_edition = sys.argv[2]
assert list(resp.keys()) == [
    "ok",
    "command",
    "sandbox_id",
    "timestamp",
    "data",
    "error",
], list(resp.keys())
assert resp["ok"] is True
assert resp["command"] == "doctor"
assert resp["sandbox_id"] is None
assert resp["timestamp"] is None
assert resp["error"] is None
data = resp["data"]
assert list(data.keys()) == [
    "edition",
    "status",
    "engine",
    "version",
    "socket_path",
    "rootless",
    "arch",
    "os",
    "warnings",
], list(data.keys())
assert data["edition"] == expected_edition
assert data["status"] in {"ok", "degraded", "unavailable"}
assert isinstance(data["engine"], str) and data["engine"]
assert isinstance(data["arch"], str) and data["arch"]
assert isinstance(data["os"], str) and data["os"]
assert data["version"] is None or isinstance(data["version"], str)
assert data["socket_path"] is None or isinstance(data["socket_path"], str)
assert isinstance(data["rootless"], bool)
assert isinstance(data["warnings"], list)
print("doctor schema check passed")
PY

status_json="$("$binary" --json --worktree wt-smoke status)"
test "$status_json" = "$("$binary" --json --worktree wt-smoke status)"
expected_status="{\"ok\":true,\"command\":\"status\",\"sandbox_id\":null,\"timestamp\":null,\"data\":{\"status\":\"stub\",\"worktree\":\"wt-smoke\",\"edition\":\"${expected_edition}\"},\"error\":null}"
test "$status_json" = "$expected_status"
test "$("$binary" status --json --worktree wt-smoke)" = "$expected_status"

sandbox="$(mktemp -d)"
trap 'rm -rf "$sandbox"' EXIT

(
  cd "$sandbox"

  "$binary" up --json > up.json
  python3 - up.json "$expected_edition" <<'PY'
import json
import sys

raw = open(sys.argv[1], "rb").read()
assert raw.endswith(b"\n") and raw.count(b"\n") == 1, raw
resp = json.loads(raw)
assert list(resp.keys()) == [
    "ok",
    "command",
    "sandbox_id",
    "timestamp",
    "data",
    "error",
], list(resp.keys())
assert resp["ok"] is True
assert resp["command"] == "up"
assert resp["sandbox_id"] == "ether"
assert resp["timestamp"] is None
assert resp["error"] is None
assert resp["data"] == {
    "status": "stub",
    "worktree": None,
    "edition": sys.argv[2],
    "manifest_source": "zero-file-default",
}, resp["data"]
PY
  test ! -f .ether.toml

  printf 'node_modules/\n' > .gitignore
  "$binary" init --json > init1.json
  python3 - init1.json <<'PY'
import json
import sys

resp = json.load(open(sys.argv[1]))
assert resp["ok"] is True
assert resp["command"] == "init"
assert resp["sandbox_id"] is None
assert resp["timestamp"] is None
assert resp["error"] is None
assert resp["data"] == {
    "manifest": ".ether.toml",
    "gitignore": ".gitignore",
    "manifest_written": True,
    "gitignore_updated": True,
}, resp["data"]
PY
  test -f .ether.toml
  cp .ether.toml manifest.first
  cp .gitignore gitignore.first
  "$binary" init --json > init2.json
  cmp .ether.toml manifest.first
  cmp .gitignore gitignore.first
  python3 - init2.json .gitignore <<'PY'
import json
import sys

resp = json.load(open(sys.argv[1]))
assert resp["ok"] is True
assert resp["data"]["manifest_written"] is False
assert resp["data"]["gitignore_updated"] is False
lines = [line.strip() for line in open(sys.argv[2])]
assert lines.count(".ether/") == 1, lines
assert "node_modules/" in lines, lines
PY

  "$binary" up --json > up-file.json
  python3 - up-file.json <<'PY'
import json
import sys

resp = json.load(open(sys.argv[1]))
assert resp["ok"] is True
assert resp["command"] == "up"
assert resp["sandbox_id"] == "ether"
assert resp["data"]["manifest_source"] == "file"
PY
)

echo "CLI smoke (${feature}) passed"
