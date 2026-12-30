#!/bin/bash

# Renders vector.yaml.ctmpl into the directory $1, for checking projects' log
# metrics against the config as deployed. Their own transforms read from its `labeled`.

set -euo pipefail

project_dir="$(cd "$(dirname "$0")/.." && pwd)"
consul-template() { "$(git -C "$project_dir" rev-parse --show-toplevel)/scripts/consul-template.sh" "$project_dir" "$@"; }

# With consul-template itself, as a deploy renders it: a template it can't parse fails here too.
# The file reads only the environment, so it needs no Consul agent.
PERSIST_DIR="$1" METRICS_PORT=3269 consul-template -once \
  -template "$project_dir/vector.yaml.ctmpl:$1/vector.yaml" >/dev/null
