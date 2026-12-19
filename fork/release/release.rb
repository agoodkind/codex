#!/usr/bin/env ruby

# [ag] Check fork versions, package metadata, and release results.
require "digest"
require "json"
require "open3"

module Release
  TARGET = "aarch64-apple-darwin"
  ARCHIVE = "codex-#{TARGET}.tar.gz"
  LINUX = %w[x86_64-unknown-linux-musl aarch64-unknown-linux-musl].freeze
  TAG = /\Av(\d+\.\d+\.\d+)\+ag\.([1-9]\d*)\z/

  module_function

  def capture(*command)
    output, status = Open3.capture2(*command)
    raise "#{command.first} failed with #{status}" unless status.success?

    output.strip
  end

  def upstream
    manifest = if ENV.key?("RELEASE_RUN_ID")
                 capture("gh", "api", "-H", "Accept: application/vnd.github.raw+json",
                         "repos/agoodkind/codex/contents/codex-rs/Cargo.toml?ref=#{ENV.fetch('RELEASE_COMMIT')}")
               else
                 File.read(File.join(__dir__, "../../codex-rs/Cargo.toml"))
               end
    workspace = manifest.split("[workspace.package]").fetch(1)
    version = workspace.split(/^\[/).first[/^version = "(\d+\.\d+\.\d+)"$/, 1]
    raise "Set a stable workspace version in codex-rs/Cargo.toml" unless version

    version
  end

  def next_revision(version, tags)
    latest = 0
    tags.each do |tag|
      match = TAG.match(tag)
      next unless match

      if Gem::Version.new(match[1]) > Gem::Version.new(version)
        raise "Refusing to replace #{tag} with older upstream #{version}"
      end
      next unless match[1] == version

      latest = [latest, match[2].to_i].max
    end
    latest + 1
  end

  def compare(base, head)
    capture("gh", "api", "repos/agoodkind/codex/compare/#{base}...#{head}", "--jq", ".status")
  end

  def check_release_commit(commit: ENV.fetch("GITHUB_SHA"), published: false)
    unless %w[ahead identical].include?(compare(commit, "main"))
      raise "Cannot release #{commit} outside the history of main"
    end

    latest = capture("gh", "api", "repos/agoodkind/codex/releases/latest", "--jq", ".tag_name")
    if published
      match = TAG.match(latest)
      raise "Unexpected release tag #{latest}" unless match && match[1] == upstream
      raise "#{latest} does not point to #{commit}" unless compare(latest, commit) == "identical"

      return latest
    end

    raise "Release commit #{commit} must follow #{latest}" unless compare(latest, commit) == "ahead"
  end

  def prepare
    check_release_commit
    tags = capture("gh", "api", "--paginate", "repos/agoodkind/codex/releases?per_page=100",
                   "--jq", ".[].tag_name")
    base = upstream
    revision = next_revision(base, tags.lines(chomp: true))
    File.open(ENV.fetch("GITHUB_OUTPUT"), "a") do |file|
      file.puts "upstream=#{base}"
      file.puts "version=#{base}+ag.#{revision}"
    end
  end

  def build_version
    version = ENV.fetch("CODEX_RELEASE_VERSION")
    tag = TAG.match("v#{version}")
    raise "CODEX_RELEASE_VERSION must be a fork release of #{upstream}" unless tag && tag[1] == upstream

    version
  end

  def manifest
    check_release_commit
    tag = "v#{build_version}"
    base, revision = TAG.match(tag).captures
    digest = ENV.fetch("VERIFIED_SHA")
    sums = ["#{digest}  #{ARCHIVE}"]
    linux = LINUX.to_h do |target|
      archive = "codex-#{target}.tar.gz"
      raise "Missing signature for #{archive}" unless File.size?("#{archive}.sigstore")

      sha = ENV.fetch("VERIFIED_SHA_#{target.split('-').first.upcase}")
      sums << "#{sha}  #{archive}"
      [target, sha]
    end
    metadata = { upstream: base, revision: Integer(revision), tag: tag, sha256: digest, linux: linux }
    File.write("manifest.json", JSON.pretty_generate(metadata) + "\n")
    File.write("SHA256SUMS", sums.join("\n") + "\n")
  end

  def status(state, detail)
    system("node", "fork/status.mjs", upstream, state, detail, ENV.fetch("RUN_URL"), exception: true)
  end

  def report
    endpoint = "repos/agoodkind/codex/actions/runs/#{Integer(ENV.fetch('RELEASE_RUN_ID'))}"
    attempt = Integer(ENV.fetch("RELEASE_ATTEMPT"))
    commit = ENV.fetch("RELEASE_COMMIT")
    run = JSON.parse(capture("gh", "api", endpoint))
    return unless run.fetch("event") == "push"
    return unless run.fetch("head_branch") == "main"
    return unless run.fetch("path") == ".github/workflows/fork-release.yml"
    return unless run.fetch("run_attempt") == attempt
    return unless run.fetch("status") == "completed"
    return if run.fetch("conclusion") == "cancelled"
    raise "Unexpected release commit" unless run.fetch("head_sha") == commit

    ENV["RELEASE_STARTED_AT"] = run.fetch("run_started_at")
    if run.fetch("conclusion") == "success"
      tag = check_release_commit(commit: commit, published: true)
      return status("published", "Published #{tag}")
    end

    check_release_commit(commit: commit)
    jobs = JSON.parse(capture("gh", "api", "#{endpoint}/attempts/#{attempt}/jobs?per_page=100")).fetch("jobs")
    failures = []
    jobs.each do |job|
      next if %w[success skipped neutral].include?(job.fetch("conclusion"))

      step = job.fetch("steps", []).find { |item| item["conclusion"] == "failure" }
      failures << [job.fetch("name"), step&.fetch("name")].compact.join(" / ")
    end
    raise "Missing failed release stage" if failures.empty?

    status("blocked", "Release failed during #{failures.join(', ')}")
  end
end

if $PROGRAM_NAME == __FILE__
  case ARGV.fetch(0)
  when "prepare" then Release.prepare
  when "manifest" then Release.manifest
  when "report" then Release.report
  when "test-version"
    File.open(ENV.fetch("GITHUB_ENV"), "a") { |file| file.puts "CODEX_RELEASE_VERSION=#{Release.upstream}+ag.1" }
  else abort "Use prepare, manifest, report, or test-version"
  end
end
