#!/usr/bin/env ruby

# [ag] Assemble fork packages and sign Apple silicon releases.
require "base64"
require "fileutils"
require "open3"
require "rubygems/package"
require "tmpdir"
require "zlib"
require_relative "release"

module Package
  ROOT = File.expand_path("../..", __dir__)
  RCODESIGN = %w[rcodesign --config-file /dev/null].freeze
  CLI = "bin/codex"
  IDENTIFIER = "com.agoodkind.codex.codex"
  VOICE = "codex-resources/voice"
  MANIFEST = "#{VOICE}/manifest.json"
  HELPERS = %W[
    bin/codex-code-mode-host
    bin/codex-exec-server
    codex-path/rg
    #{VOICE}/bin/codex-voice-host
  ].freeze

  module_function

  def secret(key)
    ENV.delete(key)
  end

  def extract(archive, destination)
    Dir.mkdir(destination)
    Zlib::GzipReader.open(archive) do |gzip|
      Gem::Package::TarReader.new(gzip) do |tar|
        tar.each do |entry|
          # Ignore extended tar metadata and use only regular file headers.
          next if %w[x g].include?(entry.header.typeflag)

          next if entry.directory?

          path = File.join(destination, entry.full_name)
          FileUtils.mkdir_p(File.dirname(path))
          File.open(path, "wbx", entry.header.mode & 0o755) { |file| IO.copy_stream(entry, file) }
        end
      end
    end
  end

  def prepare_package(target)
    extract("downloads/codex-package-#{target}.tar.gz", "upstream")
  end

  def prepare
    prepare_package(Release::TARGET)
    Dir.chdir("upstream") do
      libraries = Dir.glob("#{VOICE}/{lib,plugins}/*.dylib")
      Dir.glob("**/*").each do |path|
        next if File.directory?(path)
        next if HELPERS.include?(path)
        next if libraries.include?(path)

        File.chmod(0o644, path)
      end
    end
  end

  def with_identity
    Dir.mktmpdir do |dir|
      identity = "#{dir}/identity.p12"
      unlock = "#{dir}/unlock"
      File.binwrite(identity, Base64.strict_decode64(secret("APPLE_P12_BASE64")))
      File.binwrite(unlock, secret("APPLE_P12_PASSWORD"))
      yield ["--p12-file", identity, "--p12-password-file", unlock]
    end
  end

  def sign
    with_identity do |credentials|
      Release.run(*RCODESIGN, "sign", "--for-notarization", *credentials,
        "--binary-identifier", IDENTIFIER, "--code-signature-flags", "runtime",
        "--entitlements-xml-file", ".github/scripts/macos-signing/codex.entitlements.plist",
        "--timestamp-url", "http://timestamp.apple.com/ts01", "cli/#{CLI}", "signed-codex")
    end
  end

  def assemble
    File.chmod(0o755, "signed-codex")
    build_package(Release::TARGET, "signed-codex")
  end

  # [ag] OpenAI's builder validates the standard layout before we add voice resources.
  def build_package(target, entrypoint, *resources)
    version = Release.build_version
    suffix = File.extname(entrypoint)
    cli = "#{CLI}#{suffix}"
    Release.run({ "CODEX_REPO_ROOT" => ROOT }, "python3", "#{ROOT}/scripts/build_codex_package.py",
      "--target", target, "--package-version", version, "--package-dir", "package",
      "--entrypoint-bin", entrypoint, "--strip", "none",
      "--code-mode-host-bin", "upstream/bin/codex-code-mode-host#{suffix}",
      "--exec-server-bin", "upstream/bin/codex-exec-server#{suffix}",
      "--rg-bin", "upstream/codex-path/rg#{suffix}", *resources)
    FileUtils.cp_r("upstream/#{VOICE}", "package/#{VOICE}", preserve: true)
    Dir.chdir("package") do
      manifest = JSON.parse(File.read(MANIFEST))
      hashes = manifest.fetch("sha256")
      hashes.fetch(cli)
      hashes[cli] = Digest::SHA256.file(cli).hexdigest
      File.write(MANIFEST, JSON.pretty_generate(manifest) + "\n")
    end
  end

  def image
    Release.run("xorriso", "-as", "mkisofs", "-R", "-hfsplus", "-V", "Codex",
      "-o", "codex.iso", "-graft-points", "package=package")
    Release.run("dmg", "dmg", "codex.iso", Release::IMAGE)
  end

  def sign_image
    with_identity do |credentials|
      Release.run(*RCODESIGN, "sign", "--binary-identifier", "com.agoodkind.codex.dmg",
        *credentials, Release::IMAGE)
    end
  end

  def verify_image
    report, status = Open3.capture2(*RCODESIGN, "print-signature-info", Release::IMAGE)
    raise "Cannot inspect the disk image signature" unless status.success?

    lines = report.lines.map(&:strip)
    raise "Invalid disk image signature" if lines.include?("signature_verifies: false")
    raise "Missing disk image signature" unless lines.include?("signature_verifies: true")
    raise "Missing Developer ID Application certificate" unless lines.include?("apple_certificate_profile: developer-id-application")
    raise "Missing notarization ticket" unless lines.include?("- slot: Ticket (65538)")
  end

  def notarize
    Dir.mktmpdir do |dir|
      key = "#{dir}/notary.p8"
      api = "#{dir}/api.json"
      File.binwrite(key, Base64.strict_decode64(secret("APPLE_API_KEY_BASE64")))
      Release.run(*RCODESIGN, "encode-app-store-connect-api-key",
        "--output-path", api, secret("APPLE_ISSUER_ID"), secret("APPLE_KEY_ID"), key)
      Release.run(*RCODESIGN, "notary-submit", "--api-key-file", api,
        "--wait", "--max-wait-seconds", "1800", "--staple", Release::IMAGE)
    end
  end
end

if $PROGRAM_NAME == __FILE__
  case ARGV.fetch(0)
  when "extract" then Package.prepare_package(ENV.fetch("TARGET"))
  when "build" then Package.build_package(ENV.fetch("TARGET"), *ARGV.drop(1))
  when "prepare" then Package.prepare
  when "sign" then Package.sign
  when "assemble" then Package.assemble
  when "image" then Package.image
  when "sign-image" then Package.sign_image
  when "verify-image" then Package.verify_image
  when "notarize" then Package.notarize
  end
end
