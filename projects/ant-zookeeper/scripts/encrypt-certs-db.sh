#!/bin/bash

# Encrypts certs-db's plaintext files, which acme-lib wrote before ant-zookeeper encrypted them, to
# secrets-db's identity as `{name}.age`, the name ant-zookeeper reads them by, then removes the
# plaintext. `ah tool secret create` encrypts each under a scratch environment in secrets-db, and
# the result is moved into certs-db.
#
# Usage: encrypt-certs-db.sh [certs-db directory]

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"
zookeeper_root="$repository_root/projects/ant-zookeeper/dev-fs/dev-fs"
certs_db="${1:-$zookeeper_root/certs-db}"

scratch_env="certs-db-import"
scratch_dir="$zookeeper_root/secrets-db/$scratch_env"

for plaintext in "$certs_db"/*.crt "$certs_db"/*.key; do
  [ -e "$plaintext" ] || continue
  name="$(basename "$plaintext")"
  case "$name" in
    *.crt) format=pem_certificate ;;
    *.key) format=pem_private_key ;;
  esac

  ah tool secret create "$scratch_env" "$name" --format "$format" < "$plaintext"
  mv "$scratch_dir/$name.secret.age" "$certs_db/$name.age"
  rm "$plaintext"
  echo "Encrypted $certs_db/$name.age"
done

rmdir "$scratch_dir" 2>/dev/null || true
