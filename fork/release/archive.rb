require "fileutils"
require "rubygems/package"
require "zlib"

module Archive
  module_function

  def extract(archive, destination)
    Dir.mkdir(destination)
    Zlib::GzipReader.open(archive) do |gzip|
      Gem::Package::TarReader.new(gzip) do |tar|
        tar.each do |entry|
          # Ignore extended tar metadata and use only regular file headers.
          next if %w[x g].include?(entry.header.typeflag)

          next if entry.directory?

          path = File.join(destination, entry.full_name)
          FileUtils.mkdir_p(File.dirname(path))
          File.open(path, "wbx", entry.header.mode & 0o755) { |file| IO.copy_stream(entry, file) }
        end
      end
    end
  end
end
