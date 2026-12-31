#!/bin/bash

# Publishes an identity's files, as spiffe-helper writes them, into a TYPESOFANTS_TLS_DIR with the
# ant-identity a host runs, built from this commit: usage `ant-identity.sh <issued> <tls>`. Tests
# give their programs the directory a host gives them.

set -euo pipefail

root="$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
cargo build -q --manifest-path "$root/Cargo.toml" -p ant-identity
"$root/target/debug/ant-identity" "$@" >/dev/null
