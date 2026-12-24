#!/bin/bash
# Builds the ant-looking-pretty checkout at <src> as a standalone server and copies it to
# antworker002 as /home/ant/exp/<name>, with the bench tools, for variant.sh to run.
# ship.sh <src> <name>
set -euo pipefail
src="$1"
name="$2"
here="$(cd "$(dirname "$0")" && pwd)"
host=ant@antworker002.hosts.typesofants.org
ssh=(ssh -o BatchMode=yes -i "$HOME/.ssh/id_typesofants_ed25519")

(cd "$src" && npm run build:standalone >/dev/null 2>&1)
tarball="$(mktemp -d)/exp-$name.tgz"
tar -C "$src/.next/standalone" -czf "$tarball" .
"${ssh[@]}" "$host" "rm -rf /home/ant/exp/$name && mkdir -p /home/ant/exp/$name"
scp -q -i "$HOME/.ssh/id_typesofants_ed25519" "$tarball" "$here/bench.mjs" "$here/variant.sh" \
  "$host:/home/ant/exp/$name/"
"${ssh[@]}" "$host" "cd /home/ant/exp/$name && tar -xzf exp-$name.tgz && rm exp-$name.tgz"
rm "$tarball"
echo "shipped $name"
