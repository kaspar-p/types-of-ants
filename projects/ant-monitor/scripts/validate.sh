#!/bin/bash

# Checks a project's observability file $2, its anthill.json field $1, the way Prometheus loads it:
# alerts as rules, metrics_scrape_jobs as a config's scrape jobs. `anthill build` runs it.

set -euo pipefail

case "$1" in
alerts) exec promtool check rules "$2" ;;
metrics_scrape_jobs) exec promtool check config --syntax-only "$2" ;;
*)
  echo "ant-monitor loads no $1" >&2
  exit 1
  ;;
esac
