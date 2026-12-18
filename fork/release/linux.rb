#!/usr/bin/env ruby

# [ag] Install the CLI and sandbox from the same upstream Cargo build.
require_relative "package"

module LinuxPackage
  BWRAP = "codex-resources/bwrap"
  BINARIES = { Package::CLI => "codex", BWRAP => "bwrap" }.freeze

  module_function

  def assemble(target, cargo_target_dir)
    release = File.expand_path(File.join(cargo_target_dir, target, "release"))
    Package.install_binaries(BINARIES.transform_values { |name| File.join(release, name) })
  end

  def verify_sandbox
    raise "Wrong sandbox helper" unless Digest::SHA256.file(BWRAP).hexdigest == ENV.fetch("CODEX_BWRAP_SHA256")
  end

  def package(target)
    assemble(target, ENV.fetch("CARGO_TARGET_DIR"))
    required = [*BINARIES.keys, *Package::HELPERS.keys]
    digest = Package.verify_archive("codex-#{target}.tar.gz", required) do |expected|
      verify_sandbox
      raise "Wrong Linux CLI version" unless Release.capture(Package::CLI, "--version") == "codex-cli #{expected}"
    end
    architecture = target.split("-").first
    File.open(ENV.fetch("GITHUB_OUTPUT"), "a") { |file| file.puts "#{architecture}=#{digest}" }
  end
end

if $PROGRAM_NAME == __FILE__
  target = ENV.fetch("TARGET")
  abort "Unsupported Linux target #{target}" unless Release::LINUX.include?(target)

  case ARGV.fetch(0)
  when "prepare" then Package.prepare_package(target)
  when "package" then LinuxPackage.package(target)
  else abort "Use prepare or package"
  end
end
