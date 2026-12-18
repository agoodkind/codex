#!/usr/bin/env bash
# [ag] Run fork tests or compare passing tests across two commits.
set -euo pipefail

: "${RUNNER_TEMP:?Set RUNNER_TEMP to a writable runner directory.}"

readonly RESULTS_LOG="$RUNNER_TEMP/fork-tests.log"
readonly BASE_LOG="$RUNNER_TEMP/base-tests.log"
readonly COMPARE_BIN="$RUNNER_TEMP/compare-tests"

readonly PACKAGES=(
    codex-app-server-protocol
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

    local package
    local cargo_args=(
        --config "$V8_PATCH"
        # Cargo reads CARGO_LOG before it starts sccache, which hashes the variable.
        --config 'env.CARGO_LOG.value=""' --config env.CARGO_LOG.force=true
        --locked
        --profile dev-small
        --timings
    )

    for package in "${PACKAGES[@]}"; do
        cargo_args+=(-p "$package")
    done

    # Show Cargo output during CI and save a copy for comparison.
    cargo test "${cargo_args[@]}" --lib -- ::ag_ --color never 2>&1 |
        tee "$RESULTS_LOG"
}

compare_tests() {
    : "${BASE_SHA:?Set BASE_SHA to a pull request base commit.}"

    local run_file="$RUNNER_TEMP/base-run"
    local job_file="$RUNNER_TEMP/base-job"
    local run_id job_id

    gh run list \
        --workflow fork-check.yml \
        --branch main \
        --event push \
        --commit "$BASE_SHA" \
        --limit 1 \
        --json databaseId \
        --jq '.[].databaseId' > "$run_file"

    if [[ ! -s "$run_file" ]]; then
        echo "Cannot find a Tests push run on main at $BASE_SHA." >&2
        exit 1
    fi

    read -r run_id < "$run_file"
    # [ag] The full suites can still be running when the fork job succeeds.
    gh api "repos/${GH_REPO:?Set GH_REPO}/actions/runs/$run_id/jobs?per_page=100" > "$job_file"
    jq -r --arg name "${FORK_TEST_NAME:?Set FORK_TEST_NAME}" \
        '.jobs[] | select(.name == $name and .conclusion == "success") | .id' \
        "$job_file" > "$RUNNER_TEMP/base-job-id"
    if ! read -r job_id < "$RUNNER_TEMP/base-job-id"; then
        echo "Wait for $FORK_TEST_NAME to pass on main at $BASE_SHA, then rerun this check." >&2
        exit 1
    fi
    # Terminal tests write escape sequences. Only the comparison tool reads this file.
    gh api --allow-escape-sequences "repos/$GH_REPO/actions/jobs/$job_id/logs" > "$BASE_LOG"

    rustc --edition=2024 --test ../fork/compare_tests.rs -o "$COMPARE_BIN-test"
    "$COMPARE_BIN-test"
    rustc --edition=2024 ../fork/compare_tests.rs -o "$COMPARE_BIN"
    "$COMPARE_BIN" "$BASE_LOG" "$RESULTS_LOG"
}

if [[ $# -ne 1 ]]; then
    echo "Usage: $0 run | compare" >&2
    exit 1
fi

if [[ "$1" == "run" ]]; then
    run_tests
elif [[ "$1" == "compare" ]]; then
    compare_tests
else
    echo "Unknown command: $1" >&2
    exit 1
fi
