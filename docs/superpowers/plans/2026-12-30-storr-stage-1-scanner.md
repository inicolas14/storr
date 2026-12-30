# storr Stage 1: Scanner Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A tested parallel scanner for Windows and Linux that reports accurate folder sizes, timed against gdu on real drives.

**Architecture:** A platform `Lister` returns one folder's entries with on-disk sizes. Worker threads walk folders and send one message per folder. A single-threaded `Tree` applies messages, counts hard links once and keeps folder totals current. The tree never touches the disk, and the scanner never touches the tree.

**Tech Stack:** Rust 1.97, `windows-sys` 0.101 (Windows only), `tempfile` 3.27 (tests only). Threads and channels come from the standard library.

**Spec:** `docs/superpowers/specs/2026-12-30-storr-design.md`

## Where this fits

| Stage | Delivers | Plan |
|---|---|---|
| **1. Scanner** | Accurate, timed scanning | This document |
| 2. Treemap | Drive picker, live treemap, colours, motion | After the decision in Task 6 |
| 3. Cleanup | Marking, review, Recycle Bin, safety rules | After stage 2 |
| 4. Finding things | Filter, biggest files, lists, help | After stage 3 |
| 5. Release | README, builds, packages | After stage 4 |

Later stages are not planned yet because the spec says to revisit the approach if this stage disappoints.

## Global Constraints

- Package and crate name `storr`, MIT licence, edition 2024, `rust-version = "1.97"`.
- Windows and Linux only. macOS is out of scope.
- Nothing in this stage deletes, moves or changes a user's files. Tests write only inside folders they create.
- Default size is space used on disk. File size is also recorded.
- A hard-linked file counts once per scan, at the first place found. Later links count as zero and are flagged.
- Symbolic links, junctions and other mounted drives are not followed.
- Folders that cannot be read are recorded and counted, never fatal.
- Long Windows paths and names that are not valid Unicode must work.
- Under 100 MB of memory per million files. No slower than gdu; over 1.5 times slower stops the project for a rethink.
- The throwaway demo is a visual reference only. Copy no code from it.
- Do not push, publish or install system software. Each needs the user's go-ahead.
- Every task ends with `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` passing.

**Building on this PC:** if linking fails with `cannot open file 'msvcrt.lib'`, the Visual Studio 2026 C++ tools are still incomplete. Run cargo through the 2022 tools:
`cmd /c '"C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test'`

## Review Focus

1. `D:` typed without a slash: means the drive, not the current folder on that drive. (Task 1)
2. OneDrive folders, which Windows marks as special links: scanned like normal folders. (Task 1)
3. USB sticks and other drives without hard links: unrelated files are never merged because their IDs match. (Task 1)
4. A folder with thousands of files: every one is listed, though they do not fit in one request. (Task 1)
5. A path that is missing or is a file: a clear error, not an empty result. (Task 3)

## Files

| File | Responsibility |
|---|---|
| `src/lib.rs` | Module list |
| `src/entry.rs` | Shared types for one listed item |
| `src/listing/mod.rs` | `Lister` trait, picks the platform |
| `src/listing/windows.rs`, `linux.rs` | List one folder |
| `src/scanner.rs` | Threads, queue, messages, cancelling |
| `src/tree.rs` | Names, sizes, totals |
| `examples/scan.rs` | Bare command for timing and checking |
| `scripts/test-linux.ps1`, `scripts/compare-gdu.ps1` | Linux tests in WSL, timing |
| `.github/workflows/ci.yml` | Checks on both systems |

---

### Task 1: Package and Windows listing

**Files:** Create `Cargo.toml`, `LICENSE`, `.gitignore`, `.gitattributes`, `src/lib.rs`, `src/entry.rs`, `src/listing/mod.rs`, `src/listing/windows.rs` (unit tests inside it), `tests/listing_windows.rs`

**Interfaces — Produces:**

```rust
// entry.rs
pub enum EntryKind { File, Dir, Link, Mount, Other } // only Dir is ever opened
pub struct FileKey { pub volume: u64, pub file: u64 } // Copy, Eq, Hash
pub struct Entry { pub name: OsString, pub kind: EntryKind, pub apparent: u64, pub on_disk: u64, pub key: Option<FileKey> }
// listing/mod.rs
pub trait Lister: Send + Sync { fn list(&self, dir: &Path, out: &mut Vec<Entry>) -> io::Result<()>; }
pub fn normalize_root(path: &Path) -> io::Result<PathBuf>;
pub struct OsLister; // re-exported from the platform module
impl OsLister { pub fn for_root(root: &Path) -> io::Result<OsLister>; }
// listing/windows.rs
pub fn file_sizes(path: &Path) -> io::Result<FileSizes>; // slow per-file lookup, used for checking
pub struct FileSizes { pub apparent: u64, pub on_disk: u64, pub links: u32 }
```

- [ ] **Step 1: Create the package.** `LICENSE` is `../wka-gitvis/LICENSE` with the year 2026. `.gitattributes` is `* text=auto eol=lf` plus `*.png binary`. `windows-sys` goes under `[target.'cfg(windows)'.dependencies]` with features `Win32_Foundation`, `Win32_Security`, `Win32_Storage_FileSystem`, `Win32_System_SystemServices` (for `FILE_SUPPORTS_HARD_LINKS`). Commit `Cargo.lock`.

- [ ] **Step 2: Write failing unit tests** in `windows.rs` for `fn classify(attributes: u32, reparse_tag: u32) -> EntryKind` and `fn usable_key(volume: u64, file_id: i64, has_hard_links: bool) -> Option<FileKey>`

```rust
const DIR: u32 = 0x10; const REPARSE: u32 = 0x400;
assert_eq!(classify(DIR, 0), EntryKind::Dir);
assert_eq!(classify(0x20, 0), EntryKind::File);
assert_eq!(classify(DIR | REPARSE, 0xA000_0003), EntryKind::Link); // junction or mounted drive
assert_eq!(classify(REPARSE, 0xA000_000C), EntryKind::Link);       // symbolic link
assert_eq!(classify(DIR | REPARSE, 0x9000_001A), EntryKind::Dir);  // OneDrive folder
assert_eq!(classify(REPARSE, 0x9000_001A), EntryKind::File);       // OneDrive file
assert_eq!(usable_key(7, 42, true), Some(FileKey { volume: 7, file: 42 }));
assert_eq!(usable_key(7, 42, false), None);
assert_eq!(usable_key(7, 0, true), None);
assert_eq!(usable_key(7, -1, true), None);
```

- [ ] **Step 3: Write failing integration tests** in `tests/listing_windows.rs` (whole file `#![cfg(windows)]`), each in its own temporary folder:

| Test | Asserts |
|---|---|
| `reports_file_size_and_space_used` | 10,000-byte file: `apparent == 10_000`, `on_disk >= 10_000`, equal to `file_sizes` |
| `compressed_file_uses_less_space` | 1 MiB of zeros after `compact /c`: `on_disk < apparent` |
| `hard_links_share_a_key` | two links: equal `key`, both `Some` |
| `junction_is_a_link` | made with `cmd /c mklink /J`: `kind == Link` |
| `lists_every_file_in_a_big_folder` | 3,000 files with 100-character names: 3,000 distinct names |
| `handles_long_paths` | folder path over 400 characters: its file is listed |
| `handles_invalid_unicode_names` | name from `OsString::from_wide(&[0x61, 0xD800, 0x62])` returned unchanged |
| `denied_folder_is_an_error` | after `icacls <dir> /deny *S-1-1-0:(RD)`: `PermissionDenied`; remove the rule before the folder is dropped |
| `bare_drive_letter_means_the_drive` | `normalize_root("C:") == normalize_root("C:\\")` |
| `never_lists_dot_entries` | no entry named `.` or `..` |

- [ ] **Step 4: Run** `cargo test`. Expected: compile errors for the missing functions.

- [ ] **Step 5: Implement.**
  - `normalize_root`: turn `X:` into `X:\`, then `std::fs::canonicalize`, whose `\\?\` form allows long paths. Error with `NotADirectory` for files.
  - `for_root`: read the volume serial number and the `FILE_SUPPORTS_HARD_LINKS` flag with `GetVolumeInformationW`.
  - `list`: open with `FILE_LIST_DIRECTORY`, full sharing and `FILE_FLAG_BACKUP_SEMANTICS`, then call `GetFileInformationByHandleEx` with `FileIdBothDirectoryInfo` until `ERROR_NO_MORE_FILES`. Use an 8-byte-aligned 64 KiB buffer, reused per thread. Sizes are `EndOfFile` and `AllocationSize`. For reparse points, `EaSize` holds the tag.
  - `classify`: a tag with bit `0x2000_0000` set is a link. Any other tag is ignored.
  - Links report both sizes as 0.
  - `file_sizes`: open with `FILE_READ_ATTRIBUTES` and `FILE_FLAG_OPEN_REPARSE_POINT`, so cloud files are never downloaded, then read `FileStandardInfo`.
  - Every `unsafe` block has a `// SAFETY:` comment. Handles close on drop.

- [ ] **Step 6: Run** `cargo test`. Expected: all pass. If a size test fails because the bulk listing is wrong, stop and report it: that is the main risk this stage exists to find.

- [ ] **Step 7: Commit** `feat: list Windows folders with on-disk sizes`

---

### Task 2: Linux listing and automated checks

**Files:** Create `src/listing/linux.rs`, `tests/listing_linux.rs`, `scripts/test-linux.ps1`, `.github/workflows/ci.yml`. Modify `src/listing/mod.rs`.

**Interfaces — Consumes:** `Entry`, `Lister`, `normalize_root` from Task 1. **Produces:** `OsLister` on Linux with the same signatures.

- [ ] **Step 1: Write failing tests** in `tests/listing_linux.rs` (`#![cfg(target_os = "linux")]`):

| Test | Asserts |
|---|---|
| `space_used_counts_blocks` | 10,000-byte file: `apparent == 10_000`, `on_disk == blocks() * 512` |
| `sparse_file_uses_less_space` | `set_len(10 MiB)` with no data: `apparent == 10_485_760`, `on_disk < 1_048_576` |
| `hard_links_share_a_key` | two links: equal `Some` keys; an unlinked file has `None` |
| `symlink_is_a_link` | link to a folder: `kind == Link`, both sizes 0 |
| `other_file_systems_are_mounts` | listing `/`: `proc` has `kind == Mount` |
| `handles_non_utf8_names` | name `b"a\xFFb"` returned unchanged |
| `denied_folder_is_an_error` | mode `000`: `PermissionDenied`; skip when running as root |

- [ ] **Step 2: Implement** with `std::fs::read_dir`, `DirEntry::metadata` (does not follow links) and `MetadataExt`. A folder whose `dev()` differs from the root's is a `Mount`. `key` is set only for non-folders with `nlink() > 1`. A folder's own blocks go in its `on_disk`, with `apparent` 0, to match `du`. An entry that vanishes between listing and lookup is skipped. Sockets, pipes and devices are `Other`.

- [ ] **Step 3: Write `scripts/test-linux.ps1`.** It runs `cargo test --no-run --target x86_64-unknown-linux-musl --message-format=json` with `CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld`, then runs each test program in WSL Debian through `wslpath`. It exits non-zero if any fail. It needs `rustup target add x86_64-unknown-linux-musl` once.

- [ ] **Step 4: Run** `pwsh scripts/test-linux.ps1` and `cargo test`. Expected: both pass. If `rust-lld` cannot link the Linux build, ask the user before installing Rust inside Debian.

- [ ] **Step 5: Write `ci.yml`:** on push and pull request, run the format, clippy and test commands on `windows-latest` and `ubuntu-latest`. It first runs when the user agrees to push.

- [ ] **Step 6: Commit** `feat: list Linux folders and add automated checks`

---

### Task 3: Parallel scanner

**Files:** Create `src/scanner.rs`, `tests/scanner.rs`. Modify `src/lib.rs`.

**Interfaces — Consumes:** `Lister`, `Entry`, `EntryKind`, `normalize_root`, `OsLister`. **Produces:**

```rust
pub struct DirId(pub u32); // Copy, Eq, Hash; the root is DirId(0)
pub struct Found { pub entry: Entry, pub dir: Option<DirId> } // Some only for EntryKind::Dir
pub enum Message { Listed { dir: DirId, found: Vec<Found> }, Failed { dir: DirId, reason: String }, Done }
pub struct Scan { pub messages: std::sync::mpsc::Receiver<Message>, /* private */ }
pub fn scan(root: &Path, threads: usize) -> io::Result<Scan>; // normalizes, checks the root, uses OsLister
pub fn scan_with(root: PathBuf, lister: Arc<dyn Lister>, threads: usize) -> Scan;
pub fn default_threads() -> usize; // available_parallelism, limited to 2..=16 until Task 6 measures it
impl Drop for Scan { /* cancels */ }
```

- [ ] **Step 1: Write failing tests** using a stand-in `Lister` backed by a `HashMap<PathBuf, io::Result<Vec<Entry>>>`-like table:

| Test | Asserts |
|---|---|
| `lists_every_folder_once` | 3 levels, 50 folders, 8 threads: each `DirId` listed exactly once, then one `Done`, then the channel closes |
| `parents_arrive_before_children` | over 200 runs, a `DirId` is always announced in a `Found` before its own `Listed` or `Failed` |
| `failure_does_not_stop_the_scan` | one folder returns `PermissionDenied`, another `NotFound`: two `Failed`, all others `Listed`, then `Done` |
| `links_and_mounts_are_not_opened` | the stand-in records every path requested; no link or mount is among them |
| `dropping_a_scan_stops_it` | endless stand-in tree: after drop, listing calls stop increasing within 1 second |
| `one_thread_works` | same result set as 8 threads |
| `bad_root_is_an_error` | `scan` on a missing path gives `NotFound`; on a file gives `NotADirectory` |

- [ ] **Step 2: Implement.** Workers share a last-in-first-out queue behind a `Mutex` and `Condvar`, plus a count of unfinished folders. A worker sends a folder's `Listed` message **before** queueing its subfolders; this is what guarantees parents arrive first. The channel is `sync_channel(1024)`, so a slow reader limits memory. A failed send means cancelled. The worker that brings the unfinished count to zero sends `Done`.

- [ ] **Step 3: Run** `cargo test --test scanner` on Windows, then `pwsh scripts/test-linux.ps1`. Expected: pass.

- [ ] **Step 4: Commit** `feat: scan folders in parallel`

---

### Task 4: Size tree

**Files:** Create `src/tree.rs`, `tests/tree.rs`, `tests/scan_to_tree.rs`. Modify `src/lib.rs`.

**Interfaces — Consumes:** `Message`, `Found`, `DirId`, `Entry`, `EntryKind`. **Produces:**

```rust
pub struct NodeId(pub u32); // Copy, Eq, Hash
pub struct Sizes { pub apparent: u64, pub on_disk: u64 }
impl Tree {
    pub fn new(root: PathBuf) -> Tree;
    pub fn apply(&mut self, message: Message);
    pub fn root(&self) -> NodeId;
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId>;
    pub fn parent(&self, id: NodeId) -> Option<NodeId>;
    pub fn name(&self, id: NodeId) -> &OsStr;
    pub fn path(&self, id: NodeId) -> PathBuf;
    pub fn kind(&self, id: NodeId) -> EntryKind;
    pub fn sizes(&self, id: NodeId) -> Sizes;
    pub fn is_repeat_link(&self, id: NodeId) -> bool;
    pub fn unread(&self) -> &[(NodeId, String)];
    pub fn counts(&self) -> (u64, u64); // files, folders, excluding the root
    pub fn is_finished(&self) -> bool;
}
```

- [ ] **Step 1: Write failing tests** in `tests/tree.rs`, feeding hand-made messages:

| Test | Asserts |
|---|---|
| `totals_reach_the_root` | files of 100 and 50 bytes three levels apart: root `on_disk == 150`, each folder correct after every message |
| `hard_link_counts_once` | same key in two folders: total counts it once; exactly one is `is_repeat_link` with sizes 0 |
| `files_without_keys_are_never_merged` | two 10-byte files with `key: None`: total 20 |
| `path_joins_names` | rebuilds the full path, including an invalid-Unicode name |
| `unread_folders_are_recorded` | a `Failed` message: listed in `unread()` with its reason, total unaffected |
| `finished_only_after_done` | `is_finished()` is false, then true |

- [ ] **Step 2: Write a failing test** in `tests/scan_to_tree.rs`: a real temporary folder with files of 1,000 and 2,000 bytes at the top, a 3,000-byte file in `a/`, a second hard link to it in `b/`, and nothing else. Through `scan` and `Tree`: root `apparent == 6_000`, `counts() == (4, 2)`, nothing unread.

- [ ] **Step 3: Implement** within the memory target. A folder's children arrive in one message, so store nodes in one `Vec` with each folder's children side by side: first child index plus count. Keep all names in one shared byte buffer using `OsStr::as_encoded_bytes`. Track seen hard links in a `HashSet<FileKey>`. Each message adds its total to the folder and all its ancestors.

- [ ] **Step 4: Run** `cargo test` and `pwsh scripts/test-linux.ps1`. Expected: pass.

- [ ] **Step 5: Commit** `feat: keep live folder totals`

---

### Task 5: Bare scan command and accuracy check

**Files:** Create `examples/scan.rs`, `tests/scan_example.rs`

**Interfaces — Consumes:** `scan`, `default_threads`, `Tree`, `file_sizes`. **Produces:** `cargo run --release --example scan -- <path> [--threads N] [--audit N] [--json]`

- [ ] **Step 1: Write a failing test** that runs the example with `--json` on a temporary folder with a 5,000-byte file and checks the output has `"apparent":5000`, `"files":1`, `"unread":0`. A missing path exits with code 1 and names the path in its error.

- [ ] **Step 2: Implement.** Read arguments with `std::env::args_os`. Print the ten largest top-level items, both totals, files, folders, unread folders, repeat links, total milliseconds and milliseconds to the first message. `--json` prints the same numbers, without the item list, on one line. This is a development tool, not the product's command line.

- [ ] **Step 3: Add `--audit N`** (Windows only). After scanning, compare every Nth file with `file_sizes` and report: files checked, files that differ, the net difference in bytes and as a percentage of the checked total, and the ten largest differences. Files that cannot be opened are counted separately.

- [ ] **Step 4: Run** `cargo test`, then scan this repository with `--audit 1`. Expected: pass, with a difference under 0.5%.

- [ ] **Step 5: Commit** `feat: add scan command for timing and checking`

---

### Task 6: Time it and decide

**Files:** Create `scripts/compare-gdu.ps1`, `docs/scanner-results.md`. Modify `default_threads` in `src/scanner.rs` if the numbers call for it.

- [ ] **Step 1: Get gdu.** Download the official Windows build of the latest gdu release into the session scratch folder and check its published checksum if there is one. Do not install it. Read `gdu --help` for the non-interactive options before using them.

- [ ] **Step 2: Write `compare-gdu.ps1 -Path <drive> -Runs 5`.** It alternates which program goes first, drops the first pair as warm-up and reports median, fastest and slowest time, plus peak memory for each. Runs are never simultaneous.

- [ ] **Step 3: Pick thread counts.** On the spinning disk and on one SSD, time 1, 4, 8, 12 and 24 threads, three runs each. Cached runs hide disk behaviour, so also note the first run of the session for each drive. If one setting is not within 10% of the best on both, make `default_threads` depend on the drive type and add a test for that rule.

- [ ] **Step 4: Measure** all three drives against gdu, and audit each with `--audit 20`. Compare each total with the drive's used space.

- [ ] **Step 5: Write `docs/scanner-results.md`:** machine and drive types, times, memory per million files, milliseconds to first message, audit differences, unread folders and unexplained space. Include no personal file or folder names.

- [ ] **Step 6: Decide with the user:**

| Result | Next |
|---|---|
| No slower than gdu, audit difference 0.5% or less | Plan stage 2 |
| 1 to 1.5 times slower | Report where the time goes and propose fixes, then plan stage 2 |
| Over 1.5 times slower, or audit difference above 0.5% | Stop and revisit the approach |
| Over 100 MB per million files | Report it with a proposed fix |

- [ ] **Step 7: Commit** `docs: record scanner timings`
