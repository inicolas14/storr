# storr Stage 3: Cleanup Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Mark files and folders in the treemap, review them, and move them to the Recycle Bin (Trash on Linux), with no way to delete anything permanently.

**Architecture:** A new `cleanup` module decides what may move and moves it, one item at a time on its own thread, reporting each result. It has three parts that can be tested alone: protected places, item identity, and the bin of each system. `App` holds marks and the review panel, and reaches `cleanup` only through functions it is given, as it does for scans.

**Tech Stack:** Rust 1.97, `ratatui` 0.30, `windows` 0.62 (new, for the shell's COM interfaces), `windows-sys` 0.101, `rustix` 1.1, `libc` 0.2 (new, Linux only, for local time).

**Spec:** `docs/superpowers/specs/2026-12-30-storr-design.md`, sections "Cleaning up" and "Keys".

## What was tried first

Measured on this PC with throwaway files. The Recycle Bin was empty before and after.

| Finding | What it means here |
|---|---|
| Windows' usual delete call, `IFileOperation::DeleteItem`, deletes permanently what it cannot recycle (documented in the `trash` crate's source, not tried) | Never use it. `ITransferSource::RecycleItem` only recycles |
| `RecycleItem` refused a 40 GB file, a folder holding one, a folder of two 15 GB files (limit 26 GB) and a file on a network path. Each stayed where it was | The base for the no-permanent-delete rule |
| Two 15 GB files, one after the other, were both accepted: 32 GB in a 26 GB bin. Windows is widely reported to drop the oldest items of an over-full bin | storr must not go over the limit, or it could destroy things recycled earlier |
| The shell refuses `\\?\` paths, and reads `dot.` as **another file** called `dot` | Pass the plain path, then check that the shell found the same item |
| Paths of 485 characters, broken Unicode, read-only files and folders holding a junction all worked. The junction's target was untouched | No special handling |
| A file in use, or a folder holding one, stayed whole | Report it and go on |
| A folder of 5,000 files took 1.1 s | Moving needs its own thread and visible progress |
| `trash` 5.4.2 is the final release and unmaintained. On Linux it copies between drives and then deletes the original | Write our own, small, and rename-only |

## Additions to the design

The design leaves these open, or they came out of the trial. All are **(call)**, open to change. Task 9 adds them to the design document.

- Moving something that would take the bin over its size limit is refused.
- Files and folders in a synced cloud folder (OneDrive, Proton Drive) cannot be marked, because deleting there also deletes on other devices.
- Links, mounted drives and special files cannot be marked. Neither can folders that hold a mounted drive or could not be read completely.
- On Linux, items move only within their own drive. storr never copies and deletes.
- Rescanning a drive, or leaving its unfinished scan, forgets its marks and says so.
- Hard links: when the counted copy moves, the others still show 0 B until a rescan.

## Global Constraints

- Everything in stage 2's Global Constraints still applies, except that storr now moves items to the bin. Nothing else may change a user's files.
- **Never delete permanently.** No call to `DeleteItem`, `DeleteFileW`, `RemoveDirectoryW`, `SHFileOperation`, `SHEmptyRecycleBin`, `std::fs::remove_*`, `unlink` or `rmdir` on a user's item. The only file storr may remove is a `.trashinfo` it created moments before, when the move it was for failed.
- If an item cannot go to the bin, leave it alone and say why. Successful moves stand.
- Items can be marked during a scan. Moving waits until it finishes.
- Marked tiles are yellow with a `✓`. Selected and marked: the selected colour, and keeps its `✓`. The review panel uses the default text colour.
- Nodes in the tree stay 32 bytes. A frame at 211x57 stays under 5 ms.
- Tests touch only files they create, in temporary folders. Tests that use the real Recycle Bin remove only their own entries from it.
- Work on branch `stage-3-cleanup`. Commit with the `komit` skill, without attribution lines. No pushing without a go-ahead.
- Every task ends with format, clippy and tests passing on both systems (`cargo test` and `pwsh scripts/test-linux.ps1`).

## Review Focus

1. A name the shell reads as another file, such as `dot.` next to `dot`: refused, and both files stay. (Task 5)
2. A parent folder swapped for a link between marking and moving: refused, and the link's target is untouched. (Task 3)
3. A bin that already holds things and has little room: refused before Windows can drop older items. (Task 5)
4. Quitting while a large folder is moving: the current item finishes, the rest stay, and nothing is left half done. (Tasks 6 and 9)
5. The treemap after a move: totals, "not visible to storr", pages and the selection stay right without a rescan. (Tasks 1 and 7)

## Files

| File | Responsibility |
|---|---|
| `src/tree.rs` | Take out an item, find what makes a folder unsafe to move |
| `src/cleanup/mod.rs` | What a target is, the order of checks, the worker thread |
| `src/cleanup/protected.rs` | Places that must stay |
| `src/cleanup/identity.rs` | What is really at a path right now |
| `src/cleanup/bin_windows.rs`, `bin_linux.rs` | Moving one item into the bin |
| `src/ui/marks.rs` | Marks and their totals |
| `src/ui/app.rs`, `src/ui/draw.rs`, `src/ui/palette.rs` | Keys, panel state, painting |
| `src/main.rs` | Keys, wiring, finishing before quitting |

---

### Task 1: Taking items out of the tree

**Interfaces — Produces:**

```rust
impl Tree {
    pub fn remove(&mut self, id: NodeId);              // not the root; twice is harmless
    pub fn child_count(&self, id: NodeId) -> usize;
    pub fn is_inside(&self, id: NodeId, folder: NodeId) -> bool; // also true for the folder itself
    pub fn has_mount(&self, folder: NodeId) -> bool;   // at any depth
    pub fn has_unread(&self, folder: NodeId) -> bool;  // at any depth
}
```

- [ ] **Step 1: Write failing tests** in `tests/tree.rs`

| Test | Asserts |
|---|---|
| `removing_closes_the_gap` | after removing `a/big` (90) from `a` (100) in a root of 150: `a` is 10, the root is 60, `children(a)` no longer lists it, `child_count(a)` is one less |
| `removing_a_folder_takes_everything_in_it` | its size leaves every parent once; `unread()` no longer lists folders inside it |
| `removing_twice_changes_nothing` | sizes are the same after the second call |
| `finds_mounts_and_unread_folders_deep_down` | both are true for a folder three levels above one, and false for its sibling |
| `nodes_stay_small` (exists) | still 32 bytes |

- [ ] **Step 2: Implement.** `Node` gets a `removed: bool`, which fits in its padding. Node numbers never change, because marks and tiles refer to them. `children` skips removed nodes and loses its exact length, so `App::header` and `App::notice` use `child_count`.

- [ ] **Step 3: Commit** `feat(tree): take items out without a rescan`

---

### Task 2: Protected places

**Interfaces — Produces:**

```rust
pub struct Protected { pub whole: Vec<PathBuf>, pub itself: Vec<PathBuf>, pub synced: Vec<PathBuf> }
impl Protected {
    pub fn here() -> Protected;                               // this PC's places
    pub fn why_not(&self, path: &Path) -> Option<String>;     // pure, no file system calls
}
```

- [ ] **Step 1: Write failing tests** with hand-made lists, plus one on `here()`

| Test | Asserts |
|---|---|
| `whole_places_cover_their_contents` | `C:\Windows`, `C:\Windows\Temp\x` and `c:\WINDOWS` are refused; `C:\WindowsOld` is not |
| `other_places_cover_only_themselves` | `C:\Users\me` is refused, `C:\Users\me\Downloads` is not |
| `folders_above_protected_ones_are_refused` | with `D:\Work\Home` protected, `D:\Work` is refused and `D:\Work\Other` is not |
| `system_items_on_every_drive` | `pagefile.sys`, `hiberfil.sys`, `swapfile.sys`, `$Recycle.Bin`, `System Volume Information`, `Recovery`, `Boot`, `EFI`, `bootmgr` directly on any drive are refused; `D:\old\pagefile.sys` is not |
| `drive_roots_are_refused` | `C:\`, `\\?\D:\`, and `/` on Linux |
| `long_form_paths_count_too` | `\\?\C:\Windows` is refused |
| `synced_folders_are_refused` | the folder, its contents and any folder above it |
| Linux: `system_folders` | the spec's list; also `/lost+found`, `.Trash`, `.Trash-1000` and the home trash; `/usrlocal` is not refused; case matters |
| `here_knows_this_pc` | on Windows the system folder and the profile are refused; on Linux `$HOME` is |

- [ ] **Step 2: Implement.**
  - Compare whole path components after dropping `\\?\`; on Windows with `CompareStringOrdinal` ignoring case.
  - Windows places come from `SHGetKnownFolderPath`: Windows (whole); UserProfiles, Profile, ProgramData and both ProgramFiles (itself).
  - Synced folders: paths under `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SyncRootManager\*\UserSyncRoots`. Task 3 adds a second check for ones missing there.
  - Add the canonical form of every place too, in case a home folder is reached through a link.
  - Messages: `Windows needs this`, `The system needs this` (Linux), `This holds something the system needs`, `Your profile folder has to stay. You can mark what's in it`, `This folder syncs with the cloud. Deleting here would delete it on your other devices too`.

- [ ] **Step 3: Commit** `feat(cleanup): protect system and synced folders`

---

### Task 3: What is really there

**Interfaces — Produces:**

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemId { pub volume: u64, pub file: u128 }
pub struct Seen { pub kind: EntryKind, pub id: ItemId }
/// Fails if anything on the way to it is a link.
pub fn look(path: &Path) -> io::Result<Seen>;
pub fn is_synced(path: &Path) -> bool; // always false on Linux
```

- [ ] **Step 1: Write failing tests** in `tests/cleanup.rs`

| Test | Asserts |
|---|---|
| `same_item_same_id` | two looks agree, also after renaming the file |
| `a_replaced_file_has_another_id` | delete and create again under the same name while the first is held open: ids differ |
| `links_are_links` | a symbolic link (Linux) or junction (Windows) is `Link`, not what it points to |
| `a_linked_parent_is_an_error` | `top/link/file`, where `link` leads to another folder, fails |
| `long_paths_and_odd_names` | works for 400 characters, and `dot.` differs from `dot` |

- [ ] **Step 2: Implement.**
  - Windows: open with `FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS` and read `FileIdInfo`, or the older file index where that is not supported. Compare `GetFinalPathNameByHandleW` with the path asked for, ignoring case; if they differ, a parent is a link. Share the kind logic with `listing/windows.rs` instead of copying it.
  - Linux: from `/`, open one component at a time with `O_PATH | O_NOFOLLOW`; device and inode are the id. A folder on another device than its parent is a `Mount`.
  - `is_synced`: `CfGetSyncRootInfoByPath` succeeds. It took under 1 ms.

- [ ] **Step 3: Commit** `feat(cleanup): recognise replaced items and links`

---

### Task 4: Trash on Linux

**Interfaces — Produces** (Task 5 has the same trait):

```rust
pub struct Target { pub path: PathBuf, pub kind: EntryKind, pub id: ItemId, pub bytes: u64 } // Clone; bytes: file size
pub trait Bin { fn put(&mut self, target: &Target) -> Result<(), String>; }
pub struct OsBin;
impl OsBin { pub fn open() -> io::Result<OsBin>; }          // both systems
impl OsBin { pub fn with_home(trash: PathBuf) -> OsBin; }   // Linux, for tests
```

- [ ] **Step 1: Write failing tests** in `tests/bin_linux.rs`, all inside temporary folders

| Test | Asserts |
|---|---|
| `moves_a_file_and_a_folder` | gone from its place, in `files/` with its contents, and `info/<name>.trashinfo` holds `[Trash Info]`, the path and a local date as `YYYY-MM-DDThh:mm:ss` |
| `never_overwrites` | two items called `x`: both are in `files/`, each with its own info file |
| `odd_names_are_encoded` | spaces, `%`, newlines and bytes that are not Unicode are percent-encoded and decode to the same path |
| `other_drives_use_their_own_trash` | from `/dev/shm` it goes to `/dev/shm/.Trash-<uid>` with a relative path; no copy is made |
| `an_unsafe_shared_trash_is_not_used` | `.Trash` without the sticky bit, or a link: falls back to `.Trash-<uid>` |
| `a_failed_move_leaves_nothing_behind` | with a read-only parent folder: an error, the item stays, no info file remains |

- [ ] **Step 2: Implement** the freedesktop.org Trash specification 1.0.
  - Home trash (`$XDG_DATA_HOME/Trash`, or `~/.local/share/Trash`) for items on its device, with an absolute path. Otherwise `$topdir/.Trash/<uid>`, only if `.Trash` is a real folder with the sticky bit, or else `$topdir/.Trash-<uid>`, with a path relative to `$topdir`. New folders get mode 0700.
  - Create the info file first with `O_EXCL`; if the name is taken, try `name.2`, `name.3` and so on. Then `renameat2` with `NOREPLACE`. Where that is not supported, check that the name is free and use `renameat`.
  - `EXDEV` is refused: `The Trash is on another drive, and storr doesn't copy`. If the move fails, remove the info file just created.
  - The optional `directorysizes` cache is left out.

- [ ] **Step 3: Commit** `feat(cleanup): move items to the trash on Linux`

---

### Task 5: Recycle Bin on Windows

**Interfaces — Produces:** the same `OsBin` and `Bin`, and:

```rust
struct BinSettings { turned_off: bool, limit: u64, used: u64 }
/// Why this many more bytes must not go in, if so.
fn why_no_room(settings: &BinSettings, bytes: u64) -> Option<String>;
```

- [ ] **Step 1: Write failing tests**

| Test | Asserts |
|---|---|
| unit `room_is_checked_first` | limit 26 GB, used 20: 6 GB is fine; 7 GB gives `The Recycle Bin has room for 6.0 GB. More would push out older items`; 30 GB gives `Larger than the Recycle Bin (26 GB)`; `turned_off` gives `The Recycle Bin is turned off for this drive` |
| `recycles_files_and_folders` | gone from its place, and the shell's new item exists under `$Recycle.Bin`; also for 485 characters, broken Unicode, read-only, and a folder holding a junction whose target stays |
| `never_takes_the_wrong_file` | with `dot.` and `dot` side by side, putting `dot.` in is refused and both remain; the same for a name ending in a space |
| `items_in_use_stay_whole` | a held file, and a folder holding one: an error, everything still there |
| `too_large_items_stay` | a sparse file larger than the limit: an error, and it stays. Goes past `why_no_room` to test Windows itself, so it runs only if the bin is empty, and says so when skipped |
| `no_way_to_delete` | reads `src/`: none of the calls banned in Global Constraints appear, apart from the one allowed line in `bin_linux.rs` |

- [ ] **Step 2: Implement `put`**, stopping at the first problem:
  1. Read the settings of the drive's bin under `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{guid}` (`MaxCapacity` in MB, `NukeOnDelete`), the `NoRecycleFiles` policy, and what is in it now with `SHQueryRecycleBinW`. Without a stored limit, use 5% of the drive, which is below Windows' own default.
  2. `SHCreateItemFromParsingName` with the plain path. Ask the result for its path, and `look` at that in `\\?\` form: its id must equal `target.id`, or `Windows would confuse this name with another one`.
  3. `BHID_Transfer` of the parent gives an `ITransferSource`; call `RecycleItem` with flags 0.
  4. Succeed only if the item is gone from its place and the returned one exists. Otherwise `Windows didn't confirm the move`.
  - `OsBin` starts COM on the thread that uses it (single-threaded apartment) and cannot be sent to another.
  - Give plain words for the shell's error codes seen in the trial: `0x80270027` and `0x80270028` `In use by another program`, `0x80270037` `Larger than the Recycle Bin`, `0x8027003A` `This drive has no Recycle Bin`. Check these and the access-denied codes against the names in the `windows` crate.

- [ ] **Step 3: Commit** `feat(cleanup): move items to the Recycle Bin`

---

### Task 6: Moving several items

**Interfaces — Produces:**

```rust
pub enum Step { Moving(usize), Moved(usize), Kept(usize, String), Done } // by place in the list
pub struct Cleanup { pub steps: Receiver<Step>, /* private */ }
impl Cleanup { pub fn stop(&self); }                          // after the item being moved
pub fn check(path: &Path, kind: EntryKind) -> Result<ItemId, String>;  // for marking
pub fn start(targets: Vec<Target>) -> io::Result<Cleanup>;
pub fn start_with(targets: Vec<Target>, protected: Protected,
    bin: impl FnOnce() -> io::Result<Box<dyn Bin>> + Send + 'static) -> io::Result<Cleanup>;
```

- [ ] **Step 1: Write failing tests** with a stand-in bin that records what it gets

| Test | Asserts |
|---|---|
| `moves_each_and_reports` | `Moving(0), Moved(0), Moving(1), Moved(1), Done` |
| `one_problem_does_not_stop_the_rest` | the middle one fails: `Kept(1, reason)`, and the third still moves |
| `checks_again_before_acting` | an item replaced, turned into a link, or gone since it was marked never reaches the bin: `Changed since you marked it`, `This is a link now`, `It's not there any more` |
| `protected_items_never_reach_the_bin` | even if they are in the list |
| `stopping_leaves_the_rest` | stop during the first: it finishes, the others are `Kept(_, "Not moved, because you stopped")`, then `Done` |
| `a_crash_in_the_bin_is_reported` | a bin that panics gives `Kept` for that item, and the rest go on |
| `only_plain_files_and_folders_can_be_marked` | `check` refuses links, mounts and special files: `Links stay. They take up no space`, `Another drive is mounted here`, `This is not a normal file` |

- [ ] **Step 2: Implement.** For each target: stopped, `why_not`, `is_synced`, `look` with the same kind and id, `put`. The bin is made on the worker thread. Dropping a `Cleanup` stops it and waits for the current item.

- [ ] **Step 3: Commit** `feat(cleanup): check and move items one by one`

---

### Task 7: Marking and reviewing

**Interfaces — Consumes:** `Target`, `Step`, `Cleanup`, `ItemId`, `Tree` from above. **Produces:**

```rust
pub struct Actions { pub list_drives: ListDrives, pub start_scan: StartScan,
    pub check: Box<dyn Fn(&Path, EntryKind) -> Result<ItemId, String>>,
    pub clean_up: Box<dyn Fn(Vec<Target>) -> io::Result<Cleanup>> }
App::new(settings: Settings, actions: Actions) -> io::Result<App>;   // Settings gains bin: &'static str
pub enum Key { /* as before, plus */ Mark, Review }
pub enum Mark { No, Yes, Inside }                     // Inside: a folder above it is marked
Tile.mark: Mark;
App::marked(&self) -> (usize, u64);                   // items and bytes, across all drives
App::panel(&self) -> Option<&Panel>;
pub struct Panel { pub rows: Vec<Row>, pub selected: usize, pub state: PanelState, pub slide: Spring }
pub struct Row { pub path: PathBuf, pub size: u64, pub is_folder: bool, pub result: Option<Result<(), String>> }
pub enum PanelState { Review, Moving(usize), Finished }
Header gains marked: (usize, u64) and in_bin: u64;    // in_bin: moved from this drive since its scan
```

- [ ] **Step 1: Write failing tests** in `tests/app.rs`, with a clean-up the test controls

| Test | Asserts |
|---|---|
| `space_marks_and_unmarks` | the tile is `Yes`, `marked()` is `(1, size)`; again, and it is `No` |
| `marking_a_folder_covers_its_contents` | marks inside it are dropped and the total counts each byte once; tiles inside show `Inside`; Space there says `It's in a folder you marked: a` |
| `some_things_cannot_be_marked` | a drive, `+N more`, and an item `check` refuses each give a message and no mark; so does a folder with a mount or unread folder inside: `storr couldn't read everything in this folder` |
| `marks_follow_a_growing_scan` | the total grows as the scan finds more |
| `moving_waits_for_the_scan` | Open in the panel during a scan starts nothing and says `The scan of C: is still running` |
| `review_lists_marks_largest_first` | from two drives, with the total; Mark on a row takes it out; taking out the last closes the panel |
| `review_without_marks_explains` | `Nothing is marked. Press Space on a tile` |
| `moving_closes_the_gap` | after `Moved`: the tile is gone, other tiles move, totals shrink, `in_bin` has its size, and `not_visible` is unchanged |
| `what_stays_is_explained` | after `Kept`: state `Finished`, the row has its reason, the item is still marked and in the treemap |
| `all_moved_closes_the_panel` | message `Moved 3 items to the Recycle Bin` |
| `leaving_a_folder_that_was_moved` | inside a moved folder, the view goes to the nearest folder that is still there |
| `rescanning_forgets_marks` | message `The rescan forgot 2 marks`; `in_bin` is 0. Leaving an unfinished scan does the same with `Leaving the scan forgot 2 marks` |
| `quitting_waits_for_the_item` | `Quit` while moving calls `stop`; `wants_quit` only after `Done` |
| `the_panel_takes_all_keys` | arrows move its rows, Back closes it, clicks outside do nothing; while moving, Back stops after the current item |
| `random_input_never_panics` (exists) | also sends Mark and Review, with a clean-up that moves some and keeps some |

- [ ] **Step 2: Implement.** Marks live in `ui/marks.rs` as source, node and `ItemId`, so sizes always come from the tree. Build `Target`s only when moving starts. A source's `in_bin` is added back when working out `not_visible`. Drop remembered selections and views of removed items.

- [ ] **Step 3: Commit** `feat(ui): mark items and review them`

---

### Task 8: Drawing marks and the panel

**Interfaces — Consumes:** `Panel`, `Mark`, `Header`. **Produces:** `Role::Marked` (yellow, slot 3); no new public functions.

- [ ] **Step 1: Write failing tests** in `tests/screens.rs`: saved screens `marked` (120x32), `review`, `moving`, `kept` (80x24), and `review-no-color`. Also:

| Test | Asserts |
|---|---|
| `marked_tiles_are_yellow` | yellow with `✓ ` before the name; selected and marked: bright magenta, still with `✓` |
| `marks_show_without_colour` | the `✓` is there with `NO_COLOR` |
| `the_panel_hides_what_is_behind_it` | no tile text or colour inside the panel, also half way through sliding in |
| `the_end_of_a_path_stays_visible` | a path too long for a row is cut in the middle, keeping the file name |
| `the_footer_offers_what_works` | at 120 columns with a mark: every arrow separate, plus `SPACE Mark` and `D Review`; in the panel only the panel's keys |
| `any_size_can_be_drawn` (exists) | with the panel open and while moving |

- [ ] **Step 2: Implement.**

```text
  421 GB in 21 items   ✓ 38 GB in 3 items marked   12 GB in Recycle Bin, not freed yet

        ╭ Move to the Recycle Bin? ──────────────────────────────╮
        │ ▌ 24 GB  C:\Users\me\Videos\raw                        │
        │   9.1 GB C:\Users\me\Downloads\…\windows.iso           │
        │                                                        │
        │ 38 GB in 3 items. The space is free once you empty it. │
        ╰────────────────────────────────────────────────────────╯
 ▐↑▌ Up  ▐↓▌ Down  ▐SPACE▌ Unmark  ▐ENTER▌ Move to Recycle Bin  ▐ESC▌ Close
```

  - The panel slides up in 200-300 ms, or appears at once with `--no-motion`. While moving, the current row has the scan's wave next to it, finished rows a `✓`, and kept ones their reason below them.
  - The footer has three versions: everything; every arrow separate but short labels, leaving out Rescan and then Size if needed; and today's short one. `D Review` shows only with marks. `SPACE` ranks above `S` and `R`.

- [ ] **Step 3: Look at it** in three themes and with `NO_COLOR`, using the picture script in the scratch folder. Run `cargo test --release --test frame_time -- --ignored` with the panel open added. Expected: under 5 ms.

- [ ] **Step 4: Commit** `feat(ui): draw marks and the review panel`

---

### Task 9: Putting it together, and proof

**Files:** `src/main.rs`, `tests/program.rs`, the design document, `docs/cleanup-results.md`

- [ ] **Step 1: Write failing tests:** Space is `Mark` and `d` is `Review`; `--help` lists both; the help no longer says `it never changes your files`, but `storr never deletes. It moves what you confirm to the Recycle Bin.`

- [ ] **Step 2: Implement.** Pass the real `check` and `start`. Keep drawing until a running move has stopped, then restore the terminal.

- [ ] **Step 3: Update the design document** with "Additions to the design" above, and the header and footer changes.

- [ ] **Step 4: Prove it on the real program,** driven by script, in a folder made for it. Record results in `docs/cleanup-results.md`.

| Trial | Expected |
|---|---|
| Mark a file and a folder, review, move | both in the Recycle Bin, and Explorer's Restore puts them back (restore one by hand) |
| A file held open among three | two move, one stays with its reason |
| Swap a marked file for another, and a parent for a junction, while the panel is open | both stay, targets untouched |
| Quit while a folder of 20,000 files moves | it ends up whole, in one place or the other |
| The same on Linux in WSL, on `/` and `/dev/shm` | files and info files as in Task 4 |

- [ ] **Step 5: Commit** `feat(storr): clean up from the treemap`. Then a final review of the whole branch, with extra attention to the Review Focus list.

**Left for the user to check,** because it needs their hardware or settings: a USB stick, and a drive whose Recycle Bin is set to "Don't move files to the Recycle Bin". Until both have been tried, the results say so.
