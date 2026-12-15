#!/usr/bin/env bash
# [ag] Cross-compile the Mac CLI on Linux with OSXCross.
set -euo pipefail

: "${CODEX_FORK_TEAM_ID:?Set CODEX_FORK_TEAM_ID to the Apple signing team ID}"
: "${CODEX_FORK_REVISION:?Set CODEX_FORK_REVISION to the release revision}"
: "${RUNNER_TEMP:?Set RUNNER_TEMP to the runner temporary directory}"
: "${V8_PATCH:?Run fork/cross/refresh.sh in an earlier workflow step}"
: "${GITHUB_STEP_SUMMARY:?Set GITHUB_STEP_SUMMARY to the job summary file}"

readonly OSXCROSS_REVISION=b33c43447090a204d16faa54b0cbeccd063b8c5c
readonly OSXCROSS="$RUNNER_TEMP/osxcross"
readonly SDK=MacOSX15.5.sdk
readonly TARGET=aarch64-apple-darwin

download() {
    local url=$1 destination=$2 checksum=$3
    curl --fail --location --retry 3 --output "$destination" "$url"
    sha256sum --check - <<< "$checksum  $destination"
}

sudo apt-get update
sudo apt-get install -y --no-install-recommends clang-18 llvm-18 lld-18 cpio
export PATH="/usr/lib/llvm-18/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=14.0

mkdir "$OSXCROSS"
(
    cd "$OSXCROSS"
    download "https://codeload.github.com/tpoechtrager/osxcross/tar.gz/$OSXCROSS_REVISION" \
        osxcross.tar.gz 7407e98f45cd71bff6cb079a9a8d5fab31b9f9fbd483ea4d5a54f6aba9660196
    tar -xzf osxcross.tar.gz --strip-components=1
    download "https://github.com/joseluisq/macosx-sdks/releases/download/15.5/$SDK.tar.xz" \
        "tarballs/$SDK.tar.xz" c15cf0f3f17d714d1aa5a642da8e118db53d79429eb015771ba816aa7c6c1cbd
    UNATTENDED=1 BUILD_FLAVOR=llvm ENABLE_REPLACEMENT_LIPO=0 ENABLE_ARCHS=arm64 \
        DEFAULT_DEPLOYMENT_TARGET="$MACOSX_DEPLOYMENT_TARGET" ./build.sh
)

export PATH="$OSXCROSS/target/bin:$PATH"
export SDKROOT="$OSXCROSS/target/SDK/$SDK"
export CC_aarch64_apple_darwin=arm64-apple-darwin24.5-clang
export CXX_aarch64_apple_darwin=arm64-apple-darwin24.5-clang++
export AR_aarch64_apple_darwin=llvm-ar
export RANLIB_aarch64_apple_darwin=llvm-ranlib
export CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER="$CC_aarch64_apple_darwin"

cd codex-rs
rustup target add "$TARGET"
# Cargo reads CARGO_LOG before it starts sccache, which hashes the variable.
# The release binary stores only a debug map to runner object files that the job
# discards. Skip line tables to lower ThinLTO memory and time.
readonly BUILD_ARGS=(
    --config "$V8_PATCH" --locked --release --timings
    --config 'env.CARGO_LOG.value=""' --config env.CARGO_LOG.force=true
    --config 'profile.release.debug="none"'
    --target "$TARGET" --package codex-cli
)
readonly METRICS="$RUNNER_TEMP/build-metrics.md"
read -r _ MEMORY_KIB _ < <(grep MemTotal /proc/meminfo)
{
    echo "Runner: $(nproc) CPUs, $MEMORY_KIB KiB memory"
    echo
    echo "| Phase | Wall time | Peak process memory | CPU use |"
    echo "| --- | --- | --- | --- |"
} > "$METRICS"

measure() {
    local row_format=$1
    shift
    /usr/bin/time --append --output "$METRICS" --format "$row_format" "$@"
}

# Four concurrent Rust compilers exhausted 16 GB while compiling the CLI.
# The sccache server runs cacheable compiles outside this process tree, and time
# cannot measure their memory or CPU use.
measure "| Dependencies (2 jobs) | %e s | not measured | not measured |" \
    cargo build --jobs 2 "${BUILD_ARGS[@]}" --lib
# Rustc runs one ThinLTO job per Cargo job token for the codex binary, the only
# remaining unit, so give it every runner core.
measure "| codex binary ($(nproc) jobs) | %e s | %M KiB | %P |" \
    cargo build --jobs "$(nproc)" "${BUILD_ARGS[@]}" --bin codex
tee -a "$GITHUB_STEP_SUMMARY" < "$METRICS"
llvm-lipo "target/$TARGET/release/codex" -verify_arch arm64
install -Dm755 "target/$TARGET/release/codex" ../cli/bin/codex
