#!/usr/bin/env ruby

# [ag] Prepare fork versions, package metadata, and release results.
require "digest"
require "json"

module Release
  TARGET = "aarch64-apple-darwin"
  ARCHIVE = "codex-#{TARGET}.tar.gz"
  LINUX = %w[
    x86_64-unknown-linux-musl
    aarch64-unknown-linux-musl
  ].freeze
  REVISION_SEPARATOR = "+ag."
  WORKSPACE = File.expand_path("../../codex-rs/Cargo.toml", __dir__)
  WORKSPACE_VERSION = /^(\[workspace\.package\]\nversion = ")(\d+\.\d+\.\d+)(?:\+ag\.[1-9]\d*)?"$/

  module_function

  def run(*command)
    system(*command, exception: true)
  end

  def upstream
    File.read(WORKSPACE)[WORKSPACE_VERSION, 2]
  end

  def configure_workspace
    version = build_version
    base, revision = version.split(REVISION_SEPARATOR, 2)
    raise "Workspace and fork release differ" unless base == upstream
    raise "Expected a positive fork revision" unless revision&.match?(/\A[1-9]\d*\z/)

    manifest = File.read(WORKSPACE)
    File.write(WORKSPACE, manifest.sub(WORKSPACE_VERSION) { %(#{Regexp.last_match(1)}#{version}") })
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
    architecture = target.split("-").first
    output(architecture, Digest::SHA256.file("codex-#{target}.tar.gz").hexdigest)
  end

  def manifest
    version = build_version
    base, revision = version.split(REVISION_SEPARATOR, 2)
    digest = ENV.fetch("VERIFIED_SHA")
    sums = ["#{digest}  #{ARCHIVE}"]

    linux = LINUX.to_h do |target|
      archive = "codex-#{target}.tar.gz"
      architecture = target.split("-").first.upcase
      sha = ENV.fetch("VERIFIED_SHA_#{architecture}")
      sums << "#{sha}  #{archive}"
      [target, sha]
    end

    metadata = {
      upstream: base,
      revision: Integer(revision),
      tag: "v#{version}",
      sha256: digest,
      linux: linux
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
    base = upstream,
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
    if ENV.fetch("RELEASE_RESULT") == "success"
      return status("published", nil, lookup: "releases/latest")
    end

    status("blocked", failure_detail)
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
  when "workspace"
    Release.configure_workspace
  end
end
