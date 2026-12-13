#!/usr/bin/env bash
# [ag] Separate shell startup messages from exported variables.
set -eu

/usr/bin/printf '\000codex-login-environment\000'
exec /usr/bin/env -0
