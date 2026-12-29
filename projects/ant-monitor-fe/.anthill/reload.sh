#!/bin/bash

# Grafana reads its datasources' certificate and key only when it starts, so ant-host-agent runs
# this when ant-monitor-fe's identity changes.

set -euo pipefail

exec /snap/bin/docker restart ant-monitor-fe
