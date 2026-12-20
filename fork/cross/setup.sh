#!/usr/bin/env bash
# [ag] Prepare OSXCross for subsequent Cargo steps on Linux ARM64.
set -euo pipefail

readonly OSXCROSS_REVISION=b33c43447090a204d16faa54b0cbeccd063b8c5c
readonly OSXCROSS="$RUNNER_TEMP/osxcross"
readonly SDK=MacOSX15.5.sdk

download() {
    local url=$1 destination=$2 checksum=$3
    curl --fail --location --retry 3 --output "$destination" "$url"
    sha256sum --check - <<< "$checksum  $destination"
}

sudo apt-get update
sudo apt-get install -y --no-install-recommends clang-18 llvm-18 lld-18 cpio
export PATH="/usr/lib/llvm-18/bin:$PATH"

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

{
    echo "/usr/lib/llvm-18/bin"
    echo "$OSXCROSS/target/bin"
} >> "$GITHUB_PATH"
echo "SDKROOT=$OSXCROSS/target/SDK/$SDK" >> "$GITHUB_ENV"
