#!/usr/bin/env bash
# [ag] Run fork Rust unit tests and CLI integration tests.
set -euo pipefail

# Keep package selection consistent to reuse compiled dependencies.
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
    -p codex-prompts
    -p codex-tui
    -p codex-chat-tools
    -p codex-child-policy
    -p codex-cli-replacement
    -p codex-compaction-policy
    -p codex-credential-policy
    -p codex-daemon-cutover
    -p codex-daemon-lifecycle
    -p codex-daemon-updates
    -p codex-emoji-completion
    -p codex-handoff-policy
    -p codex-image-preview
    -p codex-input-dispatch
    -p codex-mcp-commands
    -p codex-mcp-routing
    -p codex-offline-input
    -p codex-pane-policy
    -p codex-prompt-suggestions
    -p codex-provider-catalog
    -p codex-provider-config
    -p codex-provider-history
    -p codex-provider-request
    -p codex-push-links
    -p codex-push-policy
    -p codex-question-policy
    -p codex-reconnect-policy
    -p codex-recovery-policy
    -p codex-release-policy
    -p codex-release-status
    -p codex-request-admission
    -p codex-restart-policy
    -p codex-session-fork-policy
    -p codex-settings
    -p codex-side-chat-policy
    -p codex-status-format
    -p codex-suggestion-input
    -p codex-suggestion-policy
    -p codex-suggestion-state
    -p codex-suspension-policy
    -p codex-terminal-drop
    -p codex-terminal-resume
    -p codex-title-history
    -p codex-title-policy
    -p codex-tool-output-json
    -p codex-tool-policy
    -p codex-transcript-format
    -p codex-turn-evidence
    -p codex-turn-recovery
    -p codex-turn-stream
    -p codex-update-receipts
    -p codex-app-server
    -p codex-app-server-daemon
    -p codex-app-server-transport
    -p codex-protocol
    -p codex-core
    -p codex-thread-store
    -p codex-shell-command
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

python3 ../fork/keymap_snapshots.py "${BUILD_ARGS[@]}"

cargo test "${BUILD_ARGS[@]}" --test app_server --test provider_environment --test remote_board -- ag_ --color never
