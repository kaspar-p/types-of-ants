#!/bin/bash

# The exporter serves its metrics over mutual TLS to ant-monitor alone.

set -euo pipefail

project_dir="$(cd "$(dirname "$0")/.." && pwd)"
"$(git -C "$project_dir" rev-parse --show-toplevel)/scripts/exporter-mtls-test.sh" "$project_dir"
