#!/usr/bin/env bash
set -euo pipefail

if ! command -v actionlint >/dev/null 2>&1; then
  echo "actionlint is required but not installed" >&2
  exit 1
fi

actionlint .github/workflows/ci.yml .github/workflows/critique.yml
