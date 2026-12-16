#!/usr/bin/env bash
set -euo pipefail

printf '%s %s\n' "$$" "$PPID" >> launches
while IFS= read -r marker; do
    printf 'received %s\n' "$marker" >> received
    printf 'received %s\n' "$marker"
done
