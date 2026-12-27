#!/bin/bash

set -euo pipefail

# Next's standalone server listens on PORT.
export PORT="$PRIMARY_PORT"

exec "${NODE_BIN:-/home/ant/.nvm/versions/node/current}" ./server.js
