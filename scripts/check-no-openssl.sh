#!/usr/bin/env bash
set -euo pipefail

tree_output="$(cargo tree --workspace --all-features)"
if grep -Eq '(^|[[:space:]])openssl-sys v' <<<"$tree_output"; then
  echo "openssl-sys found in dependency tree" >&2
  exit 1
fi
