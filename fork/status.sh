#!/usr/bin/env bash
# [ag] Run the fork status publisher from the release workflow.
set -euo pipefail
exec node fork/status.mjs "$@"
