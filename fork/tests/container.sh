#!/usr/bin/env bash
set -euo pipefail

name=${1:?Provide a unique name}
memory=${2:?Provide the memory limit}
printf '%d\n' "$$" > "$name.pid"
exec docker run --pull never --network none --rm -i --name "$name" \
    --memory "$memory" --entrypoint /bin/cat alpine:latest
