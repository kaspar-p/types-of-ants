#!/bin/bash

set -euo pipefail

# Longer than the gateway's upstream keepalive_timeout (60s), so the gateway closes an idle
# connection first instead of sending a request down one Node closed after its default 5s.
export KEEP_ALIVE_TIMEOUT=65000

# ant-library-nodejs serves the standalone build in place of its server.js, over mutual TLS to
# tls.callers.
exec "${NODE_BIN:-/home/ant/.nvm/versions/node/current}" ./node_modules/ant-library-nodejs/dist/next.js
