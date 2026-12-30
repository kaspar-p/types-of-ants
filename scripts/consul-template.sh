#!/bin/bash

# Runs HashiCorp's release of consul-template, at the version <project-dir>/Makefile ships, for this
# machine: usage `consul-template.sh <project-dir> <consul-template args>`. Tests render with it, not
# with whatever consul-template is installed, because builds of one version differ: Homebrew's
# 0.43.1 could toJSON what parseYAML returned, the release on the hosts could not.

set -euo pipefail

project_dir="$1"
shift
version="$(sed -n 's/^CONSUL_TEMPLATE_VERSION=//p' "$project_dir/Makefile")"
if [[ -z "$version" ]]; then
  echo "$project_dir/Makefile pins no CONSUL_TEMPLATE_VERSION" >>/dev/stderr
  exit 1
fi

os="$(uname -s | tr '[:upper:]' '[:lower:]')"
case "$(uname -m)" in
x86_64) arch=amd64 ;;
arm64 | aarch64) arch=arm64 ;;
*)
  echo "no consul-template release for $(uname -m)" >>/dev/stderr
  exit 1
  ;;
esac

dir="$(git -C "$project_dir" rev-parse --show-toplevel)/build/.cache/consul-template_${version}_${os}_${arch}"
if [[ ! -x "$dir/consul-template" ]]; then
  mkdir -p "$dir"
  zip="$dir/consul-template.zip"
  curl -fsSL -o "$zip" \
    "https://releases.hashicorp.com/consul-template/$version/consul-template_${version}_${os}_${arch}.zip"
  unzip -o -q "$zip" consul-template -d "$dir"
  rm "$zip"
fi
exec "$dir/consul-template" "$@"
