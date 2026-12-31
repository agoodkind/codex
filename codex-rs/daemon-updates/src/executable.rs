//! [ag] Inspect the target executable without starting it on the build host.
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use std::fs::File;
use std::path::Path;

use object::Object;
use object::ObjectSection;

pub fn executable_version(path: &Path, target: &str) -> Result<String> {
    use object::read::ReadCache;

    let data = ReadCache::new(File::open(path)?);
    match target {
        "aarch64-apple-darwin" => read_version(
            object::read::macho::MachOFile64::<object::Endianness, _>::parse(&data)?,
            "__codex_version",
            target,
        ),
        "x86_64-unknown-linux-musl" | "aarch64-unknown-linux-musl" => read_version(
            object::read::elf::ElfFile64::<object::LittleEndian, _>::parse(&data)?,
            ".codex_version",
            target,
        ),
        "x86_64-pc-windows-msvc" | "aarch64-pc-windows-msvc" => {
            read_version(object::read::pe::PeFile64::parse(&data)?, ".cdxver", target)
        }
        _ => anyhow::bail!("Unsupported fork target"),
    }
}

fn read_version<'data>(binary: impl Object<'data>, name: &str, target: &str) -> Result<String> {
    let expected = match target {
        "aarch64-apple-darwin" | "aarch64-unknown-linux-musl" | "aarch64-pc-windows-msvc" => {
            object::Architecture::Aarch64
        }
        "x86_64-unknown-linux-musl" | "x86_64-pc-windows-msvc" => object::Architecture::X86_64,
        _ => anyhow::bail!("Unsupported fork target"),
    };
    ensure!(
        binary.architecture() == expected,
        "Wrong CLI architecture for {}",
        target
    );
    let section = binary
        .section_by_name(name)
        .context("Missing fork version in the CLI")?;
    ensure!(section.size() <= 128, "Invalid CLI version length");
    let version = std::str::from_utf8(section.data()?)?;
    ensure!(
        codex_build_info::release_version(version).is_some(),
        "Invalid CLI fork version"
    );
    Ok(version.to_owned())
}
