#!/usr/bin/env ruby
# [ag] Use release measurement and record memory pressure for each macOS build.
require "fileutils"
require "json"
require "tmpdir"
require_relative "release/measure"

$stdout.sync = true
MODE = ARGV.fetch(0)
TEMP = ENV.fetch("RUNNER_TEMP")
RESULTS = File.join(TEMP, MODE)
COMMON = %W[build --locked --target #{ENV.fetch("TARGET")} --release --timings --package codex-cli].freeze
STEPS = {
  "split" => {"dependencies" => %w[--lib --jobs 2], "executable" => %w[--bin codex --jobs default]},
  "single" => {"cli" => %w[--bin codex --jobs 4]}
}.fetch(MODE)

def counters(path)
  File.readlines(path).to_h do |line|
    key, value = line.split
    [key, Integer(value)]
  end
end

def clock
  Process.clock_gettime(Process::CLOCK_MONOTONIC)
end

def benchmark(phase, args)
  ENV["BUILD_PHASE"] = "#{MODE}-#{phase}"
  puts "Starting #{ENV.fetch("BUILD_PHASE")} with #{args.join(" ")}"
  start = clock
  pid = fork { build(join_build_group, COMMON + args) }
  group = "/sys/fs/cgroup/codex-#{pid}"
  anonymous = 0
  until Process.waitpid(pid, Process::WNOHANG)
    stat = "#{group}/memory.stat"
    if File.file?(stat)
      anonymous = [anonymous, counters(stat).fetch("anon")].max
    end
    sleep 0.5
  end
  status = $?
  elapsed = clock - start
  result = {
    mode: MODE, phase: phase, seconds: elapsed.round(2), status: status.to_s,
    peak_bytes: Integer(File.read("#{group}/memory.peak")),
    sampled_anon_bytes: anonymous,
    swap_peak_bytes: Integer(File.read("#{group}/memory.swap.peak")),
    pressure: File.readlines("#{group}/memory.pressure", chomp: true),
    events: counters("#{group}/memory.events"),
    cpu_seconds: cpu_seconds(group).round(2)
  }
  puts JSON.generate(result)
  File.write("#{RESULTS}/#{phase}.json", JSON.pretty_generate(result))
  abort "Cargo failed in #{phase}: #{status}" unless status.success?
end

FileUtils.mkdir_p(RESULTS)
system("nproc", exception: true)
system("free", "-b", exception: true)
Dir.mktmpdir("sccache-#{MODE}", TEMP) do |cache|
  ENV["SCCACHE_DIR"] = cache
  %w[cold warm].each do |pass|
    system("cargo", "clean", exception: true)
    STEPS.each { |name, args| benchmark("#{pass}-#{name}", args) }
    binary = "target/#{ENV.fetch("TARGET")}/release/codex"
    system("file", binary, exception: true)
    abort "Missing executable: #{binary}" unless File.executable?(binary)
  end
end
