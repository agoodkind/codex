#!/usr/bin/env bash
# [ag] Resolve the pinned V8 crate without fetching Chromium submodules.
set -euo pipefail

: "${RUNNER_TEMP:?Set RUNNER_TEMP to the runner temporary directory}"
: "${GITHUB_ENV:?Set GITHUB_ENV to the workflow environment file}"

# Cargo resolves V8 for the workspace even when the CLI and tests do not build it.
# Fetch the pinned Rust crate without Chromium's source submodules.
readonly V8_URL=https://github.com/openai-oss-forks/rusty_v8.git
readonly V8_DIR="$RUNNER_TEMP/rusty_v8"
readonly V8_PATCH="patch.crates-io.v8.path=\"$V8_DIR\""
readonly REVISION_PATTERN='rev = "([0-9a-f]{40})"'

cd codex-rs
REVISION=
while IFS= read -r LINE; do
    if [[ $LINE == "v8 = { git = \"$V8_URL\""* && $LINE =~ $REVISION_PATTERN ]]; then
        REVISION=${BASH_REMATCH[1]}
        break
    fi
done < Cargo.toml
: "${REVISION:?Pin the rusty_v8 revision in codex-rs/Cargo.toml}"
if ! grep -Fxq "source = \"git+$V8_URL?rev=$REVISION#$REVISION\"" Cargo.lock; then
    echo "Match the rusty_v8 revision in Cargo.lock to $REVISION in Cargo.toml." >&2
    exit 1
fi

git init -q "$V8_DIR"
git -C "$V8_DIR" fetch --depth 1 "$V8_URL" "$REVISION"
git -C "$V8_DIR" checkout --detach "$REVISION"
cargo update --workspace --config "$V8_PATCH"
printf 'V8_PATCH=%s\n' "$V8_PATCH" >> "$GITHUB_ENV"
