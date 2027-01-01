#!/usr/bin/env ruby

# [ag] Verify the completed main test run before removing old snapshots.
require "json"
require "time"

module TestCache
  PREFIX = "sccache-X64-tests--"
  KEY = /\A#{PREFIX}([a-f0-9]{64})-(\d+)\z/
  KEEP = 2

  def self.obsolete(caches, successful_runs, trigger: nil)
    # Both pull request and main workflows display the name Checks.
    return [] if trigger && !successful_runs.include?(trigger)

    groups = Hash.new { |hash, lock| hash[lock] = [] }
    caches.each do |cache|
      next unless cache.fetch("ref") == "refs/heads/main"

      match = KEY.match(cache.fetch("key"))
      next unless match
      next unless successful_runs.include?(Integer(match[2]))

      groups[match[1]] << cache
    end
    groups.values.flat_map do |snapshots|
      snapshots.sort_by { |item| Time.iso8601(item.fetch("createdAt")) }.reverse.drop(KEEP)
    end
  end

  def self.list(*arguments)
    output = IO.popen(["gh", *arguments], &:read)
    abort "GitHub CLI could not list #{arguments.first} records" unless $?.success?
    JSON.parse(output)
  end

  def self.prune
    caches = list("cache", "list", "--ref", "refs/heads/main", "--key", PREFIX,
                  "--limit", "100", "--json", "id,ref,key,sizeInBytes,createdAt")
    runs = list("run", "list", "--workflow", "fork-check-main.yml", "--branch", "main",
                "--status", "success", "--limit", "100", "--json", "databaseId")
    successful = runs.map { |run| run.fetch("databaseId") }
    trigger = Integer(ENV.fetch("TEST_RUN_ID")) if ENV["GITHUB_ACTIONS"] == "true"
    obsolete(caches, successful, trigger: trigger).each do |item|
      id = Integer(item.fetch("id"))
      puts "Superseded test cache #{id} uses #{item.fetch("sizeInBytes")} bytes."
      system("gh", "cache", "delete", id.to_s, exception: true) if ARGV == ["--delete"]
    end
  end
end

TestCache.prune if $PROGRAM_NAME == __FILE__
