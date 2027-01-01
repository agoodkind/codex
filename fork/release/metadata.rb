# [ag] Compute release metadata from the build inputs.
module ReleaseMetadata
  TARGET = "aarch64-apple-darwin"
  ARCHIVE = "codex-#{TARGET}.tar.gz"
  IMAGE = "codex-#{TARGET}.dmg"
  LINUX = %w[
    x86_64-unknown-linux-musl
    aarch64-unknown-linux-musl
  ].freeze
  WINDOWS = %w[
    x86_64-pc-windows-msvc
    aarch64-pc-windows-msvc
  ].freeze
  REVISION_SEPARATOR = "+ag."

  def fork_version(base, revision)
    "#{base}#{REVISION_SEPARATOR}#{revision}"
  end

  def next_version(base, tag)
    latest, previous_revision = tag.split(REVISION_SEPARATOR, 2)
    revision = 1
    revision += Integer(previous_revision) if latest == "v#{base}"

    fork_version(base, revision)
  end

  def package_metadata(version:, digest:, image:, linux:, windows:)
    base, revision = version.split(REVISION_SEPARATOR, 2)
    sums = ["#{digest}  #{ARCHIVE}", "#{image}  #{IMAGE}"]
    linux.each do |target, sha|
      sums << "#{sha}  codex-#{target}.tar.gz"
    end
    windows.each do |target, sha|
      sums << "#{sha}  codex-#{target}.zip"
    end

    metadata = {
      upstream: base,
      revision: Integer(revision),
      tag: "v#{version}",
      sha256: digest,
      dmg_sha256: image,
      linux: linux,
      windows: windows
    }
    [metadata, sums]
  end

  def failure_detail(jobs)
    failures = []

    jobs.each do |job|
      next if %w[success skipped neutral].include?(job.fetch("conclusion"))

      steps = job.fetch("steps", [])
      failed_step = steps.find { |step| step["conclusion"] == "failure" }
      stage = job.fetch("name")
      step_name = failed_step&.fetch("name")
      stage = "#{stage} / #{step_name}" unless step_name.nil?
      failures << stage
    end

    return "Release failed" if failures.empty?

    "Release failed during #{failures.join(', ')}"
  end
end
