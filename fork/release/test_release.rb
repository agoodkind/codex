#!/usr/bin/env ruby

require "minitest/autorun"
require_relative "package"

class ReleaseTest < Minitest::Test
  VERSION = "0.177.3"

  def setup
    @environment = ENV.to_h
    ENV["GITHUB_SHA"] = "a" * 40
    ENV["RUN_URL"] = "https://github.com/agoodkind/codex/actions/runs/42"
    ENV["CODEX_FORK_REVISION"] = "11"
  end

  def teardown
    ENV.replace(@environment)
  end

  def test_ag_numeric_revision_per_version
    tags = %w[v0.177.3+ag.9 v0.177.3+ag.10 v0.177.2+ag.20]
    assert_equal 11, Release.next_revision(VERSION, tags)
    assert_equal 1, Release.next_revision("0.177.4", tags)
    assert_raises(RuntimeError) { Release.next_revision("0.177.2", tags) }
  end

  def test_ag_rejected_notarization
    ENV["APPLE_API_KEY_BASE64"] = Base64.strict_encode64("test")
    ENV["APPLE_KEY_ID"] = "test"
    ENV["APPLE_ISSUER_ID"] = "test"
    commands = []
    runner = lambda do |*args|
      commands << args
      raise "Apple rejected the upload" if args.include?("notary-submit")
    end
    Package.stub(:run, runner) { assert_raises(RuntimeError) { Package.notarize } }
    assert_includes commands.last, "--wait"
    refute Dir.exist?(File.dirname(commands.first.last))
  end

  def test_ag_extract_rejects_links_and_traversal
    Dir.mktmpdir do |dir|
      archive = "#{dir}/input.tar.gz"
      Zlib::GzipWriter.open(archive) do |gzip|
        Gem::Package::TarWriter.new(gzip) do |tar|
          tar.add_symlink("bin/codex", "../outside", 0o777)
        end
      end
      assert_raises(RuntimeError) { Package.extract(archive, "#{dir}/links") }
      Zlib::GzipWriter.open(archive) do |gzip|
        Gem::Package::TarWriter.new(gzip) do |tar|
          tar.add_file_simple("../outside", 0o755, 1) { |file| file.write("x") }
        end
      end
      assert_raises(RuntimeError) { Package.extract(archive, "#{dir}/traversal") }
      refute File.exist?("#{dir}/outside")
    end
  end

  def test_ag_cleanup_after_signing_failure
    ENV["APPLE_P12_BASE64"] = Base64.strict_encode64("test")
    ENV["APPLE_P12_PASSWORD"] = "test"
    commands = []
    runner = lambda do |*args|
      commands << args
      raise "Signing failed"
    end
    Package.stub(:check_arm64, nil) do
      Package.stub(:run, runner) { assert_raises(RuntimeError) { Package.sign } }
    end
    args = commands.fetch(0)
    refute_includes args, "test"
    refute Dir.exist?(File.dirname(args.fetch(args.index("--p12-file") + 1)))
  end

  def test_ag_voice_manifest_validates_entrypoint_and_helper
    Dir.mktmpdir do |dir|
      Dir.chdir(dir) do
        helper = "#{Package::VOICE}/bin/codex-voice-host"
        FileUtils.mkdir_p(File.dirname(helper))
        FileUtils.mkdir_p("bin")
        File.write(helper, "helper")
        File.write(Package::CLI, "original")
        hashes = [Package::CLI, helper].to_h { |path| [path, Digest::SHA256.file(path).hexdigest] }
        File.write(Package::MANIFEST, JSON.generate(sha256: hashes))
        assert_equal hashes, Package.verify_manifest.fetch("sha256")
        File.write(helper, "changed")
        assert_raises(RuntimeError) { Package.verify_manifest }
      end
    end
  end

  def test_ag_assembly_updates_only_the_entrypoint_digest
    ENV["CODEX_FORK_TEAM_ID"] = "ABCDEFGHIJ"
    Dir.mktmpdir do |dir|
      Dir.chdir(dir) do
        helper = "#{Package::VOICE}/bin/codex-voice-host"
        FileUtils.mkdir_p("package/#{File.dirname(helper)}")
        FileUtils.mkdir_p("package/bin")
        File.write("package/#{helper}", "helper")
        File.write("package/#{Package::CLI}", "original")
        File.write("signed-codex", "signed fork")
        hashes = [Package::CLI, helper].to_h { |path| [path, Digest::SHA256.file("package/#{path}").hexdigest] }
        File.write("package/#{Package::MANIFEST}", JSON.generate(sha256: hashes, buildCommit: "upstream"))
        Package.stub(:verify_signature, nil) do
          Package.stub(:run, nil) { Package.assemble }
        end
        Dir.chdir("package") do
          hashes[Package::CLI] = Digest::SHA256.hexdigest("signed fork")
          assert_equal({ "sha256" => hashes, "buildCommit" => "upstream" }, Package.verify_manifest)
          assert File.executable?(Package::CLI)
        end
      end
    end
  end

  def test_ag_blocked_stage
    jobs = { sign: { result: "failure", outputs: { stage: "notarization" } },
             publish: { result: "skipped" } }
    ENV["JOBS"] = JSON.generate(jobs)
    commands = []
    Release.stub(:capture, ENV.fetch("GITHUB_SHA")) do
      Release.stub(:system, ->(*args) { commands << args }) { Release.report }
    end
    assert_equal ["fork/status.sh", Release.upstream, "blocked",
                  "Release failed during notarization", ENV.fetch("RUN_URL")], commands.first.take(5)
  end

  def test_ag_retry_after_status_write_failure_only_writes_status
    ENV["JOBS"] = JSON.generate(publish: { result: "success" })
    tag = "v#{Release.upstream}+ag.11"
    commands = []
    responses = [ENV.fetch("GITHUB_SHA"), tag, ENV.fetch("GITHUB_SHA"), tag]
    writer = lambda do |*args|
      commands << args.take(5)
      raise "Status write failed" if commands.length == 1
    end
    Release.stub(:capture, ->(*_args) { responses.shift }) do
      Release.stub(:system, writer) do
        assert_raises(RuntimeError) { Release.report }
        Release.report
      end
    end
    expected = ["fork/status.sh", Release.upstream, "published", "Published #{tag}", ENV.fetch("RUN_URL")]
    assert_equal [expected, expected], commands
  end

  def test_ag_retry_cannot_replace_a_newer_revision_status
    ENV["JOBS"] = JSON.generate(publish: { result: "success" })
    responses = [ENV.fetch("GITHUB_SHA"), "v#{Release.upstream}+ag.12"]
    Release.stub(:capture, ->(*_args) { responses.shift }) do
      Release.stub(:system, ->(*_args) { flunk }) do
        assert_raises(RuntimeError) { Release.report }
      end
    end
  end

  def test_ag_publication_requires_verified_archive_and_current_main
    Dir.mktmpdir do |dir|
      Dir.chdir(dir) do
        commands = []
        File.write(Release::ARCHIVE, "verified")
        ENV["VERIFIED_SHA"] = Digest::SHA256.hexdigest("verified")
        Release.stub(:system, ->(*args) { commands << args }) do
          Release.stub(:capture, "old") { assert_raises(RuntimeError) { Release.publish } }
          Release.stub(:capture, ENV.fetch("GITHUB_SHA")) do
            File.write(Release::ARCHIVE, "changed")
            assert_raises(RuntimeError) { Release.publish }
            assert_empty commands
            File.write(Release::ARCHIVE, "verified")
            Release.publish
          end
        end

        tag = "v#{Release.upstream}+ag.11"
        assert_equal ["gh", "release", "create", tag, Release::ARCHIVE,
                      "manifest.json", "SHA256SUMS"], commands.first.take(7)
        assert_equal 1, commands.length
        assert_equal({ "upstream" => Release.upstream, "tag" => tag, "revision" => 11,
                       "sha256" => ENV.fetch("VERIFIED_SHA") }, JSON.parse(File.read("manifest.json")))
        assert_equal "#{ENV.fetch('VERIFIED_SHA')}  #{Release::ARCHIVE}\n", File.read("SHA256SUMS")
      end
    end
  end
end
