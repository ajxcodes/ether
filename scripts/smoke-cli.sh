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

expected_doctor="{\"schema_version\":1,\"command\":\"doctor\",\"worktree\":null,\"edition\":\"${expected_edition}\",\"status\":\"stub\"}"
test "$("$binary" --json doctor)" = "$expected_doctor"
test "$("$binary" --json doctor)" = "$("$binary" --json doctor)"

if [ "$feature" = "pro" ]; then
  expected_status='{"schema_version":1,"command":"status","worktree":"wt-smoke","edition":"pro","status":"stub"}'
  test "$("$binary" --json --worktree wt-smoke status)" = "$expected_status"
  test "$("$binary" status --json --worktree wt-smoke)" = "$expected_status"
fi

echo "CLI smoke (${feature}) passed"
