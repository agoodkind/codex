#!/usr/bin/env bash
# [ag] Run fork Rust unit tests and CLI integration tests.
set -euo pipefail

# Cargo reads CARGO_LOG before it starts sccache, which hashes the variable.
cargo test \
    --config 'env.CARGO_LOG.value=""' \
    --config env.CARGO_LOG.force=true \
    --locked \
    --profile dev-small \
    --timings \
    -p codex-app-server-protocol \
    -p codex-build-info \
    -p codex-utils-cli \
    -p codex-config \
    -p codex-tui \
    -p codex-app-server \
    -p codex-app-server-daemon \
    -p codex-app-server-transport \
    -p codex-protocol \
    -p codex-core \
    -p codex-hooks \
    -p codex-mcp \
    -p codex-rmcp-client \
    --lib -- ::ag_ --color never

cargo test --locked --profile dev-small -p codex-cli --test app_server -- ag_ --color never
