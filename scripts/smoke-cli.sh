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
binary="./target/debug/ether"

version="$("$binary" --version)"
test "$version" = "ether 0.1.0"

help_output="$("$binary" --help)"
for token in --json --worktree doctor up down status prune; do
  grep -q -- "$token" <<<"$help_output"
done

doctor_json="$("$binary" --json doctor)"
test "$doctor_json" = "$("$binary" --json doctor)"
python3 - "$doctor_json" "$expected_edition" <<'PY'
import json
import sys

report = json.loads(sys.argv[1])
expected_edition = sys.argv[2]
assert report["schema_version"] == 1
assert report["command"] == "doctor"
assert report["edition"] == expected_edition
assert report["status"] in {"ok", "degraded", "unavailable"}
assert isinstance(report["engine"], str) and report["engine"]
assert isinstance(report["arch"], str) and report["arch"]
assert isinstance(report["os"], str) and report["os"]
assert report["version"] is None or isinstance(report["version"], str)
assert report["socket_path"] is None or isinstance(report["socket_path"], str)
assert isinstance(report["rootless"], bool)
assert isinstance(report["warnings"], list)
print("doctor schema check passed")
PY

if [ "$feature" = "pro" ]; then
  expected_status='{"schema_version":1,"command":"status","worktree":"wt-smoke","edition":"pro","status":"stub"}'
  test "$("$binary" --json --worktree wt-smoke status)" = "$expected_status"
  test "$("$binary" status --json --worktree wt-smoke)" = "$expected_status"
fi

echo "CLI smoke (${feature}) passed"
