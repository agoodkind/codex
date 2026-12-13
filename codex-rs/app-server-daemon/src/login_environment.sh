#!/usr/bin/env bash
# [ag] Write the marker before exporting any variables.
set -eu

/usr/bin/printf '\000codex-login-environment\000'
exec /usr/bin/env -0
