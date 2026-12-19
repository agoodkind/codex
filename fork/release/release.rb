#!/usr/bin/env ruby

# [ag] Check fork versions, package metadata, and release results.
require "digest"
require "json"
require "open3"

module Release
  TARGET = "aarch64-apple-darwin"
  ARCHIVE = "codex-#{TARGET}.tar.gz"
  LINUX = %w[
    x86_64-unknown-linux-musl
    aarch64-unknown-linux-musl
  ].freeze
  TAG = /\Av(?<upstream>\d+\.\d+\.\d+)\+ag\.(?<revision>[1-9]\d*)\z/
  WORKSPACE = "codex-rs/Cargo.toml"

  module_function

  def capture(*command)
    output, status = Open3.capture2(*command)
    raise "#{command.first} failed with #{status}" unless status.success?

    output.strip
  end

  def upstream
    manifest = File.read(File.join(__dir__, "../..", WORKSPACE))
    workspace = manifest.split("[workspace.package]").fetch(1)
    package = workspace.split(/^\[/).first
    version = package[/^version = "(\d+\.\d+\.\d+)"$/, 1]
    raise "Set a stable workspace version in #{WORKSPACE}" unless version

    version
  end

  def prepare
    base = upstream
    latest = TAG.match(ENV.fetch("LATEST_TAG"))
    raise "Expected a fork release tag" unless latest

    revision = 1
    revision += Integer(latest[:revision]) if latest[:upstream] == base
    version = "#{base}+ag.#{revision}"
    output("version", version)
    status("integrating", "Building #{version}", base)
  end

  def build_tag
    version = ENV.fetch("CODEX_RELEASE_VERSION")
    tag = TAG.match("v#{version}")
    raise "Invalid fork version #{version}" unless tag
    raise "Expected a fork release of #{upstream}" unless tag[:upstream] == upstream

    tag
  end

  def build_version
    build_tag[0].delete_prefix("v")
  end

  def manifest
    tag = build_tag
    digest = ENV.fetch("VERIFIED_SHA")
    sums = ["#{digest}  #{ARCHIVE}"]

    linux = LINUX.to_h do |target|
      archive = "codex-#{target}.tar.gz"
      signature = "#{archive}.sigstore"
      raise "Missing signature for #{archive}" unless File.size?(signature)

      architecture = target.split("-").first.upcase
      sha = ENV.fetch("VERIFIED_SHA_#{architecture}")
      sums << "#{sha}  #{archive}"
      [target, sha]
    end

    metadata = {
      upstream: tag[:upstream],
      revision: Integer(tag[:revision]),
      tag: tag[0],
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

  def failed_stages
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

    raise "Missing failed release stage" if failures.empty?

    failures.join(", ")
  end

  def report
    if ENV.fetch("RELEASE_RESULT") == "success"
      return status("published", nil, lookup: "releases/latest")
    end

    status("blocked", "Release failed during #{failed_stages}")
  end

  def test_version
    File.open(ENV.fetch("GITHUB_ENV"), "a") do |file|
      file.puts "CODEX_RELEASE_VERSION=#{upstream}+ag.1"
    end
  end
end

if $PROGRAM_NAME == __FILE__
  case ARGV.fetch(0)
  when "prepare"
    Release.prepare
  when "manifest"
    Release.manifest
  when "report"
    Release.report
  when "test-version"
    Release.test_version
  else
    abort "Use prepare, manifest, report, or test-version"
  end
end
