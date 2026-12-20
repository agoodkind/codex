#!/usr/bin/env ruby

# [ag] Measure one Cargo step, including compiler processes that sccache starts.
require "etc"
require "tempfile"

def join_build_group
  group = "/sys/fs/cgroup/codex-#{Process.pid}"
  system("sudo", "mkdir", group, exception: true)
  IO.popen(["sudo", "tee", "#{group}/cgroup.procs"], "w") { |io| io.puts Process.pid }
  abort "Cannot join #{group}" unless $?.success?
  File.read("#{group}/memory.peak")
  group
end

def cpu_seconds(group)
  usage = File.readlines("#{group}/cpu.stat").find { |line| line.start_with?("usage_usec ") }
  Integer(usage.split.fetch(1)) / 1_000_000.0
end

def report(arguments, elapsed, utilization, memory, rss)
  cpus = Etc.nprocessors
  jobs = arguments.fetch(arguments.index("--jobs") + 1)
  jobs = cpus if jobs == "default"
  total_kib = Integer(File.read("/proc/meminfo")[/^MemTotal:\s+(\d+)/, 1])

  File.open(ENV.fetch("GITHUB_STEP_SUMMARY"), "a") do |summary|
    summary.puts "### #{ENV.fetch("BUILD_PHASE")} on #{ENV.fetch("TARGET")}"
    summary.puts
    summary.printf "Runner capacity is %d CPUs and %.1f GiB of memory.\n\n", cpus, total_kib / 1024.0**2
    summary.puts "| Cargo jobs | Wall time | CPU use | Peak memory including file cache | Peak process RSS |"
    summary.puts "| --- | --- | --- | --- | --- |"
    summary.printf "| %d | %.2f s | %.0f%% | %.1f MiB | %.1f MiB |\n", jobs, elapsed, utilization, memory, rss
  end
end

def measure(group, arguments)
  # Keep diagnostic logging out of sccache keys.
  ENV["CARGO_LOG"] = "cargo::compiler::fingerprint=info" if ENV["RUNNER_DEBUG"] == "1"
  config = ["--config", 'env.CARGO_LOG.value=""', "--config", "env.CARGO_LOG.force=true"]
  Tempfile.create("cargo-peak") do |peak|
    cpu = cpu_seconds(group)
    start = Process.clock_gettime(Process::CLOCK_MONOTONIC)
    system("/usr/bin/time", "-o", peak.path, "-f", "%M", "cargo", *arguments, *config)
    status = $?
    elapsed = Process.clock_gettime(Process::CLOCK_MONOTONIC) - start
    utilization = 100 * (cpu_seconds(group) - cpu) / elapsed
    memory = Integer(File.read("#{group}/memory.peak")) / 1024.0**2
    rss = Integer(peak.readlines.last) / 1024.0
    report(arguments, elapsed, utilization, memory, rss)
    exit(status.exitstatus || 1) unless status.success?
  end
end

def build(group, arguments)
  ENV["SCCACHE_SERVER_UDS"] = File.join(ENV.fetch("RUNNER_TEMP"), "#{Process.pid}.sock")
  system("sccache", "--start-server", exception: true)
  begin
    measure(group, arguments)
  ensure
    system("sccache", "--stop-server", exception: true)
  end
end

build(join_build_group, ARGV) if $PROGRAM_NAME == __FILE__
