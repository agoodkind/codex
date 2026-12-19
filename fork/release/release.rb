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

  def api(path, *options)
    capture(
      "gh",
      "api",
      "repos/agoodkind/codex/#{path}",
      *options
    )
  end

  def workspace_manifest
    # Status reports can run after another commit merges.
    if ENV.key?("RELEASE_RUN_ID")
      commit = ENV.fetch("RELEASE_COMMIT")
      return api(
        "contents/#{WORKSPACE}?ref=#{commit}",
        "--header",
        "Accept: application/vnd.github.raw+json"
      )
    end

    File.read(File.join(__dir__, "../..", WORKSPACE))
  end

  def upstream
    workspace = workspace_manifest.split("[workspace.package]").fetch(1)
    package = workspace.split(/^\[/).first
    version = package[/^version = "(\d+\.\d+\.\d+)"$/, 1]
    raise "Set a stable workspace version in #{WORKSPACE}" unless version

    version
  end

  def next_revision(version, tags)
    current = Gem::Version.new(version)
    latest = 0

    tags.each do |tag|
      match = TAG.match(tag)
      next unless match

      base, revision = match.captures
      if Gem::Version.new(base) > current
        raise "Refusing to replace #{tag} with older upstream #{version}"
      end
      next unless base == version

      latest = [latest, Integer(revision)].max
    end

    latest + 1
  end

  def compare(base, head)
    api(
      "compare/#{base}...#{head}",
      "--jq",
      ".status"
    )
  end

  def check_release_commit(commit: ENV.fetch("GITHUB_SHA"), published: false)
    history = compare(commit, "main")
    unless %w[ahead identical].include?(history)
      raise "Cannot release #{commit} outside the history of main"
    end

    latest = api(
      "releases/latest",
      "--jq",
      ".tag_name"
    )
    if published
      raise "Unexpected release tag #{latest}" unless release_tag(latest)
      relation = compare(latest, commit)
      raise "#{latest} does not point to #{commit}" unless relation == "identical"

      return latest
    end

    return if compare(latest, commit) == "ahead"

    raise "Release commit #{commit} must follow #{latest}"
  end

  def prepare
    check_release_commit
    tags = api(
      "releases?per_page=100",
      "--paginate",
      "--jq",
      ".[].tag_name"
    )
    base = upstream
    revision = next_revision(base, tags.lines(chomp: true))

    version = "#{base}+ag.#{revision}"
    output("version", version)
    status("integrating", "Building #{version}", base)
  end

  def release_tag(tag)
    match = TAG.match(tag)
    return unless match
    return unless match[:upstream] == upstream

    match
  end

  def build_tag
    version = ENV.fetch("CODEX_RELEASE_VERSION")
    match = release_tag("v#{version}")
    raise "CODEX_RELEASE_VERSION must be a fork release of #{upstream}" unless match

    match
  end

  def build_version
    build_tag[0].delete_prefix("v")
  end

  def manifest
    check_release_commit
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

  def status(state, detail, base = upstream)
    commit = ENV.fetch("RELEASE_COMMIT")
    update = {
      upstream: base,
      state: state,
      detail: detail,
      url: ENV.fetch("RUN_URL"),
      commit: commit,
      run: ENV["RELEASE_RUN_ID"],
      startedAt: ENV["RELEASE_STARTED_AT"]
    }
    update[:lookup] = "commits/#{commit}/pulls" unless state == "published"

    output("update", JSON.generate(update))
  end

  def failed_stages(endpoint, attempt)
    response = api("#{endpoint}/attempts/#{attempt}/jobs?per_page=100")
    jobs = JSON.parse(response).fetch("jobs")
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
    run_id = Integer(ENV.fetch("RELEASE_RUN_ID"))
    attempt = Integer(ENV.fetch("RELEASE_ATTEMPT"))
    commit = ENV.fetch("RELEASE_COMMIT")
    endpoint = "actions/runs/#{run_id}"
    run = JSON.parse(api(endpoint))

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
    failures = failed_stages(endpoint, attempt)
    status("blocked", "Release failed during #{failures}")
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
