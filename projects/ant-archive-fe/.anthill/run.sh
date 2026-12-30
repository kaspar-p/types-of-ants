#!/bin/bash

set -euo pipefail

# ant-library-nodejs serves the standalone build in place of its server.js, over mutual TLS to
# tls.callers.
exec "${NODE_BIN:-/home/ant/.nvm/versions/node/current}" ./node_modules/ant-library-nodejs/dist/next.js
