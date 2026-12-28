#!/bin/bash

# A shell migration, given the user and database files, the monitoring password's, and the host
# and port, as each database's are.

set -euo pipefail

psql --host "$4" --port "$5" --username "$(cat "$1")" --dbname "$(cat "$2")" \
  --set ON_ERROR_STOP=1 \
  -c "insert into migration (migration_label) values ('shell, as ' || current_user)"
