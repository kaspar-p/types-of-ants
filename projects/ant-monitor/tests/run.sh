#!/bin/bash

# Runs every project's alert rule tests (anthill.json observability.alerts, its tests next to it as
# <name>.test.yaml) with promtool.

set -euo pipefail

projects_dir="$(cd "$(dirname "$0")/../.." && pwd)"

failed=()
for manifest in "$projects_dir"/*/anthill.json; do
  alerts="$(jq -r '.observability.alerts // empty' "$manifest")"
  tests="$(dirname "$manifest")/${alerts%.yaml}.test.yaml"
  if [[ -z "$alerts" || ! -f "$tests" ]]; then
    continue
  fi
  echo "$(basename "$(dirname "$manifest")"): $alerts" >>/dev/stderr
  promtool test rules "$tests" || failed+=("$(basename "$(dirname "$manifest")")")
done

if ((${#failed[@]})); then
  echo "failed: ${failed[*]}" >>/dev/stderr
  exit 1
fi
