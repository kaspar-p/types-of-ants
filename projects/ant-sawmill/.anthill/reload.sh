#!/bin/bash

# ant-host-agent runs this when ant-sawmill's certificate or roots change. Loki reads a new
# certificate by itself, but its roots only at start: when they differ from the ones it started
# with, it stops, and systemd starts it again.

set -euo pipefail

if ! cmp -s "$TYPESOFANTS_TLS_DIR/roots.pem" "$PERSIST_DIR/roots.started.pem"; then
  kill -TERM "$MAINPID"
fi
