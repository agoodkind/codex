#!/usr/bin/env ruby

# [ag] Install the CLI and sandbox from the same upstream Cargo build.
require_relative "package"

module LinuxPackage
  BWRAP = "codex-resources/bwrap"

  module_function

  def package(target)
    release = File.expand_path(File.join(ENV.fetch("CARGO_TARGET_DIR"), target, "release"))
    Package.build_package(target, "#{release}/codex", "--bwrap-bin", "#{release}/bwrap")
    Dir.chdir("package") do
      digest = Digest::SHA256.file(BWRAP).hexdigest
      raise "Wrong sandbox helper" unless digest == ENV.fetch("CODEX_BWRAP_SHA256")

      actual = Release.run(Package::CLI, "--version", capture: true)
      raise "Wrong Linux CLI version" unless actual == "codex-cli #{Release.build_version}"
    end
  end
end

target = ENV.fetch("TARGET")

case ARGV.fetch(0)
when "prepare" then Package.prepare_package(target)
when "package" then LinuxPackage.package(target)
else abort "Use prepare or package"
end
