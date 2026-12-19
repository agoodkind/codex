#!/usr/bin/env ruby

# [ag] Install the CLI and sandbox from the same upstream Cargo build.
require_relative "package"

module LinuxPackage
  module_function

  def package(target)
    release = File.expand_path(File.join(ENV.fetch("CARGO_TARGET_DIR"), target, "release"))
    Package.build_package(target, "#{release}/codex", "--bwrap-bin", "#{release}/bwrap")
  end
end

target = ENV.fetch("TARGET")

case ARGV.fetch(0)
when "prepare" then Package.prepare_package(target)
when "package" then LinuxPackage.package(target)
else abort "Use prepare or package"
end
