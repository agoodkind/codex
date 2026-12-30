#!/usr/bin/env bash
# [ag] Restore and save per-target sccache LRU archives in Cloudflare R2.

set -euo pipefail

readonly RCLONE_VERSION="v1.76.1"
readonly RCLONE_SHA256_LINUX_ARM64="3eef4b7ed3f71f9d8c37ab63939caafb35f61441819bb91c53b4ce5c1181c698"
readonly RCLONE_SHA256_WINDOWS_AMD64="dd427474e0cdb8bf1461c742340c893f153ec7bede92e5c1c80659248ec1dfa8"
readonly RCLONE_SHA256_WINDOWS_ARM64="66b5f01604aa913284689a6b0c1111523c4d8317d47650232cf995a9fe50f805"

require_env() {
  local name="$1"
  if [[ -z "${!name:-}" ]]; then
    echo "Required environment variable ${name} is missing." >&2
    exit 1
  fi
}

configure_rclone_env() {
  require_env "SCCACHE_R2_BUCKET"
  require_env "SCCACHE_R2_ENDPOINT"
  require_env "SCCACHE_R2_ACCESS_KEY_ID"
  require_env "SCCACHE_R2_SECRET_ACCESS_KEY"
  require_env "TARGET"
  require_env "RUNNER_TEMP"

  export RCLONE_CONFIG_R2_TYPE="s3"
  export RCLONE_CONFIG_R2_PROVIDER="Cloudflare"
  export RCLONE_CONFIG_R2_ACCESS_KEY_ID="${SCCACHE_R2_ACCESS_KEY_ID}"
  export RCLONE_CONFIG_R2_SECRET_ACCESS_KEY="${SCCACHE_R2_SECRET_ACCESS_KEY}"
  export RCLONE_CONFIG_R2_ENDPOINT="${SCCACHE_R2_ENDPOINT}"
  export RCLONE_CONFIG_R2_REGION="auto"
  export RCLONE_CONFIG_R2_NO_CHECK_BUCKET="true"
}

rclone_bin_path() {
  local bin_dir="${RUNNER_TEMP}/rclone-bin"
  if [[ "${RUNNER_OS:-}" == "Windows" ]]; then
    printf '%s/rclone.exe\n' "${bin_dir}"
  else
    printf '%s/rclone\n' "${bin_dir}"
  fi
}

ensure_rclone() {
  local bin_path
  bin_path="$(rclone_bin_path)"
  if [[ -x "${bin_path}" ]]; then
    printf '%s\n' "${bin_path}"
    return 0
  fi

  local asset=""
  local expected_sha256=""
  local exe_name="rclone"

  if [[ "${RUNNER_OS:-}" == "Linux" && "${RUNNER_ARCH:-}" == "ARM64" ]]; then
    asset="rclone-${RCLONE_VERSION}-linux-arm64.zip"
    expected_sha256="${RCLONE_SHA256_LINUX_ARM64}"
  elif [[ "${RUNNER_OS:-}" == "Windows" && "${RUNNER_ARCH:-}" == "X64" ]]; then
    asset="rclone-${RCLONE_VERSION}-windows-amd64.zip"
    expected_sha256="${RCLONE_SHA256_WINDOWS_AMD64}"
    exe_name="rclone.exe"
  elif [[ "${RUNNER_OS:-}" == "Windows" && "${RUNNER_ARCH:-}" == "ARM64" ]]; then
    asset="rclone-${RCLONE_VERSION}-windows-arm64.zip"
    expected_sha256="${RCLONE_SHA256_WINDOWS_ARM64}"
    exe_name="rclone.exe"
  else
    echo "Unsupported runner platform for rclone install: RUNNER_OS=${RUNNER_OS:-unset} RUNNER_ARCH=${RUNNER_ARCH:-unset}." >&2
    exit 1
  fi

  local work_dir="${RUNNER_TEMP}/rclone-download"
  local bin_dir="${RUNNER_TEMP}/rclone-bin"
  local zip_path="${work_dir}/${asset}"
  local url="https://github.com/rclone/rclone/releases/download/${RCLONE_VERSION}/${asset}"

  mkdir -p "${work_dir}" "${bin_dir}"
  curl --fail --silent --show-error --location --output "${zip_path}" "${url}"

  local actual_sha256
  actual_sha256="$(sha256sum "${zip_path}" | awk '{print $1}')"
  if [[ "${actual_sha256}" != "${expected_sha256}" ]]; then
    echo "SHA-256 mismatch for ${asset}: expected ${expected_sha256}, got ${actual_sha256}." >&2
    exit 1
  fi

  unzip -q -o "${zip_path}" -d "${work_dir}"
  local extracted_dir="${work_dir}/${asset%.zip}"
  cp "${extracted_dir}/${exe_name}" "${bin_path}"
  chmod +x "${bin_path}"
  rm -rf "${work_dir}"

  printf '%s\n' "${bin_path}"
}

sccache_dir_path() {
  if [[ -n "${SCCACHE_DIR:-}" ]]; then
    printf '%s\n' "${SCCACHE_DIR}"
  else
    printf '%s/.cache/sccache\n' "${HOME}"
  fi
}

restore_cache() {
  local rclone_bin
  rclone_bin="$(ensure_rclone)"

  local archive_name="sccache-${TARGET}.tar"
  local remote_path="r2:${SCCACHE_R2_BUCKET}/${archive_name}"
  local sccache_dir
  sccache_dir="$(sccache_dir_path)"
  local archive_path="${RUNNER_TEMP}/${archive_name}"

  mkdir -p "${sccache_dir}"

  local listing
  listing="$("${rclone_bin}" lsf --files-only --max-depth 1 --include "${archive_name}" "r2:${SCCACHE_R2_BUCKET}")"
  if [[ -z "${listing}" ]]; then
    echo "R2 does not contain ${remote_path}. The build will start with an empty cache."
    return 0
  fi

  echo "Restoring ${remote_path} into ${sccache_dir}."
  "${rclone_bin}" copyto \
    --multi-thread-streams 8 \
    --multi-thread-cutoff 64M \
    "${remote_path}" \
    "${archive_path}"

  tar -C "${sccache_dir}" -xf "${archive_path}"
  rm -f "${archive_path}"
  echo "Restored R2 sccache archive for ${TARGET}."
}

save_cache() {
  local rclone_bin
  rclone_bin="$(ensure_rclone)"

  local archive_name="sccache-${TARGET}.tar"
  local remote_path="r2:${SCCACHE_R2_BUCKET}/${archive_name}"
  local sccache_dir
  sccache_dir="$(sccache_dir_path)"
  local archive_path="${RUNNER_TEMP}/${archive_name}"

  if [[ ! -d "${sccache_dir}" ]]; then
    echo "The sccache directory does not exist at ${sccache_dir}." >&2
    exit 1
  fi

  echo "Archiving ${sccache_dir} to ${archive_path}."
  tar -C "${sccache_dir}" -cf "${archive_path}" .

  local size_bytes
  size_bytes="$(wc -c < "${archive_path}")"
  echo "Uploading ${size_bytes} bytes to ${remote_path}."
  "${rclone_bin}" copyto \
    --s3-chunk-size 100M \
    --s3-upload-concurrency 4 \
    "${archive_path}" \
    "${remote_path}"

  rm -f "${archive_path}"
  echo "Saved R2 sccache archive for ${TARGET}."
}

main() {
  if [[ "$#" -ne 1 ]]; then
    echo "Usage: $0 <restore|save>" >&2
    exit 1
  fi

  configure_rclone_env

  local command="$1"
  if [[ "${command}" == "restore" ]]; then
    restore_cache
  elif [[ "${command}" == "save" ]]; then
    save_cache
  else
    echo "Unknown command ${command}. Expected restore or save." >&2
    exit 1
  fi
}

main "$@"
