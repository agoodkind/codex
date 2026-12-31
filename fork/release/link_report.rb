#!/usr/bin/env ruby

# [ag] Compare Linux ThinLTO objects across releases and separate LLD time from Cargo time.
require "digest"
require "json"

module LinkReport
  CACHE = "thinlto"
  HISTORY = "#{CACHE}/fork-removed.json"
  HISTORY_DEPTH = 10
  BEFORE = "link-report/before.json"
  TRACE = "link-report/lld.json"
  REPORT = "link-report/summary.json"
  TIMINGS = "codex-rs/target/cargo-timings/cargo-timing-*.html"

  module_function

  def snapshot
    Dir.glob("#{CACHE}/llvmcache-*").to_h { |path| [File.basename(path), File.size(path)] }
  end

  def cache_changes(before, after, history)
    added = after.keys - before.keys
    removed = before.keys - after.keys
    previous = history.flat_map { |entry| entry.fetch("removed") }
    {
      before_bytes: before.values.sum, before_count: before.size,
      after_bytes: after.values.sum, after_count: after.size,
      added: added, removed: removed, returned: added & previous
    }
  end

  # Read only objects that reappeared. Reading restored objects would refresh access times.
  def file_symbols(keys)
    symbols = {}
    keys.each_slice(100) do |batch|
      paths = batch.map { |key| File.join(CACHE, key) }
      key = batch.first
      IO.popen(["readelf", "--wide", "--symbols", *paths]) do |output|
        output.each_line do |line|
          key = File.basename(line.delete_prefix("File: ").strip) if line.start_with?("File: ")
          next unless line.match?(/\sFILE\s+LOCAL\s+\S+\s+ABS\s+\S/)

          symbols[key] ||= File.basename(line.split.last)
        end
      end
      raise "Cannot read the ThinLTO object symbols" unless $?.success?
    end
    symbols
  end

  def executable_seconds
    # The earlier sandbox helper build also writes a Cargo report.
    Dir.glob(TIMINGS).sort.reverse_each do |path|
      data = File.read(path)[/^const UNIT_DATA = (\[.*?^\]);/m, 1]
      next unless data

      unit = JSON.parse(data).find do |item|
        item["name"] == "codex-cli" && item["target"].strip == 'codex "bin"'
      end
      return unit.fetch("duration") if unit
    end
    raise "Cargo did not report the codex executable duration"
  end

  def durations(events, executable)
    totals = events.to_h { |event| [event.fetch("name"), event] }
    linker = totals.fetch("Total ExecuteLinker").fetch("dur") / 1_000_000.0
    lto = totals.fetch("Total LTO").fetch("dur") / 1_000_000.0
    thin = totals.fetch("Total Run ThinLTO").fetch("dur") / 1_000_000.0
    # Worker times overlap. Only the enclosing LLD spans measure elapsed time.
    {
      executable: executable, outside_linker: (executable - linker).round(6),
      linker: linker, linker_outside_lto: (linker - lto).round(6),
      other_lto: (lto - thin).round(6), thinlto: thin
    }
  end

  def summary(output, report)
    times = report.fetch(:seconds)
    cache = report.fetch(:cache)
    output.puts "### Linux executable build"
    output.puts
    output.puts "| Outside LLD | LLD outside LTO | Other LTO | ThinLTO | Executable total |"
    output.puts "| --- | --- | --- | --- | --- |"
    output.printf "| %.2f s | %.2f s | %.2f s | %.2f s | %.2f s |\n\n",
                  *times.values_at(:outside_linker, :linker_outside_lto, :other_lto, :thinlto, :executable)
    output.puts "LLD optimized #{report.fetch(:optimized_count)} modules."
    output.puts "The cache gained #{cache[:added].size} objects and removed #{cache[:removed].size}."
    if report[:previous_commit]
      output.puts "The dependency lockfile #{report[:lockfile_changed] ? 'changed' : 'stayed the same'} since the previous cache snapshot."
      output.puts "#{cache[:returned].size} new objects matched keys that a previous build removed."
    else
      output.puts "This snapshot starts the cache history."
    end
    output.puts
    output.puts "| ThinLTO cache | Objects | Uncompressed bytes |"
    output.puts "| --- | --- | --- |"
    output.puts "| Before | #{cache[:before_count]} | #{cache[:before_bytes]} |"
    output.puts "| After | #{cache[:after_count]} | #{cache[:after_bytes]} |"
  end

  def finish
    history = File.exist?(HISTORY) ? JSON.parse(File.read(HISTORY)) : []
    cache = cache_changes(JSON.parse(File.read(BEFORE)), snapshot, history)
    commit = ENV.fetch("GITHUB_SHA")
    lock = Digest::SHA256.file("codex-rs/Cargo.lock").hexdigest
    previous = history.last

    events = JSON.parse(File.read(TRACE)).fetch("traceEvents")
    times = durations(events, executable_seconds)
    modules = events.select { |event| event["name"] == "Thin backend" }.map do |event|
      { module: File.basename(event.fetch("args").fetch("detail")), microseconds: event.fetch("dur") }
    end
    # LLD counts short events even when the trace omits their individual names.
    total = events.find { |event| event["name"] == "Total Thin backend" }
    count = total ? total.fetch("args").fetch("count") : 0
    report = {
      commit: commit, target: ENV.fetch("TARGET"), seconds: times, cache: cache,
      lockfile_sha256: lock, previous_commit: previous&.fetch("commit"),
      lockfile_changed: previous && previous.fetch("lockfile_sha256") != lock,
      optimized_count: count, optimized_modules: modules,
      returned_modules: file_symbols(cache[:returned])
    }
    File.write(REPORT, JSON.pretty_generate(report))
    history << { commit: commit, lockfile_sha256: lock, removed: cache[:removed] }
    File.write(HISTORY, JSON.generate(history.last(HISTORY_DEPTH)))
    File.open(ENV.fetch("GITHUB_STEP_SUMMARY"), "a") { |file| summary(file, report) }
  end
end

if $PROGRAM_NAME == __FILE__
  case ARGV.fetch(0)
  when "before"
    Dir.mkdir("link-report")
    File.write(LinkReport::BEFORE, JSON.generate(LinkReport.snapshot))
  when "after"
    LinkReport.finish
  else
    abort "Specify before or after"
  end
end
