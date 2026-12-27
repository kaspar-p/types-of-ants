#!/bin/bash

set -euo pipefail

exec "${NODE_BIN:-/home/ant/.nvm/versions/node/current}" ./server.js
