#!/bin/bash
#
# Installs one of images/grub.d/' files on a typesofants host and runs update-grub, run as root on it
# by `ah system apply-grub-file`: $1 is the file's name, $2 its content, base64. Nothing running
# changes: the host boots with it from its next boot. Prints the kernel command line of grub.cfg's
# first entry, the one it boots, as a `<key><TAB><value>` line. When update-grub refuses the file,
# the host is left as it was, the file taken out or put back as it was: a broken file would fail
# every update-grub after it, a kernel upgrade's too.
#

set -euo pipefail

name="$1"
path="/etc/default/grub.d/$name"
mkdir -p /etc/default/grub.d

# Whole or not at all. update-grub reads only *.cfg, so neither copy beside it is read.
printf '%s' "$2" | base64 -d >"$path.new"
chmod 0644 "$path.new"
if [[ -e "$path" ]]; then
  cp -p "$path" "$path.old"
fi
mv "$path.new" "$path"

if ! out="$(update-grub 2>&1)"; then
  if [[ -e "$path.old" ]]; then
    mv "$path.old" "$path"
  else
    rm "$path"
  fi
  echo "update-grub refused $name, so the host is as it was:" >&2
  echo "$out" >&2
  exit 1
fi
rm -f "$path.old"

if ! cmp -s "$path" <(printf '%s' "$2" | base64 -d); then
  echo "$path isn't the file sent" >&2
  exit 1
fi

# The kernel's arguments, after `linux` and the kernel's path, spaced once.
cmdline="$(awk '$1 == "linux" { $1 = ""; $2 = ""; sub(/^ +/, ""); print; exit }' /boot/grub/grub.cfg)"
printf 'cmdline\t%s\n' "$cmdline"
