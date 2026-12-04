#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"

export BIN="prometheus"
export CONSUL_TEMPLATE_BIN="consul-template"
export CONFIG_DIR="$repository_root/projects/ant-monitor"
exec "$repository_root/projects/ant-monitor/.anthill/run.sh"
