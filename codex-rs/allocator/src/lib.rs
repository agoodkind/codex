//! [ag] Select the memory allocator for release executables.
//!
//! ThinLTO copies allocator functions into most modules. The release stamp changes the
//! executable crate in every build. A separate crate keeps those copies reusable.

#[cfg(all(
    target_os = "linux",
    target_env = "musl",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;
