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

  def test_numeric_revision_per_version
    tags = %w[v0.177.3+ag.9 v0.177.3+ag.10 v0.177.2+ag.20]
    assert_equal 11, Release.next_revision(VERSION, tags)
    assert_equal 1, Release.next_revision("0.177.4", tags)
    assert_raises(RuntimeError) { Release.next_revision("0.177.2", tags) }
  end

  def test_rejected_notarization
    ENV["APPLE_API_KEY_BASE64"] = Base64.strict_encode64("test")
    ENV["APPLE_KEY_ID"] = "test"
    ENV["APPLE_ISSUER_ID"] = "test"
    Release.stub(:capture, JSON.generate(status: "Invalid", id: "42")) do
      error = assert_raises(RuntimeError) { Package.notarize }
      assert_includes error.message, "submission 42"
    end
  end

  def test_voice_metadata_cannot_execute
    Dir.mktmpdir do |dir|
      Dir.chdir(dir) do
        FileUtils.mkdir_p(Package::VOICE)
        metadata = "#{Package::VOICE}/runtime.json"
        library = "#{Package::VOICE}/libopus.dylib"
        File.write(metadata, "{}")
        File.write(library, "library")
        File.chmod(0o755, metadata, library)
        Package.prepare_permissions
        refute File.executable?(metadata)
        assert File.executable?(library)
        File.symlink(metadata, "alias")
        assert_raises(RuntimeError) { Package.prepare_permissions }
      end
    end
  end

  def test_cleanup_after_signing_failure
    ENV["CODEX_FORK_TEAM_ID"] = "ABCDEFGHIJ"
    ENV["APPLE_P12_BASE64"] = Base64.strict_encode64("test")
    ENV["APPLE_P12_PASSWORD"] = "test"
    commands = []
    Package.stub(:run, ->(*args) { commands << args }) do
      Release.stub(:capture, "") do
        assert_raises(RuntimeError) { Package.with_identity { flunk } }
      end
    end
    assert_equal ["security", "delete-keychain", commands.first.last], commands.last
    refute Dir.exist?(File.dirname(commands.first.last))
  end

  def test_blocked_stage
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

  def test_retry_after_status_write_failure_only_writes_status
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

  def test_retry_cannot_replace_a_newer_revision_status
    ENV["JOBS"] = JSON.generate(publish: { result: "success" })
    responses = [ENV.fetch("GITHUB_SHA"), "v#{Release.upstream}+ag.12"]
    Release.stub(:capture, ->(*_args) { responses.shift }) do
      Release.stub(:system, ->(*_args) { flunk }) do
        assert_raises(RuntimeError) { Release.report }
      end
    end
  end

  def test_publication_requires_verified_archive_and_current_main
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
