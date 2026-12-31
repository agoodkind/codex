#!/usr/bin/env bash
# [ag] Run fork Rust unit tests and CLI integration tests.
set -euo pipefail

# Both commands select the same packages. Cargo picks dependency features from
# the selected packages, and a different selection compiles shared crates again.
# Cargo reads CARGO_LOG before it starts sccache, which hashes the variable.
readonly BUILD_ARGS=(
    --config 'env.CARGO_LOG.value=""'
    --config env.CARGO_LOG.force=true
    --locked
    --profile dev-small
    -p codex-api
    -p codex-agent-message-board-client
    -p codex-aws-auth
    -p codex-git-utils
    -p codex-http-client
    -p codex-launch-environment
    -p codex-login
    -p codex-network-proxy
    -p codex-app-server-protocol
    -p codex-build-info
    -p codex-utils-cli
    -p codex-config
    -p codex-tui
    -p codex-daemon-updates
    -p codex-image-preview
    -p codex-prompt-suggestions
    -p codex-provider-history
    -p codex-settings
    -p codex-status-format
    -p codex-terminal-resume
    -p codex-transcript-format
    -p codex-turn-recovery
    -p codex-app-server
    -p codex-app-server-daemon
    -p codex-app-server-transport
    -p codex-protocol
    -p codex-core
    -p codex-thread-store
    -p codex-hooks
    -p codex-mcp
    -p codex-message-history
    -p codex-model-provider
    -p codex-model-provider-info
    -p codex-models-manager
    -p codex-rmcp-client
    -p codex-cli
)

cargo test "${BUILD_ARGS[@]}" --timings --lib -- ::ag_ --color never

cargo test "${BUILD_ARGS[@]}" --test app_server --test provider_environment --test remote_board -- ag_ --color never
