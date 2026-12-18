#!/usr/bin/env ruby

# [ag] Sign, notarize, and verify the fork package for Apple Silicon.
require "base64"
require "fileutils"
require "rubygems/package"
require "tmpdir"
require "yaml"
require "zlib"
require_relative "release"

module Package
  TOOL = "apple-codesign-0.29.0-aarch64-unknown-linux-musl"
  TOOL_URL = "https://github.com/indygreg/apple-platform-rs/releases/download/apple-codesign/0.29.0/#{TOOL}.tar.gz"
  TOOL_SHA256 = "4af92c87ddf52f5f2d1258a3b4e56c7dcb8f1b2468df744976c5f139e031961f"
  RCODESIGN = File.expand_path("signing-tools/#{TOOL}/rcodesign")
  TARGET = ENV.fetch("TARGET")
  raise "Unsupported package target #{TARGET}" unless [Release::TARGET, *Release::LINUX].include?(TARGET)

  LINUX = Release::LINUX.include?(TARGET)
  UPSTREAM = "codex-package-#{TARGET}.tar.gz"
  ARCHIVE = "codex-#{TARGET}.tar.gz"
  BWRAP = "codex-resources/bwrap"
  OPENAI_TEAM = "2DC432GLL2"
  CLI = "bin/codex"
  IDENTIFIER = "com.agoodkind.codex.codex"
  VOICE = "codex-resources/voice"
  MANIFEST = "#{VOICE}/manifest.json"
  HELPERS = {
    "bin/codex-code-mode-host" => "codex-code-mode-host",
    "bin/codex-exec-server" => "codex-exec-server",
    "codex-path/rg" => "com.openai.codex.rg",
    "#{VOICE}/bin/codex-voice-host" => "com.openai.codex.voice-host"
  }.freeze
  ARM64 = [0xfeedfacf, 0x0100000c].pack("V2").freeze

  module_function

  def run(*command)
    raise "#{command.first} failed" unless system(*command)
  end

  def team
    value = ENV.fetch("CODEX_FORK_TEAM_ID")
    raise "Set APPLE_TEAM_ID to the ten character Apple Team ID" unless value.match?(/\A[A-Z0-9]{10}\z/)

    value
  end

  def secret(key)
    value = ENV.delete(key)
    raise "Set #{key} in the release environment" if value.to_s.empty?

    value
  end

  def download(url, digest, destination)
    Dir.mktmpdir do |dir|
      archive = "#{dir}/download.tar.gz"
      run("curl", "--proto", "=https", "--fail", "--location", "--retry", "3", "--output", archive, url)
      raise "SHA-256 mismatch for #{url}" unless Digest::SHA256.file(archive).hexdigest == digest

      extract(archive, destination)
    end
  end

  def extract(archive, destination)
    Dir.mkdir(destination)
    Zlib::GzipReader.open(archive) do |gzip|
      Gem::Package::TarReader.new(gzip) do |tar|
        tar.each do |entry|
          # Ignore extended tar metadata and use only regular file headers.
          next if %w[x g].include?(entry.header.typeflag)

          name = entry.full_name
          raise "Unsafe archive path #{name}" if name.split("/").any? { |part| ["", ".", ".."].include?(part) }
          next if entry.directory?
          raise "Expected a regular file at #{name}" unless entry.file?

          path = File.join(destination, name)
          FileUtils.mkdir_p(File.dirname(path))
          File.open(path, "wbx", entry.header.mode & 0o755) { |file| IO.copy_stream(entry, file) }
        end
      end
    end
  end

  def prepare
    download(TOOL_URL, TOOL_SHA256, "signing-tools") unless LINUX
    base = "https://github.com/openai/codex/releases/download/rust-v#{Release.upstream}"
    sums = Release.capture("curl", "--proto", "=https", "-fsSL", "--retry", "3", "#{base}/codex-package_SHA256SUMS")
    digest = sums[/^([0-9a-f]{64})  #{Regexp.escape(UPSTREAM)}$/, 1]
    raise "Missing upstream digest for #{UPSTREAM}" unless digest

    download("#{base}/#{UPSTREAM}", digest, "package")
    Dir.chdir("package") do
      metadata = JSON.parse(File.read("codex-package.json"))
      raise "Wrong upstream package version" unless metadata.fetch("version") == Release.upstream
      raise "Wrong upstream package architecture" unless metadata.fetch("target") == TARGET
      raise "Wrong upstream package entrypoint" unless metadata.fetch("entrypoint") == CLI

      verify_manifest
      if LINUX
        digest = Digest::SHA256.file(BWRAP).hexdigest
        File.open(ENV.fetch("GITHUB_ENV"), "a") { |file| file.puts "CODEX_BWRAP_SHA256=#{digest}" }
        return
      end

      libraries = Dir.glob("#{VOICE}/{lib,plugins}/*.dylib")
      raise "Missing voice libraries" if libraries.empty?

      HELPERS.each { |path, id| verify_signature(path, OPENAI_TEAM, id) }
      libraries.each { |path| verify_signature(path, OPENAI_TEAM, "com.openai.codex.voice.#{File.basename(path)}") }
      Dir.glob("**/*").each do |path|
        next if File.directory?(path)
        next if HELPERS.key?(path)
        next if libraries.include?(path)

        File.chmod(0o644, path)
      end
    end
  end

  def verify_manifest
    manifest = JSON.parse(File.read(MANIFEST))
    hashes = manifest.fetch("sha256")
    hashes.fetch(CLI)
    hashes.fetch("#{VOICE}/bin/codex-voice-host")
    hashes.each do |path, digest|
      raise "Unexpected manifest path #{path}" unless path == CLI || path.start_with?("#{VOICE}/")
      raise "Invalid manifest path #{path}" if path.split("/").include?("..")
      raise "Unexpected digest for #{path}" unless Digest::SHA256.file(path).hexdigest == digest
    end
    manifest
  end

  def check_arm64(path)
    raise "Expected a regular file at #{path}" unless File.lstat(path).file?
    raise "Expected arm64 Mach-O for #{path}" unless File.binread(path, ARM64.bytesize) == ARM64
  end

  def sign
    check_arm64("cli/#{CLI}")
    Dir.mktmpdir do |dir|
      identity = "#{dir}/identity.p12"
      unlock = "#{dir}/unlock"
      File.binwrite(identity, Base64.strict_decode64(secret("APPLE_P12_BASE64")))
      File.binwrite(unlock, secret("APPLE_P12_PASSWORD"))
      run(RCODESIGN, "--config-file", "/dev/null", "sign", "--for-notarization",
          "--p12-file", identity, "--p12-password-file", unlock,
          "--binary-identifier", IDENTIFIER, "--code-signature-flags", "runtime",
          "--entitlements-xml-file", ".github/scripts/macos-signing/codex.entitlements.plist",
          "--timestamp-url", "http://timestamp.apple.com/ts01", "cli/#{CLI}", "signed-codex")
    end
  end

  def verify_signature(path, expected_team, identifier)
    check_arm64(path)
    run(RCODESIGN, "--config-file", "/dev/null", "verify", path)
    info = Release.capture(RCODESIGN, "--config-file", "/dev/null", "print-signature-info", path)
    signature = YAML.safe_load(info, permitted_classes: [Time]).first.fetch("entity").fetch("mach_o").fetch("signature")
    directory = signature.fetch("code_directory")
    raise "Incorrect Team ID for #{path}" unless directory.fetch("team_name") == expected_team
    raise "Incorrect identifier for #{path}" unless directory.fetch("identifier") == identifier
    raise "Missing hardened runtime for #{path}" unless directory.fetch("flags").include?("RUNTIME")

    cms = signature.fetch("cms")
    trusted = cms.fetch("certificates").any? do |cert|
      cert["apple_team_id"] == expected_team && cert["chains_to_apple_root_ca"] &&
        cert["apple_certificate_profile"] == "developer-id-application"
    end
    raise "Expected a Developer ID Application certificate for #{path}" unless trusted

    signer = cms.fetch("signers").first
    raise "Invalid signature for #{path}" unless signer.fetch("signature_verifies")
    raise "Invalid timestamp for #{path}" unless signer.dig("time_stamp_token", "signers", 0, "signature_verifies")
  end

  def assemble
    binary = "signed-codex"
    if LINUX
      binary = "codex-rs/target/#{TARGET}/release/codex"
    else
      verify_signature(binary, team, IDENTIFIER)
    end
    Dir.chdir("package") do
      manifest = verify_manifest
      FileUtils.copy_file("../#{binary}", CLI)
      File.chmod(0o755, CLI)
      metadata = JSON.parse(File.read("codex-package.json"))
      metadata["version"] = Release.fork_version(Release.upstream, Integer(ENV.fetch("CODEX_FORK_REVISION")))
      File.write("codex-package.json", JSON.pretty_generate(metadata) + "\n")
      manifest.fetch("sha256")[CLI] = Digest::SHA256.file(CLI).hexdigest
      File.write(MANIFEST, JSON.pretty_generate(manifest) + "\n")
      run("zip", "-q", "../notary.zip", CLI) unless LINUX
    end
  end

  def notarize
    Dir.mktmpdir do |dir|
      key = "#{dir}/notary.p8"
      api = "#{dir}/api.json"
      File.binwrite(key, Base64.strict_decode64(secret("APPLE_API_KEY_BASE64")))
      run(RCODESIGN, "--config-file", "/dev/null", "encode-app-store-connect-api-key",
          "--output-path", api, secret("APPLE_ISSUER_ID"), secret("APPLE_KEY_ID"), key)
      run(RCODESIGN, "--config-file", "/dev/null", "notary-submit", "--api-key-file", api,
          "--wait", "--max-wait-seconds", "1800", "notary.zip")
    end
  end

  def archive
    run("tar", "-czf", ARCHIVE, "-C", "package",
        "bin", "codex-package.json", "codex-resources", "codex-path")
    Dir.mktmpdir do |dir|
      extract(ARCHIVE, "#{dir}/check")
      run("diff", "-qr", "package", "#{dir}/check")
      Dir.chdir("#{dir}/check") do
        expected = Release.fork_version(Release.upstream, Integer(ENV.fetch("CODEX_FORK_REVISION")))
        raise "Wrong fork package version" unless JSON.parse(File.read("codex-package.json")).fetch("version") == expected

        verify_manifest
        required = [CLI, *HELPERS.keys]
        if LINUX
          required << BWRAP
          raise "Wrong sandbox helper" unless Digest::SHA256.file(BWRAP).hexdigest == ENV.fetch("CODEX_BWRAP_SHA256")
          raise "Wrong Linux CLI version" unless Release.capture(CLI, "--version") == "codex-cli #{expected}"
        else
          verify_signature(CLI, team, IDENTIFIER)
        end
        required.each do |path|
          raise "Missing executable permission on #{path}" unless File.executable?(path)
        end
      end
    end
    digest = Digest::SHA256.file(ARCHIVE).hexdigest
    File.open(ENV.fetch("GITHUB_OUTPUT"), "a") { |file| file.puts "sha256=#{digest}" }
  end
end

if $PROGRAM_NAME == __FILE__
  case ARGV.fetch(0)
  when "prepare" then Package.prepare
  when "sign" then Package.sign
  when "assemble" then Package.assemble
  when "notarize" then Package.notarize
  when "archive" then Package.archive
  else abort "Use prepare, sign, assemble, notarize or archive"
  end
end
