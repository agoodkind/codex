#!/usr/bin/env ruby

# [ag] Publish fork revisions and report the build status.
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
    workspace = File.read(File.join(__dir__, "../../codex-rs/Cargo.toml")).split("[workspace.package]").fetch(1)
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

  def check_release_commit(published_tag: nil)
    commit = ENV.fetch("GITHUB_SHA")
    unless %w[ahead identical].include?(compare(commit, "main"))
      raise "Cannot release #{commit} outside the history of main"
    end

    latest = capture("gh", "api", "repos/agoodkind/codex/releases/latest", "--jq", ".tag_name")
    if published_tag
      raise "The latest release is #{latest}, expected #{published_tag}" unless latest == published_tag
      raise "#{latest} does not point to #{commit}" unless compare(latest, commit) == "identical"
      return
    end

    raise "Release commit #{commit} must follow #{latest}" unless compare(latest, commit) == "ahead"
  end

  def prepare
    check_release_commit
    pages = capture("gh", "api", "--paginate", "--slurp", "repos/agoodkind/codex/releases?per_page=100")
    tags = JSON.parse(pages).flatten.map { |release| release.fetch("tag_name") }
    base = upstream
    version = fork_version(base, next_revision(base, tags))
    File.open(ENV.fetch("GITHUB_OUTPUT"), "a") { |file| file.puts "version=#{version}" }
    status("integrating", "Building #{version}")
  end

  def status(state, detail)
    system("fork/status.sh", upstream, state, detail, ENV.fetch("RUN_URL"), exception: true)
  end

  def fork_version(version, revision)
    raise "Expected a positive revision" unless revision.positive?

    "#{version}+ag.#{revision}"
  end

  def build_version
    version = ENV.fetch("CODEX_RELEASE_VERSION")
    tag = TAG.match("v#{version}")
    raise "CODEX_RELEASE_VERSION must be a fork release of #{upstream}" unless tag && tag[1] == upstream

    version
  end

  def manifest(version, digest)
    tag = TAG.match("v#{version}")
    { upstream: tag[1], revision: Integer(tag[2]), tag: tag[0], sha256: digest }
  end

  def test_version
    File.open(ENV.fetch("GITHUB_ENV"), "a") do |file|
      file.puts "CODEX_RELEASE_VERSION=#{fork_version(upstream, 1)}"
    end
  end

  def publish
    check_release_commit
    digest = Digest::SHA256.file(ARCHIVE).hexdigest
    raise "Archive differs from the verified build" unless digest == ENV.fetch("VERIFIED_SHA")

    metadata = manifest(build_version, digest)
    assets = [ARCHIVE]
    sums = ["#{digest}  #{ARCHIVE}"]
    metadata[:linux] = LINUX.to_h do |target|
      archive = "codex-#{target}.tar.gz"
      sha = Digest::SHA256.file(archive).hexdigest
      key = "VERIFIED_SHA_#{target.split('-').first.upcase}"
      raise "#{archive} differs from the verified build" unless sha == ENV.fetch(key)

      signature = "#{archive}.sigstore"
      raise "Missing signature for #{archive}" unless File.size?(signature)

      assets.push(archive, signature)
      sums << "#{sha}  #{archive}"
      [target, sha]
    end
    tag = metadata.fetch(:tag)
    File.write("manifest.json", JSON.pretty_generate(metadata) + "\n")
    File.write("SHA256SUMS", sums.join("\n") + "\n")
    system("gh", "release", "create", tag, *assets, "manifest.json", "SHA256SUMS",
           "--target", ENV.fetch("GITHUB_SHA"), "--latest", "--title", tag,
           "--notes", "Codex for Apple silicon and Linux (x86-64 and ARM64). #{ENV.fetch('RUN_URL')}", exception: true)
  end

  def report
    jobs = JSON.parse(ENV.fetch("JOBS"))
    if jobs.fetch("publish").fetch("result") == "success"
      tag = "v#{build_version}"
      check_release_commit(published_tag: tag)

      return status("published", "Published #{tag}")
    end

    check_release_commit
    stages = jobs.select { |_, job| %w[failure cancelled].include?(job.fetch("result")) }
    raise "Missing failed release stage" if stages.empty?

    failures = stages.map do |name, job|
      stage = job.dig("outputs", "stage")
      next name if stage.to_s.empty?

      stage
    end
    status("blocked", "Release failed during #{failures.join(', ')}")
  end
end

if $PROGRAM_NAME == __FILE__
  case ARGV.fetch(0)
  when "prepare" then Release.prepare
  when "publish" then Release.publish
  when "report" then Release.report
  when "test-version" then Release.test_version
  else abort "Use prepare, publish, report, or test-version"
  end
end
