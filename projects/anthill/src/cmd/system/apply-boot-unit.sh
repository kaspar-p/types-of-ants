#!/bin/bash
#
# Installs one of images/' boot units on a typesofants host and starts it, run as root on it by
# `ah system apply-boot-unit`: $1 is the unit's name, $2 its file, base64. Enabled, it runs at every
# boot; restarted, a unit already there runs again as the file now says. Prints whether it's active
# and enabled, `<key><TAB><value>` lines, and what systemd said of a unit that failed to start.
#

set -euo pipefail

unit="$1"
path="/etc/systemd/system/$unit"

# Whole or not at all: a half-written unit is never what systemd reads.
printf '%s' "$2" | base64 -d >"$path.new"
chmod 0644 "$path.new"
mv "$path.new" "$path"

systemctl daemon-reload
systemctl enable --quiet "$unit"
if ! systemctl restart "$unit"; then
  systemctl status --no-pager --lines 5 "$unit" >&2 || true
  exit 1
fi
printf 'active\t%s\n' "$(systemctl is-active "$unit")"
printf 'enabled\t%s\n' "$(systemctl is-enabled "$unit")"
