#!/usr/bin/env ruby
# [ag] Measure each phase in a fresh Linux memory cgroup.
require "digest"
require "fileutils"
require "json"
require "tmpdir"

$stdout.sync = true
TEMP = ENV.fetch("RUNNER_TEMP")
TARGET = ENV.fetch("TARGET")
JOBS = Integer(ARGV.fetch(0))
METRICS = File.join(TEMP, "metrics")
BUILD = %W[cargo build --target #{TARGET} --release --timings --package codex-cli].freeze

def clock
  Process.clock_gettime(Process::CLOCK_MONOTONIC)
end

def counters(path)
  File.readlines(path).to_h do |line|
    key, value = line.split
    [key, Integer(value)]
  end
end

def measure(phase, *arguments)
  group = "/sys/fs/cgroup/codex-#{phase}"
  system("sudo", "mkdir", group, exception: true)
  peak = File.join(group, "memory.peak")
  File.read(peak)
  ENV["SCCACHE_SERVER_UDS"] = File.join(TEMP, "#{phase}.sock")
  puts "Starting #{phase} on #{TARGET} with #{arguments.join(' ')}"
  started = clock
  pid = fork do
    IO.popen(["sudo", "tee", "#{group}/cgroup.procs"], "w") { |io| io.puts Process.pid }
    abort "Failed to enter #{group}" unless $?.success?
    system("sccache", "--start-server", exception: true)
    processes = File.readlines("#{group}/cgroup.procs", chomp: true)
    abort "Missing sccache server in #{group}" unless processes.any? do |process|
      File.read("/proc/#{process}/comm").strip == "sccache"
    end
    exec(*BUILD, *arguments)
  end

  # File cache counts toward memory.peak. Sample anonymous memory separately.
  anonymous = 0
  until Process.waitpid(pid, Process::WNOHANG)
    anonymous = [anonymous, counters("#{group}/memory.stat").fetch("anon")].max
    sleep 0.5
  end
  status = $?
  elapsed = (clock - started).round(2)
  swap = "#{group}/memory.swap.peak"
  result = {
    target: TARGET, dependency_jobs: JOBS, phase: phase, seconds: elapsed,
    status: status.to_s, peak_bytes: Integer(File.read(peak)),
    sampled_anon_bytes: anonymous, events: counters("#{group}/memory.events"),
    pressure: File.read("#{group}/memory.pressure").lines.map(&:strip)
  }
  result[:swap_peak_bytes] = Integer(File.read(swap)) if File.exist?(swap)
  puts JSON.generate(result)
  File.write("#{METRICS}/#{phase}.json", JSON.pretty_generate(result))
  File.open(ENV.fetch("GITHUB_STEP_SUMMARY"), "a") do |summary|
    summary.puts "#### #{phase}"
    summary.puts "```json", JSON.pretty_generate(result), "```"
  end
  abort "Cargo failed during #{phase}: #{status}" unless status.success?
  system("sccache", "--show-stats", exception: true)
  system("sccache", "--stop-server", exception: true)
end

FileUtils.mkdir_p(METRICS)
system("nproc", exception: true)
system("free", "-b", exception: true)
helper = File.join(ENV.fetch("CARGO_TARGET_DIR"), TARGET, "release/bwrap")
ENV["CODEX_BWRAP_SHA256"] = Digest::SHA256.file(helper).hexdigest
system("cargo", "clean", exception: true)
ENV["RUSTC_WRAPPER"] = "sccache"
ENV["SCCACHE_DIR"] = Dir.mktmpdir("compiler-cache", TEMP)
measure("cold", "--lib", "--jobs", JOBS.to_s)
system("cargo", "clean", exception: true)
measure("warm", "--lib", "--jobs", JOBS.to_s)
measure("executable", "--bin", "codex", "--jobs", "default")
