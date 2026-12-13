#!/usr/bin/env bash
# [ag] Separate login announcements from the exported environment.
/usr/bin/printf '\000codex-login-environment\000'
exec /usr/bin/env -0
