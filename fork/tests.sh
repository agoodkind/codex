#!/usr/bin/env bash
# [ag] Run ag_ Rust tests or compare passing test names against the integration pull request base commit.
set -euo pipefail

: "${RUNNER_TEMP:?Set RUNNER_TEMP to the runner temporary directory}"
readonly RESULTS="$RUNNER_TEMP/fork-tests.log"

case "${1:?Specify run or compare}" in
    run)
        : "${V8_PATCH:?Run fork/cross/refresh.sh first}"
        cargo test --config "$V8_PATCH" --locked --profile dev-small \
            -p codex-utils-cli -p codex-config -p codex-tui -p codex-app-server -p codex-app-server-daemon \
            --lib -- ::ag_ --color never 2>&1 | tee "$RESULTS"
        ;;
    compare)
        : "${BASE_SHA:?Set BASE_SHA to the integration PR base commit}"
        gh run list --workflow fork-check.yml --branch main --event push --commit "$BASE_SHA" \
            --status success --limit 1 --json databaseId --jq '.[0].databaseId' > "$RUNNER_TEMP/base-run"
        if ! read -r run_id < "$RUNNER_TEMP/base-run" || [[ ! "$run_id" =~ ^[0-9]+$ ]]; then
            echo "Wait for Fork tests to pass on main at $BASE_SHA, then rerun this check." >&2
            exit 1
        fi
        gh run view "$run_id" --log > "$RUNNER_TEMP/base-tests.log"
        rustc --edition=2024 ../fork/compare_tests.rs -o "$RUNNER_TEMP/compare-tests"
        "$RUNNER_TEMP/compare-tests" "$RUNNER_TEMP/base-tests.log" "$RESULTS"
        ;;
    *)
        echo "Specify run or compare." >&2
        exit 1
        ;;
esac
