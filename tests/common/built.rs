//! Finds the programs that `cargo test` builds next to the tests.

use std::path::PathBuf;

/// `name` is relative to the folder with the finished programs, such as `examples/scan`.
///
/// `CARGO_BIN_EXE_...` would be a Windows path in Linux tests that were built on Windows. How deep
/// tests are below that folder depends on the version of Cargo, so this looks in each one above.
pub fn program(name: &str) -> PathBuf {
    let test = std::env::current_exe().unwrap();
    let name = PathBuf::from(name).with_extension(std::env::consts::EXE_EXTENSION);
    let mut places = test.ancestors().skip(1).map(|folder| folder.join(&name));
    // Some of these folders are called `storr` too.
    let program = places.find(|place| place.is_file());
    program.unwrap_or_else(|| panic!("{} is not above {}", name.display(), test.display()))
}
