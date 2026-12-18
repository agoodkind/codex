#!/usr/bin/env bash
# [ag] Expose the workspace sandbox to Linux integration tests.
set -euo pipefail

readonly TARGET=${1:?Specify the Linux test target}
readonly SANDBOX="${CARGO_TARGET_DIR:?Run setup-ci first}/$TARGET/dev-small/codex-linux-sandbox"

cargo build --locked --profile dev-small --target "$TARGET" -p codex-linux-sandbox --bin codex-linux-sandbox
{
    echo "CARGO_BIN_EXE_codex-linux-sandbox=$SANDBOX"
    echo "CARGO_BIN_EXE_codex_linux_sandbox=$SANDBOX"
} >> "${GITHUB_ENV:?Missing GitHub environment file}"
