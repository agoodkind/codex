#!/usr/bin/env bash
# [ag] Test macOS login registration without changing launchd jobs.
set -euo pipefail

: "${TMPDIR:?Set TMPDIR to a writable temporary directory.}"

readonly TEST_HOME="${TMPDIR%/}/codex-login-test.$$"

mkdir -m 700 "$TEST_HOME"
trap 'rm -r "$TEST_HOME"' EXIT

export HOME="$TEST_HOME"
mkdir -p "$HOME/.local/bin"
ln -s /usr/bin/true "$HOME/.local/bin/codex"

launchctl() {
    if [[ "$1" == print ]]; then
        if [[ -f "$HOME/registered" ]]; then
            return 0
        fi
        return "$lookup_result"
    fi

    if [[ "$1" != bootstrap ]]; then
        echo "Codex requested an unexpected launchctl operation ($1)." >&2
        exit 1
    fi

    plutil -lint -s "$3"
    printf '%s\n' "$3" >> "$HOME/registered"
}

run_installer() (
    local lookup_result="$1"
    shift

    # shellcheck source=fork/install-login-agent.sh
    source "${BASH_SOURCE[0]%/*}/install-login-agent.sh"
)

if run_installer 5; then
    echo "Installation continued after launchctl failed." >&2
    exit 1
else
    readonly RESULT=$?

    if [[ "$RESULT" -ne 5 || -e "$HOME/registered" ]]; then
        echo "Expected a lookup failure without job registration." >&2
        exit 1
    fi
fi

run_installer 113
run_installer 113

readonly PLIST="$HOME/Library/LaunchAgents/io.goodkind.codex.app-server.plist"
printf '%s\n' "$PLIST" > "$HOME/expected"
cmp "$HOME/expected" "$HOME/registered"
