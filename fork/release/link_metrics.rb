require "json"

module LinkMetrics
  module_function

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

  def executable_seconds(html)
    data = html[/^const UNIT_DATA = (\[.*?^\]);/m, 1]
    return unless data

    unit = JSON.parse(data).find do |item|
      item["name"] == "codex-cli" && item["target"].strip == 'codex "bin"'
    end
    unit&.fetch("duration")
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

  def optimized_modules(events)
    modules = events.select { |event| event["name"] == "Thin backend" }.map do |event|
      { module: File.basename(event.fetch("args").fetch("detail")), microseconds: event.fetch("dur") }
    end
    # LLD counts short events even when the trace omits their individual names.
    total = events.find { |event| event["name"] == "Total Thin backend" }
    count = total ? total.fetch("args").fetch("count") : 0
    [modules, count]
  end
end
