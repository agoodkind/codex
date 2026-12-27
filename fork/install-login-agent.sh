#!/usr/bin/env bash
# [ag] Start Codex at macOS login.
set -euo pipefail

: "${HOME:?Set HOME to an account home directory.}"

readonly LABEL=io.goodkind.codex.app-server
readonly DOMAIN="gui/$UID"
readonly SERVICE="$DOMAIN/$LABEL"
readonly SERVICE_NOT_FOUND=113

readonly CODEX="$HOME/.local/bin/codex"
readonly AGENTS="$HOME/Library/LaunchAgents"
readonly PLIST="$AGENTS/$LABEL.plist"
readonly STAGING_DIR="$HOME/.$LABEL.$$"
readonly STAGED="$STAGING_DIR/$LABEL.plist"

cleanup_staging() {
    rm -f "$STAGED"
    rmdir "$STAGING_DIR"
}

write_plist() {
    plutil -create xml1 "$STAGED"
    plutil -insert Label -string "$LABEL" "$STAGED"
    plutil -insert WorkingDirectory -string "$HOME" "$STAGED"
    plutil -insert RunAtLoad -bool true "$STAGED"
    plutil -insert ProcessType -string Interactive "$STAGED"

    plutil -insert ProgramArguments -array "$STAGED"
    plutil -insert ProgramArguments.0 -string "$CODEX" "$STAGED"
    plutil -insert ProgramArguments.1 -string app-server "$STAGED"
    plutil -insert ProgramArguments.2 -string daemon "$STAGED"
    plutil -insert ProgramArguments.3 -string start "$STAGED"

    plutil -lint -s "$STAGED"
}

install_plist() {
    local status

    mkdir -p "$AGENTS"

    if [[ ! -e "$PLIST" && ! -L "$PLIST" ]]; then
        mv "$STAGED" "$PLIST"
        return
    fi

    if cmp "$STAGED" "$PLIST" > /dev/null; then
        return
    else
        status=$?
    fi

    if [[ "$status" -eq 1 ]]; then
        echo "A different login agent already exists at $PLIST." >&2
        echo "Review $PLIST before replacing it." >&2
    fi

    exit "$status"
}

register_agent() {
    local status

    if launchctl print "$SERVICE" > /dev/null; then
        echo "launchd already lists $LABEL."
        return
    else
        status=$?
    fi

    if [[ "$status" -ne "$SERVICE_NOT_FOUND" ]]; then
        echo "launchctl could not inspect $SERVICE (exit $status)." >&2
        exit "$status"
    fi

    echo "launchd could not find $SERVICE. Registering $PLIST."
    launchctl bootstrap "$DOMAIN" "$PLIST"
    launchctl print "$SERVICE" > /dev/null
    echo "launchd registered $LABEL."
}

if [[ $# -gt 1 || ($# -eq 1 && "$1" != --print) ]]; then
    echo "Usage: $0 [--print]" >&2
    exit 1
fi

if [[ "$OSTYPE" != darwin* ]]; then
    echo "Codex login agents require macOS." >&2
    exit 1
fi

if [[ ! -f "$CODEX" || ! -x "$CODEX" ]]; then
    echo "Install Codex at $CODEX first." >&2
    exit 1
fi

mkdir -m 700 "$STAGING_DIR"
trap cleanup_staging EXIT
write_plist

if [[ $# -eq 1 ]]; then
    cat "$STAGED"
    exit 0
fi

install_plist
register_agent
