#!/usr/bin/env ruby

# [ag] Exercise release jobs with an in-memory GitHub history.
require "minitest/autorun"
require "tmpdir"
require_relative "release"
require_relative "linux"

class ReleaseTest < Minitest::Test
  include Release

  def setup
    @history = %w[base first second third]
    @releases = { "v1.0.0+ag.9" => "base" }
    @statuses = []
    @env = ENV.to_hash
    ENV["RUN_URL"] = "https://github.com/agoodkind/codex/actions/runs/1"
  end

  def teardown
    ENV.replace(@env)
  end

  def upstream
    "1.0.0"
  end

  def completed_run(commit, conclusion, jobs)
    ENV["RELEASE_COMMIT"] = commit
    ENV["RELEASE_RUN_ID"] = "1"
    ENV["RELEASE_ATTEMPT"] = "2"
    @run = { event: "push", head_branch: "main", path: ".github/workflows/fork-release.yml",
             head_sha: commit, status: "completed", conclusion: conclusion, run_attempt: 2,
             run_started_at: "2026-12-19T06:00:00Z" }
    @jobs = jobs
  end

  def capture(*command)
    endpoint = command.find { |arg| arg.start_with?("repos/agoodkind/codex/") }
    case endpoint
    when "repos/agoodkind/codex/actions/runs/1"
      JSON.generate(@run)
    when "repos/agoodkind/codex/actions/runs/1/attempts/2/jobs?per_page=100"
      JSON.generate(jobs: @jobs)
    when "repos/agoodkind/codex/releases?per_page=100"
      JSON.generate([@releases.keys.map { |tag| { tag_name: tag } }])
    when "repos/agoodkind/codex/releases/latest"
      @releases.keys.last
    when %r{/compare/(.+)\.\.\.(.+)\z}
      base, head = Regexp.last_match.captures
      base = @releases.fetch(base, base)
      head = @history.last if head == "main"
      return "diverged" unless @history.include?(base)

      return "identical" if base == head
      return "ahead" if @history.index(head) > @history.index(base)

      "behind"
    else
      flunk "Unexpected GitHub request: #{command.inspect}"
    end
  end

  def system(*command, exception:)
    if command.first == "fork/status.sh"
      @statuses << command[2, 2]
      return
    end

    assert_equal %w[gh release create], command.first(3)
    assert_includes command, "--latest"
    metadata = JSON.parse(File.read("manifest.json"))
    assert_equal Digest::SHA256.file(ARCHIVE).hexdigest, metadata.fetch("sha256")
    LINUX.each do |target|
      archive = "codex-#{target}.tar.gz"
      assert_includes command, archive
      assert_includes command, "#{archive}.sigstore"
      digest = Digest::SHA256.file(archive).hexdigest
      assert_equal digest, metadata.fetch("linux").fetch(target)
      assert_includes File.readlines("SHA256SUMS", chomp: true), "#{digest}  #{archive}"
    end
    @releases[command.fetch(3)] = command.fetch(command.index("--target") + 1)
  end

  def build(commit)
    ENV["GITHUB_SHA"] = commit
    ENV["GITHUB_OUTPUT"] = "#{commit}.out"
    prepare
    ENV["CODEX_RELEASE_VERSION"] = File.read(ENV.fetch("GITHUB_OUTPUT")).strip.delete_prefix("version=")
    File.write(ARCHIVE, commit)
    ENV["VERIFIED_SHA"] = Digest::SHA256.hexdigest(commit)
    LINUX.each do |target|
      archive = "codex-#{target}.tar.gz"
      File.write(archive, "#{commit}-#{target}")
      File.write("#{archive}.sigstore", "bundle")
      ENV["VERIFIED_SHA_#{target.split('-').first.upcase}"] = Digest::SHA256.file(archive).hexdigest
    end
    yield if block_given?
    publish
    completed_run(commit, "success", [{ name: "Publish packages #{@releases.keys.last}", conclusion: "success" }])
    ENV["GITHUB_SHA"] = "third"
    ENV.delete("CODEX_RELEASE_VERSION")
    report
  end

  def prepare_linux_package(target)
    build = File.join(ENV.fetch("CARGO_TARGET_DIR"), target, "release")
    FileUtils.mkdir_p(build)
    File.write("#{build}/codex", "built cli")
    File.write("#{build}/bwrap", "built sandbox")
    File.chmod(0o755, "#{build}/codex", "#{build}/bwrap")
    [Package::CLI, *Package::HELPERS.keys].each do |path|
      FileUtils.mkdir_p(File.dirname("upstream/#{path}"))
      File.write("upstream/#{path}", "upstream")
      File.chmod(0o755, "upstream/#{path}")
    end
    hashes = [Package::CLI, "#{Package::VOICE}/bin/codex-voice-host"].to_h do |path|
      [path, Digest::SHA256.hexdigest("upstream")]
    end
    File.write("upstream/#{Package::MANIFEST}", JSON.generate(sha256: hashes))
    File.write("upstream/codex-package.json", JSON.generate(target: target))
    build
  end

  def test_linux_archive_uses_the_cli_and_sandbox_from_the_same_build
    # Exclude macOS resource forks from the Linux archive.
    ENV["COPYFILE_DISABLE"] = "1"
    ENV["CODEX_RELEASE_VERSION"] = Release.fork_version(Release.upstream, 7)
    ENV["CODEX_BWRAP_SHA256"] = Digest::SHA256.hexdigest("built sandbox")
    LINUX.each do |target|
      Dir.mktmpdir do |dir|
        Dir.chdir(dir) do
          ENV["CARGO_TARGET_DIR"] = File.join(dir, "cargo-target")
          ENV["GITHUB_OUTPUT"] = File.join(dir, "outputs")
          build = prepare_linux_package(target)
          version = lambda do |*command|
            assert_equal ["bin/codex", "--version"], command
            "codex-cli #{Release.upstream}+ag.7"
          end
          LinuxPackage.package(target, capture: version)
          digest = Digest::SHA256.file("codex-#{target}.tar.gz").hexdigest
          assert_equal "#{target.split('-').first}=#{digest}", File.read(ENV.fetch("GITHUB_OUTPUT")).strip
          assert_equal "built cli", File.read("package/bin/codex")
          metadata = JSON.parse(File.read("package/codex-package.json"))
          assert_equal target, metadata.fetch("target")
          assert_equal "bin/codex-exec-server", metadata.fetch("execServer")
          assert_equal "upstream", File.read("package/#{Package::VOICE}/bin/codex-voice-host")
          File.rename("package", "first-build")
          File.write("#{build}/bwrap", "unexpected sandbox")
          error = assert_raises(RuntimeError) { LinuxPackage.package(target) }
          assert_equal "Wrong sandbox helper", error.message
        end
      end
    end
  end

  def test_modified_linux_archive_blocks_publication
    Dir.mktmpdir do |dir|
      Dir.chdir(dir) do
        error = assert_raises(RuntimeError) do
          build("first") { File.write("codex-#{LINUX.first}.tar.gz", "changed") }
        end
        assert_includes error.message, "differs from the verified build"
        assert_equal ["v1.0.0+ag.9"], @releases.keys
      end
    end
  end

  def test_queued_pushes_publish_consecutive_revisions_at_their_own_commits
    Dir.mktmpdir do |dir|
      Dir.chdir(dir) do
        %w[first second third].each { |commit| build(commit) }
      end
    end
    assert_equal({ "v1.0.0+ag.9" => "base", "v1.0.0+ag.10" => "first",
                   "v1.0.0+ag.11" => "second", "v1.0.0+ag.12" => "third" }, @releases)
    assert_equal ["published", "Published v1.0.0+ag.12"], @statuses.last
  end

  def test_failed_build_reports_the_stage_and_leaves_the_revision_available
    ENV["GITHUB_SHA"] = "first"
    completed_run("first", "failure", [{ name: "Build macOS ARM64", conclusion: "failure",
                                         steps: [{ name: "Compile", conclusion: "failure" }] }])
    report
    assert_equal ["blocked", "Release failed during Build macOS ARM64 / Compile"], @statuses.last
    Dir.mktmpdir { |dir| Dir.chdir(dir) { build("second") } }
    assert_equal "second", @releases.fetch("v1.0.0+ag.10")
  end

  def test_old_rerun_cannot_replace_a_newer_release_or_its_status
    @releases["v1.0.0+ag.10"] = "second"
    ENV["GITHUB_SHA"] = "first"
    completed_run("first", "failure", [{ name: "Publish packages", conclusion: "failure" }])
    %i[prepare publish report].each do |job|
      error = assert_raises(RuntimeError) { send(job) }
      assert_includes error.message, "must follow v1.0.0+ag.10"
    end
    assert_empty @statuses
  end

  def test_cancelled_or_superseded_attempt_skips_status
    completed_run("first", "cancelled", [])
    report
    completed_run("first", "success", [])
    ENV["RELEASE_ATTEMPT"] = "1"
    report
    assert_empty @statuses
  end

  def test_commit_outside_main_cannot_start_a_release
    ENV["GITHUB_SHA"] = "other"
    error = assert_raises(RuntimeError) { prepare }
    assert_includes error.message, "outside the history of main"
  end

  def test_status_retry_checks_the_commit_behind_the_latest_tag
    @releases["v1.0.0+ag.10"] = "second"
    ENV["GITHUB_SHA"] = "first"
    ENV["CODEX_RELEASE_VERSION"] = fork_version(upstream, 10)
    completed_run("first", "success", [{ name: "Publish packages v1.0.0+ag.10", conclusion: "success" }])
    error = assert_raises(RuntimeError) { report }
    assert_includes error.message, "does not point to first"
    assert_empty @statuses
  end
end
