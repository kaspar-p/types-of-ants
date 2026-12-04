#!/bin/bash

# Checks a project's alert rules, the file $1, the way Prometheus loads them. `anthill build` runs
# it.

set -euo pipefail

exec promtool check rules "$1"
