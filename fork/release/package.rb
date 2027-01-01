#!/usr/bin/env ruby

# [ag] Assemble fork packages for each target.
require "fileutils"
require_relative "release"
require_relative "archive"
require_relative "apple"

module Package
  ROOT = File.expand_path("../..", __dir__)
  CLI = "bin/codex"
  VOICE = "codex-resources/voice"
  MANIFEST = "#{VOICE}/manifest.json"
  HELPERS = %W[
    bin/codex-code-mode-host
    bin/codex-exec-server
    codex-path/rg
    #{VOICE}/bin/codex-voice-host
  ].freeze

  module_function

  def prepare_package(target)
    Archive.extract("downloads/codex-package-#{target}.tar.gz", "upstream")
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

end

if $PROGRAM_NAME == __FILE__
  case ARGV.fetch(0)
  when "extract" then Package.prepare_package(ENV.fetch("TARGET"))
  when "build" then Package.build_package(ENV.fetch("TARGET"), *ARGV.drop(1))
  when "prepare" then Package.prepare
  when "sign" then ApplePackage.sign(Package::CLI)
  when "assemble" then Package.assemble
  when "image" then ApplePackage.image
  when "sign-image" then ApplePackage.sign_image
  when "verify-image" then ApplePackage.verify_image
  when "notarize" then ApplePackage.notarize
  end
end
