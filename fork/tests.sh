#!/usr/bin/env bash
# [ag] Run fork tests or compare their results with the base commit.
set -euo pipefail

if [[ $# -ne 1 ]]; then
    echo "Usage: $0 run | compare" >&2
    exit 1
fi
: "${RUNNER_TEMP:?Set RUNNER_TEMP to the runner temporary directory.}"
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
    : "${V8_PATCH:?Run fork/cross/refresh.sh to set V8_PATCH.}"
    local cargo_args=(
        --config "$V8_PATCH"
        --locked
        --profile dev-small
    )

    local package
    for package in "${PACKAGES[@]}"; do
        cargo_args+=(-p "$package")
    done

    # Stream Cargo output to CI and save the same output for comparison.
    cargo test "${cargo_args[@]}" --lib -- ::ag_ --color never 2>&1 | tee "$RESULTS_LOG"
}

compare_tests() {
    : "${BASE_SHA:?Set BASE_SHA to the pull request base commit.}"
    local run_file="$RUNNER_TEMP/base-run"
    local run_id
    gh run list \
        --workflow fork-check.yml \
        --branch main \
        --event push \
        --commit "$BASE_SHA" \
        --status success \
        --limit 1 \
        --json databaseId \
        --jq '.[].databaseId' >"$run_file"

    if [[ ! -s "$run_file" ]]; then
        echo "Wait for Fork tests to pass on main at $BASE_SHA, then rerun this check." >&2
        exit 1
    fi
    read -r run_id <"$run_file"
    gh run view "$run_id" --log >"$BASE_LOG"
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
