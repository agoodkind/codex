#!/usr/bin/env bash
# [ag] Run ag_ Rust tests or compare passing test names against the integration pull request base commit.
set -euo pipefail

readonly RESULTS_LOG="$RUNNER_TEMP/fork-tests.log"
readonly BASE_LOG="$RUNNER_TEMP/base-tests.log"
readonly COMPARE_BIN="$RUNNER_TEMP/compare-tests"

readonly PACKAGES=(
    codex-utils-cli
    codex-config
    codex-tui
    codex-app-server
    codex-app-server-daemon
    codex-app-server-transport
    codex-protocol
    codex-core
    codex-hooks
    codex-mcp
    codex-rmcp-client
)

run_tests() {
    local cargo_args=(
        --config "$V8_PATCH"
        --locked
        --profile dev-small
    )

    local package
    for package in "${PACKAGES[@]}"; do
        cargo_args+=(-p "$package")
    done

    cargo test "${cargo_args[@]}" --lib -- ::ag_ --color never 2>&1 | tee "$RESULTS_LOG"
}

compare_tests() {
    local run_id
    run_id="$(
        gh run list \
            --workflow fork-check.yml \
            --branch main \
            --event push \
            --commit "$BASE_SHA" \
            --status success \
            --limit 1 \
            --json databaseId \
            --jq '.[0].databaseId // empty'
    )"

    if [[ -z "$run_id" ]]; then
        echo "Wait for Fork tests to pass on main at $BASE_SHA, then rerun this check." >&2
        exit 1
    fi

    gh run view "$run_id" --log > "$BASE_LOG"
    rustc --edition=2024 ../fork/compare_tests.rs -o "$COMPARE_BIN"
    "$COMPARE_BIN" "$BASE_LOG" "$RESULTS_LOG"
}

if [[ "$1" == "run" ]]; then
    run_tests
elif [[ "$1" == "compare" ]]; then
    compare_tests
else
    echo "Unknown command: $1" >&2
    exit 1
fi
