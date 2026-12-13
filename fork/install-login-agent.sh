#!/usr/bin/env bash
# [ag] Register the managed daemon for startup at macOS login.
set -euo pipefail

if [[ $# -gt 1 || ($# -eq 1 && "$1" != --print) ]]; then
    echo "Usage: $0 [--print]" >&2
    exit 1
fi
if [[ "$OSTYPE" != darwin* ]]; then
    echo "The Codex login agent requires macOS." >&2
    exit 1
fi

: "${HOME:?Set HOME to the home directory for this account.}"
readonly LABEL=io.goodkind.codex.app-server
readonly DOMAIN="gui/$UID"
readonly SERVICE="$DOMAIN/$LABEL"
readonly SERVICE_NOT_FOUND=113
readonly CODEX="$HOME/.local/bin/codex"
readonly AGENTS="$HOME/Library/LaunchAgents"
readonly PLIST="$AGENTS/$LABEL.plist"
readonly STAGING_DIR="$HOME/.$LABEL.$$"
readonly STAGED="$STAGING_DIR/$LABEL.plist"

if [[ ! -f "$CODEX" || ! -x "$CODEX" ]]; then
    echo "Install the Codex fork at $CODEX first." >&2
    exit 1
fi

cleanup_staging() {
    rm -f "$STAGED"
    rmdir "$STAGING_DIR"
}

mkdir -m 700 "$STAGING_DIR"
trap cleanup_staging EXIT
plutil -create xml1 "$STAGED"
plutil -insert Label -string "$LABEL" "$STAGED"
plutil -insert ProgramArguments -array "$STAGED"
plutil -insert ProgramArguments.0 -string "$CODEX" "$STAGED"
plutil -insert ProgramArguments.1 -string app-server "$STAGED"
plutil -insert ProgramArguments.2 -string daemon "$STAGED"
plutil -insert ProgramArguments.3 -string start "$STAGED"
plutil -insert RunAtLoad -bool true "$STAGED"
plutil -insert WorkingDirectory -string "$HOME" "$STAGED"
plutil -lint -s "$STAGED"
if [[ $# -eq 1 ]]; then
    cat "$STAGED"
    exit 0
fi

mkdir -p "$AGENTS"
if [[ -e "$PLIST" || -L "$PLIST" ]]; then
    if cmp "$STAGED" "$PLIST" >/dev/null; then
        echo "The login agent already matches $PLIST."
    else
        readonly COMPARE_STATUS=$?
        if [[ "$COMPARE_STATUS" -eq 1 ]]; then
            echo "A different login agent already exists at $PLIST. Review it before replacing it." >&2
        fi
        exit "$COMPARE_STATUS"
    fi
else
    mv "$STAGED" "$PLIST"
fi

if launchctl print "$SERVICE" >/dev/null; then
    echo "launchd already lists $LABEL."
else
    readonly LOOKUP_STATUS=$?
    if [[ "$LOOKUP_STATUS" -ne "$SERVICE_NOT_FOUND" ]]; then
        echo "launchctl could not inspect $SERVICE (exit $LOOKUP_STATUS)." >&2
        exit "$LOOKUP_STATUS"
    fi
    echo "launchd could not find $SERVICE. Registering $PLIST."
    launchctl bootstrap "$DOMAIN" "$PLIST"
    launchctl print "$SERVICE" >/dev/null
    echo "launchd registered $LABEL."
fi
