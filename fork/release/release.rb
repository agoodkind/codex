#!/usr/bin/env ruby

# [ag] Prepare fork versions, package metadata, and release results.
require "digest"
require "json"

module Release
  TARGET = "aarch64-apple-darwin"
  ARCHIVE = "codex-#{TARGET}.tar.gz"
  IMAGE = "codex-#{TARGET}.dmg"
  LINUX = %w[
    x86_64-unknown-linux-musl
    aarch64-unknown-linux-musl
  ].freeze
  WINDOWS = %w[
    x86_64-pc-windows-msvc
    aarch64-pc-windows-msvc
  ].freeze
  REVISION_SEPARATOR = "+ag."
  WORKSPACE = "codex-rs/Cargo.toml"

  module_function

  def run(*command)
    system(*command, exception: true)
  end

  def upstream(path = File.join(__dir__, "../..", WORKSPACE))
    manifest = File.read(path)
    workspace = manifest.split("[workspace.package]").fetch(1)
    package = workspace.split(/^\[/).first
    package[/^version = "([^"]+)"$/, 1]
  end

  def fork_version(base, revision)
    "#{base}#{REVISION_SEPARATOR}#{revision}"
  end

  def prepare
    base = upstream
    latest, previous_revision = ENV.fetch("LATEST_TAG").split(REVISION_SEPARATOR, 2)
    revision = 1
    revision += Integer(previous_revision) if latest == "v#{base}"

    version = fork_version(base, revision)
    output("upstream", base)
    output("version", version)
    status("integrating", "Building #{version}", base)
  end

  def build_version
    ENV.fetch("CODEX_RELEASE_VERSION")
  end

  def checksum
    target = ENV.fetch("TARGET")
    ext = ENV.fetch("ARCHIVE_EXT", "tar.gz")
    architecture = target.split("-").first
    output(architecture, Digest::SHA256.file("codex-#{target}.#{ext}").hexdigest)
  end

  def checksums(targets, prefix)
    targets.to_h do |target|
      architecture = target.split("-").first.upcase
      [target, ENV.fetch("#{prefix}_#{architecture}")]
    end
  end

  def manifest
    version = build_version
    base, revision = version.split(REVISION_SEPARATOR, 2)
    digest = ENV.fetch("VERIFIED_SHA")
    linux = checksums(LINUX, "VERIFIED_SHA")
    windows = checksums(WINDOWS, "WINDOWS_SHA")
    image = ENV.fetch("DMG_SHA")
    sums = ["#{digest}  #{ARCHIVE}", "#{image}  #{IMAGE}"]
    linux.each do |target, sha|
      sums << "#{sha}  codex-#{target}.tar.gz"
    end
    windows.each do |target, sha|
      sums << "#{sha}  codex-#{target}.zip"
    end

    metadata = {
      upstream: base,
      revision: Integer(revision),
      tag: "v#{version}",
      sha256: digest,
      dmg_sha256: image,
      linux: linux,
      windows: windows
    }
    File.write("manifest.json", JSON.pretty_generate(metadata) + "\n")
    File.write("SHA256SUMS", sums.join("\n") + "\n")
  end

  def output(key, value)
    File.open(ENV.fetch("GITHUB_OUTPUT"), "a") do |file|
      file.puts "#{key}=#{value}"
    end
  end

  def status(
    state,
    detail,
    base,
    commit: ENV.fetch("RELEASE_COMMIT"),
    lookup: "commits/#{commit}/pulls"
  )
    update = {
      upstream: base,
      state: state,
      detail: detail,
      url: ENV.fetch("RUN_URL"),
      commit: commit,
      lookup: lookup,
      run: ENV["RELEASE_RUN_ID"],
      startedAt: ENV["RELEASE_STARTED_AT"]
    }

    output("update", JSON.generate(update))
  end

  def failure_detail
    jobs = JSON.parse(ENV.fetch("RELEASE_JOBS")).fetch("jobs")
    failures = []

    jobs.each do |job|
      next if %w[success skipped neutral].include?(job.fetch("conclusion"))

      steps = job.fetch("steps", [])
      failed_step = steps.find { |step| step["conclusion"] == "failure" }
      stage = job.fetch("name")
      step_name = failed_step&.fetch("name")
      stage = "#{stage} / #{step_name}" unless step_name.nil?
      failures << stage
    end

    return "Release failed" if failures.empty?

    "Release failed during #{failures.join(', ')}"
  end

  def report
    base = upstream(ENV.fetch("RELEASE_MANIFEST"))
    if ENV.fetch("RELEASE_RESULT") == "success"
      return status("published", nil, base, lookup: "releases/latest")
    end

    status("blocked", failure_detail, base)
  end

  def test_version
    File.open(ENV.fetch("GITHUB_ENV"), "a") do |file|
      file.puts "CODEX_RELEASE_VERSION=#{fork_version(upstream, 1)}"
    end
  end
end

if $PROGRAM_NAME == __FILE__
  case ARGV.fetch(0)
  when "prepare"
    Release.prepare
  when "checksum"
    Release.checksum
  when "manifest"
    Release.manifest
  when "report"
    Release.report
  when "test-version"
    Release.test_version
  end
end
