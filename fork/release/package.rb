#!/usr/bin/env ruby

require "base64"
require "securerandom"
require "tmpdir"
require_relative "release"

module Package
  PROGRAMS = %w[bin/codex bin/codex-code-mode-host bin/codex-exec-server codex-path/rg].freeze
  HELPER = "codex-voice-host"
  VOICE = "codex-resources/voice"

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
    value = ENV.fetch(key)
    raise "Set #{key} in the release environment" if value.empty?

    value
  end

  def with_identity
    Dir.mktmpdir do |dir|
      keychain = "#{dir}/release.keychain-db"
      certificate = "#{dir}/identity.p12"
      File.binwrite(certificate, Base64.strict_decode64(secret("APPLE_P12_BASE64")))
      unlock_code = SecureRandom.hex(32)
      run("security", "create-keychain", "-p", unlock_code, keychain)
      begin
        run("security", "unlock-keychain", "-p", unlock_code, keychain)
        run("security", "import", certificate, "-k", keychain, "-P", secret("APPLE_P12_PASSWORD"),
            "-T", "/usr/bin/codesign")
        run("security", "set-key-partition-list", "-S", "apple-tool:,apple:,codesign:",
            "-s", "-k", unlock_code, keychain)
        identities = Release.capture("security", "find-identity", "-v", "-p", "codesigning", keychain)
        identity = identities[/([A-F0-9]{40}) "Developer ID Application: .* \(#{team}\)"/, 1]
        raise "Import a valid Developer ID Application identity for APPLE_TEAM_ID" unless identity

        yield keychain, identity
      ensure
        run("security", "delete-keychain", keychain)
      end
    end
  end

  def libraries(root)
    paths = Dir.glob("#{root}/**/*.dylib")
    raise "Missing native voice libraries in #{root}" if paths.empty?

    paths
  end

  def entitlements(path)
    name = File.basename(path)
    return [] if name == "rg"
    return [] if name.end_with?(".dylib")

    ["--entitlements", ".github/scripts/macos-signing/#{name}.entitlements.plist"]
  end

  def sign
    programs = PROGRAMS.map { |name| "cli/#{name}" } + ["voice/#{HELPER}"]
    files = programs + libraries("voice/runtime")
    File.chmod(0o755, *files)
    with_identity do |keychain, identity|
      files.each do |path|
        run("codesign", "--force", "--timestamp", "--options", "runtime", "--keychain", keychain,
            "--sign", identity, "--identifier", "com.agoodkind.codex.#{File.basename(path)}",
            *entitlements(path), path)
      end
    end
  end

  def assemble
    run("python3", "third_party/voice/release_runtime.py", "seal", "--target", Release::TARGET,
        "--output", "voice/runtime")
    run("python3", "third_party/voice/assemble_package.py", "--package", "cli",
        "--helper", "voice/#{HELPER}", "--runtime", "voice/runtime", "--voice-target", Release::TARGET,
        "--build-commit", ENV.fetch("GITHUB_SHA"), "--release-version", Release.upstream,
        "--output", "package")
    Dir.chdir("package") { prepare_permissions }
    run("ditto", "-c", "-k", "--keepParent", "package", "package.zip")
  end

  def prepare_permissions
    binaries = PROGRAMS + ["#{VOICE}/bin/#{HELPER}"] + libraries(VOICE)
    Dir.glob("**/*", File::FNM_DOTMATCH).each do |path|
      raise "Unexpected symbolic link in package: #{path}" if File.symlink?(path)
      next if File.directory?(path)
      next if binaries.include?(path)

      File.chmod(0o644, path)
    end
  end

  def notarize
    Dir.mktmpdir do |dir|
      key = "#{dir}/notary.p8"
      File.binwrite(key, Base64.strict_decode64(secret("APPLE_API_KEY_BASE64")))
      response = Release.capture("xcrun", "notarytool", "submit", "package.zip", "--wait",
                                 "--timeout", "30m", "--key", key, "--key-id", secret("APPLE_KEY_ID"),
                                 "--issuer", secret("APPLE_ISSUER_ID"), "--output-format", "json")
      result = JSON.parse(response)
      raise "Apple did not accept submission #{result.fetch('id')}" unless result.fetch("status") == "Accepted"
    end
  end

  def verify_signature(path)
    raise "Expected arm64 for #{path}" unless Release.capture("lipo", "-archs", path) == "arm64"

    requirement = "anchor apple generic and certificate leaf[subject.OU] = \"#{team}\" " \
                  "and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and notarized"
    run("codesign", "--verify", "--strict", "--check-notarization", "-R=#{requirement}", path)
    details, status = Open3.capture2e("codesign", "-dvvv", path)
    raise "Missing hardened runtime or timestamp for #{path}" unless status.success? &&
      details.include?("(runtime)") && details.include?("Timestamp=")
  end

  def verify
    programs = PROGRAMS + ["#{VOICE}/bin/#{HELPER}"]
    (programs + libraries(VOICE)).each { |path| verify_signature(path) }
    manifest = JSON.parse(File.read("#{VOICE}/manifest.json"))
    manifest.fetch("sha256").each do |path, digest|
      raise "Unexpected digest for #{path}" unless Digest::SHA256.file(path).hexdigest == digest
    end
    expected = "codex-cli #{Release.upstream}+ag.#{ENV.fetch('CODEX_FORK_REVISION')}"
    actual = Release.capture("bin/codex", "--version")
    raise "Expected #{expected}, got #{actual}" unless actual == expected

    run("bin/codex", "--help")
    run("codex-path/rg", "--version")
  end

  def archive
    run("tar", "--no-mac-metadata", "-czf", Release::ARCHIVE, "-C", "package",
        "bin", "codex-package.json", "codex-resources", "codex-path")
    Dir.mktmpdir do |dir|
      run("tar", "-xzf", Release::ARCHIVE, "-C", dir)
      Dir.chdir(dir) { verify }
    end
    digest = Digest::SHA256.file(Release::ARCHIVE).hexdigest
    File.open(ENV.fetch("GITHUB_OUTPUT"), "a") { |file| file.puts "sha256=#{digest}" }
  end
end

if $PROGRAM_NAME == __FILE__
  case ARGV.fetch(0)
  when "sign" then Package.sign
  when "assemble" then Package.assemble
  when "notarize" then Package.notarize
  when "archive" then Package.archive
  else abort "Use sign, assemble, notarize or archive"
  end
end
