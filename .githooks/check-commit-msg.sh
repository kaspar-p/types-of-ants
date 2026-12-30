#!/bin/bash

# A commit's first line names the component and says what changed in one short
# sentence, so `git log --oneline` reads as a list; the detail goes in the body.

set -euo pipefail

max_length=72

# git hands the hook its message before stripping comment lines.
subject="$(grep -v '^#' "$1" | grep -m1 -v '^[[:space:]]*$' || true)"

if [ "${#subject}" -gt "$max_length" ]; then
  echo "The commit's first line is ${#subject} characters, over $max_length. Put the detail in the body, after a blank line:" >> /dev/stderr
  echo "  $subject" >> /dev/stderr
  exit 1
fi

if ! [[ "$subject" =~ ^[^[:space:]:]+:\ [^[:space:]] ]]; then
  echo "The commit's first line isn't 'component: description', like 'ant-sawmill: run on antworker005':" >> /dev/stderr
  echo "  $subject" >> /dev/stderr
  exit 1
fi
