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
)

exec uv run --project ../fork --locked python ../fork/test_packages.py "${BUILD_ARGS[@]}"
