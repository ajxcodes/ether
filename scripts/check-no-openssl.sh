#!/usr/bin/env bash
set -euo pipefail

for feature in oss pro; do
  tree_output="$(cargo tree --workspace --no-default-features --features "$feature")"
  if grep -Eq '(^|[[:space:]])openssl-sys v' <<<"$tree_output"; then
    echo "openssl-sys found in dependency tree for feature $feature" >&2
    exit 1
  fi
done
