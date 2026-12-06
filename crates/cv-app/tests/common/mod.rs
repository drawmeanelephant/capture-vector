//! Shared installers for integration-test fake executables.

/// Never write the executable inode in this process: a sibling fork could
/// inherit that fd and make Linux exec fail with ETXTBSY
/// (rust-lang/rust#114554). The executable is a symlink to the checked-in
/// trampoline; only the sibling script it reads is written here.
#[cfg(unix)]
pub fn install_executable(bin: &std::path::Path, contents: &str) {
    let script = bin.with_added_extension("contents");
    let staging = script.with_added_extension("staging");
    std::fs::write(&staging, contents).unwrap();
    std::fs::rename(&staging, &script).unwrap();
    if bin.symlink_metadata().is_ok() {
        std::fs::remove_file(bin).unwrap();
    }
    std::os::unix::fs::symlink(
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/common/fake-runner"),
        bin,
    )
    .unwrap();
}
