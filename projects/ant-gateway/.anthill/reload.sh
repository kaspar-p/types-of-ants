#!/bin/bash

# nginx reads its certificate, key and roots only when it loads its config, so ant-host-agent
# runs this when ant-gateway's identity changes: new workers read them, old ones finish their
# connections.

set -euo pipefail

exec /snap/bin/docker exec ant-gateway nginx -s reload
