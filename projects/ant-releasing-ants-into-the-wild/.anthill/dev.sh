#!/bin/bash

set -euo pipefail

# `ah dev --release` runs what's deployed.
if [[ "${BUILD_MODE:-debug}" == release ]]; then
  cargo run --release
else
  cargo run
fi
