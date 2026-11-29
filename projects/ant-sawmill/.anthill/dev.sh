#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"

export BIN="loki"
export CONFIG_DIR="$repository_root/projects/ant-sawmill"
exec "$repository_root/projects/ant-sawmill/.anthill/run.sh"
