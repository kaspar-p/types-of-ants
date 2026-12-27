#!/bin/bash

set -euo pipefail

# Longer than the gateway's upstream keepalive_timeout (60s), so the gateway closes an idle
# connection first instead of sending a request down one Node closed after its default 5s.
export KEEP_ALIVE_TIMEOUT=65000

# Next's standalone server listens on PORT.
export PORT="$PRIMARY_PORT"

exec "${NODE_BIN:-/home/ant/.nvm/versions/node/current}" ./server.js
