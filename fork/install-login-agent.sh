#!/usr/bin/env bash
# [ag] Start the managed daemon once per macOS login.
set -euo pipefail

readonly LABEL=io.goodkind.codex.app-server
readonly DOMAIN="gui/$UID"
readonly CODEX="$HOME/.local/bin/codex"
readonly AGENTS="$HOME/Library/LaunchAgents"
readonly PLIST="$AGENTS/$LABEL.plist"

if [[ "$OSTYPE" != darwin* ]]; then
    echo "The Codex login agent requires macOS." >&2
    exit 1
fi
if [[ ! -x "$CODEX" ]]; then
    echo "Install the Codex fork at $CODEX first." >&2
    exit 1
fi
if [[ $# -gt 1 || $# -eq 1 && "$1" != --print ]]; then
    echo "Usage: $0 [--print]" >&2
    exit 1
fi

STAGED=$(mktemp)
trap 'rm -f "$STAGED"' EXIT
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
if [[ -e "$PLIST" ]] && ! cmp -s "$STAGED" "$PLIST"; then
    echo "A different login agent already exists at $PLIST. Review it before replacing it." >&2
    exit 1
fi
mv "$STAGED" "$PLIST"
if launchctl print "$DOMAIN/$LABEL" >/dev/null; then
    echo "$LABEL already starts Codex at login."
else
    echo "Registering $LABEL with launchd."
    launchctl bootstrap "$DOMAIN" "$PLIST"
    launchctl print "$DOMAIN/$LABEL" >/dev/null
fi
