#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"

export CONSUL_TEMPLATE_BIN="consul-template"
export VECTOR_BIN="vector"
export CONFIG_DIR="$repository_root/projects/ant-lumberjack"
exec "$repository_root/projects/ant-lumberjack/.anthill/run.sh"
