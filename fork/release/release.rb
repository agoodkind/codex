#!/usr/bin/env ruby

# [ag] Publish fork revisions and report the build status.
require "digest"
require "json"
require "open3"

module Release
  TARGET = "aarch64-apple-darwin"
  ARCHIVE = "codex-#{TARGET}.tar.gz"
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

  def check_main
    head = capture("gh", "api", "repos/agoodkind/codex/commits/main", "--jq", ".sha")
    raise "The release commit differs from main" unless head == ENV.fetch("GITHUB_SHA")
  end

  def prepare
    check_main
    pages = capture("gh", "api", "--paginate", "--slurp", "repos/agoodkind/codex/releases?per_page=100")
    tags = JSON.parse(pages).flatten.map { |release| release.fetch("tag_name") }
    revision = next_revision(upstream, tags)
    File.open(ENV.fetch("GITHUB_OUTPUT"), "a") { |file| file.puts "revision=#{revision}" }
    status("integrating", "Building #{upstream}+ag.#{revision}")
  end

  def status(state, detail)
    system("fork/status.sh", upstream, state, detail, ENV.fetch("RUN_URL"), exception: true)
  end

  def fork_version(version, revision)
    raise "Expected a positive revision" unless revision.positive?

    "#{version}+ag.#{revision}"
  end

  def manifest(version, revision, digest)
    { upstream: version, revision: revision, tag: "v#{fork_version(version, revision)}", sha256: digest }
  end

  def publish
    check_main
    digest = Digest::SHA256.file(ARCHIVE).hexdigest
    raise "Archive differs from the verified build" unless digest == ENV.fetch("VERIFIED_SHA")

    metadata = manifest(upstream, Integer(ENV.fetch("CODEX_FORK_REVISION")), digest)
    tag = metadata.fetch(:tag)
    File.write("manifest.json", JSON.pretty_generate(metadata) + "\n")
    File.write("SHA256SUMS", "#{digest}  #{ARCHIVE}\n")
    system("gh", "release", "create", tag, ARCHIVE, "manifest.json", "SHA256SUMS",
           "--target", ENV.fetch("GITHUB_SHA"), "--latest", "--title", tag,
           "--notes", "Codex for Apple Silicon. #{ENV.fetch('RUN_URL')}", exception: true)
  end

  def report
    check_main
    jobs = JSON.parse(ENV.fetch("JOBS"))
    if jobs.fetch("publish").fetch("result") == "success"
      tag = "v#{upstream}+ag.#{ENV.fetch('CODEX_FORK_REVISION')}"
      latest = capture("gh", "api", "repos/agoodkind/codex/releases/latest", "--jq", ".tag_name")
      raise "The latest release is #{latest}, expected #{tag}" unless latest == tag

      return status("published", "Published #{tag}")
    end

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
  else abort "Use prepare, publish or report"
  end
end
