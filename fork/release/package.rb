#!/usr/bin/env ruby

# [ag] Assemble fork packages and sign Apple silicon releases.
require "base64"
require "fileutils"
require "rubygems/package"
require "tmpdir"
require "yaml"
require "zlib"
require_relative "release"

module Package
  ROOT = File.expand_path("../..", __dir__)
  TOOL = "apple-codesign-0.29.0-aarch64-unknown-linux-musl"
  TOOL_URL = "https://github.com/indygreg/apple-platform-rs/releases/download/apple-codesign/0.29.0/#{TOOL}.tar.gz"
  TOOL_SHA256 = "4af92c87ddf52f5f2d1258a3b4e56c7dcb8f1b2468df744976c5f139e031961f"
  RCODESIGN = File.expand_path("signing-tools/#{TOOL}/rcodesign")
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

  def prepare_package(target)
    upstream = "codex-package-#{target}.tar.gz"
    base = "https://github.com/openai/codex/releases/download/rust-v#{Release.upstream}"
    sums = Release.capture("curl", "--proto", "=https", "-fsSL", "--retry", "3", "#{base}/codex-package_SHA256SUMS")
    digest = sums[/^([0-9a-f]{64})  #{Regexp.escape(upstream)}$/, 1]
    raise "Missing upstream digest for #{upstream}" unless digest

    download("#{base}/#{upstream}", digest, "upstream")
    Dir.chdir("upstream") do
      metadata = JSON.parse(File.read("codex-package.json"))
      raise "Wrong upstream package version" unless metadata.fetch("version") == Release.upstream
      raise "Wrong upstream package architecture" unless metadata.fetch("target") == target
      raise "Wrong upstream package entrypoint" unless metadata.fetch("entrypoint") == CLI

      verify_manifest
    end
  end

  def prepare
    download(TOOL_URL, TOOL_SHA256, "signing-tools")
    prepare_package(Release::TARGET)
    Dir.chdir("upstream") do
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
    verify_signature("signed-codex", team, IDENTIFIER)
    File.chmod(0o755, "signed-codex")
    build_package(Release::TARGET, "signed-codex")
    Dir.chdir("package") { run("zip", "-q", "../notary.zip", CLI) }
  end

  # [ag] OpenAI's builder validates the standard layout before we add voice resources.
  def build_package(target, entrypoint, *resources)
    manifest = Dir.chdir("upstream") { verify_manifest }
    version = Release.fork_version(Release.upstream, Integer(ENV.fetch("CODEX_FORK_REVISION")))
    system({ "CODEX_REPO_ROOT" => ROOT }, "python3", "#{ROOT}/scripts/build_codex_package.py",
           "--target", target, "--package-version", version, "--package-dir", "package",
           "--entrypoint-bin", entrypoint, "--strip", "none",
           "--code-mode-host-bin", "upstream/bin/codex-code-mode-host",
           "--exec-server-bin", "upstream/bin/codex-exec-server",
           "--rg-bin", "upstream/codex-path/rg", *resources, exception: true)
    FileUtils.cp_r("upstream/#{VOICE}", "package/#{VOICE}", preserve: true)
    Dir.chdir("package") do
      manifest.fetch("sha256")[CLI] = Digest::SHA256.file(CLI).hexdigest
      File.write(MANIFEST, JSON.pretty_generate(manifest) + "\n")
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
    digest = verify_archive(Release::ARCHIVE, [CLI, *HELPERS.keys]) do
      verify_signature(CLI, team, IDENTIFIER)
    end
    File.open(ENV.fetch("GITHUB_OUTPUT"), "a") { |file| file.puts "sha256=#{digest}" }
  end

  def verify_archive(archive, required)
    run("tar", "-czf", archive, "-C", "package",
        "bin", "codex-package.json", "codex-resources", "codex-path")
    Dir.mktmpdir do |dir|
      extract(archive, "#{dir}/check")
      run("diff", "-qr", "package", "#{dir}/check")
      Dir.chdir("#{dir}/check") do
        expected = Release.fork_version(Release.upstream, Integer(ENV.fetch("CODEX_FORK_REVISION")))
        raise "Wrong fork package version" unless JSON.parse(File.read("codex-package.json")).fetch("version") == expected

        verify_manifest
        yield expected
        required.each do |path|
          raise "Missing executable permission on #{path}" unless File.executable?(path)
        end
      end
    end
    Digest::SHA256.file(archive).hexdigest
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
