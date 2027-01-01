#!/usr/bin/env ruby

# [ag] Check release measurements and test cache retention without GitHub credentials.
require "minitest/autorun"
require_relative "link_metrics"
require_relative "test_cache"

class ReleaseCacheTest < Minitest::Test
  def test_only_prior_removals_count_as_returning_objects
    before = { "old" => 55, "kept" => 25 }
    after = { "kept" => 25, "new" => 10, "back" => 5 }
    changes = LinkMetrics.cache_changes(before, after, [{ "removed" => %w[back kept] }])

    assert_equal ["back"], changes[:returned]
    assert_equal ["old"], changes[:removed]
    assert_equal %w[new back], changes[:added]
    assert_equal [2, 80, 3, 40], changes.values_at(:before_count, :before_bytes, :after_count, :after_bytes)
    assert_empty LinkMetrics.cache_changes({}, after, [])[:returned]
  end

  def test_wall_time_excludes_overlapping_worker_totals
    events = [
      { "name" => "Total ExecuteLinker", "dur" => 9_000_000 },
      { "name" => "Total LTO", "dur" => 8_000_000 },
      { "name" => "Total Run ThinLTO", "dur" => 7_500_000 },
      { "name" => "Total Thin backend", "dur" => 14_000_000 }
    ]
    times = LinkMetrics.durations(events, 12)
    assert_equal [3, 1, 0.5, 7.5], times.values_at(:outside_linker, :linker_outside_lto, :other_lto, :thinlto)
    assert_raises(KeyError) { LinkMetrics.durations([], 12) }
  end

  def snapshot(id, lock = "a")
    { "ref" => "refs/heads/main", "id" => id, "createdAt" => Time.at(id).utc.iso8601,
      "key" => "sccache-X64-tests--#{lock * 64}-#{id}" }
  end

  def test_only_superseded_successful_main_snapshots_are_eligible
    caches = [
      snapshot(5), snapshot(2), snapshot(4), snapshot(3),
      snapshot(1, "b"), snapshot(6, "b"),
      snapshot(1).merge("ref" => "refs/pull/1/merge"),
      snapshot(1).merge("key" => "thinlto-aarch64-unknown-linux-musl-1"),
      snapshot(1).merge("key" => "sccache-X64-tests--unknown-1")
    ]

    successful = [1, 2, 3, 4, 6]
    assert_equal [snapshot(2)], TestCache.obsolete(caches, successful, trigger: 6)
    assert_empty TestCache.obsolete(caches, successful, trigger: 5)
    assert_empty TestCache.obsolete(caches, [1, 2, 3, 6])
  end
end
