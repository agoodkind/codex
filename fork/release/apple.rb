require "base64"
require "open3"
require "tmpdir"
require_relative "release"

module ApplePackage
  RCODESIGN = %w[rcodesign --config-file /dev/null].freeze
  IDENTIFIER = "com.agoodkind.codex.codex"

  module_function

  def secret(key)
    ENV.delete(key)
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

  def sign(cli)
    with_identity do |credentials|
      Release.run(*RCODESIGN, "sign", "--for-notarization", *credentials,
        "--binary-identifier", IDENTIFIER, "--code-signature-flags", "runtime",
        "--entitlements-xml-file", ".github/scripts/macos-signing/codex.entitlements.plist",
        "--timestamp-url", "http://timestamp.apple.com/ts01", "cli/#{cli}", "signed-codex")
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
