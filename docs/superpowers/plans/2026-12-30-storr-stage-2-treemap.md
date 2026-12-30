# storr Stage 2: Treemap Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `storr` opens full screen, shows your drives, and lets you explore them as a treemap that fills in live.

**Architecture:** `App` holds all state and turns keys, clicks, scan messages and time into tiles with target positions. `draw` paints an `App` into a `ratatui` buffer and changes nothing. `main` owns the terminal and the loop. Everything except `main` runs in tests without a terminal.

**Tech Stack:** Rust 1.97, `ratatui` 0.30 (with its `crossterm` 0.29), `unicode-width` 0.2, `windows-sys` 0.101, `rustix` 1.1.

**Spec:** `docs/superpowers/specs/2026-12-30-storr-design.md`. Stage 1 results: `docs/scanner-results.md`.

## Scope

In: drive picker, live treemap, moving around, mouse, colours, motion, `s`, `r`, `q`, command-line options, and stage 1's memory fix.

Later: marking and the Recycle Bin (stage 3); filter, biggest files, the "+N more" and unreadable lists, help (stage 4). The footer shows only keys that work.

## Global Constraints

- Everything in stage 1's Global Constraints still applies, including: Windows and Linux only, nothing here changes a user's files, no pushing or publishing, and no code copied from the demo. Its look and the values below are the reference.
- Only the terminal's own 16 colours: 25% of the folder or more bright blue; 8% to 25% cyan; under 8% and secondary pills bright black; selected bright magenta; messages the default text colour.
- No special fonts, and only symbols found in Cascadia Mono.
- Motion settles in 200-300 ms. Keys always act immediately, even mid-animation. When nothing moves, nothing is redrawn.
- First tiles within 200 ms of opening a drive. A frame drawn in under 5 ms at 211x57. Under 100 MB of memory per million files.
- Below 30x10 characters, show "Make the window bigger".
- Sizes are 1024-based, labelled GB on Windows and GiB on Linux.
- Leaving an unfinished scan cancels it. Finished scans are kept until you quit.
- Every task ends with format, clippy and tests passing on both systems (`cargo test` and `pwsh scripts/test-linux.ps1`).

## Review Focus

1. Names containing control characters: shown as `·`, never sent to the terminal, where they could move the cursor or change settings. (Task 7)
2. Chinese, Japanese, Korean and emoji names, which are two columns wide: cut cleanly at the tile edge. (Task 7)
3. Resizing the window mid-scan or mid-zoom, even to 1x1 and back: no crash, and the selection is kept. (Task 6)
4. An empty folder, or a drive that cannot be read: says so, instead of a blank screen. (Tasks 6 and 7)
5. A crash, or output sent to a file: the terminal is left usable, with a clear error. (Task 8)

## Files

| File | Responsibility |
|---|---|
| `src/tree.rs`, `src/entry.rs`, `src/scanner.rs` | Memory fix and stage 1 leftovers |
| `src/drives/mod.rs`, `windows.rs`, `linux.rs` | List drives with used and total space |
| `src/ui/palette.rs` | Colour jobs, readable text colours |
| `src/ui/ask.rs` | Ask the terminal for its colours |
| `src/ui/layout.rs` | Sizes to rectangles |
| `src/ui/motion.rs`, `src/ui/canvas.rs` | Springs; half-character drawing |
| `src/ui/app.rs` | State and input |
| `src/ui/draw.rs`, `src/ui/text.rs` | Painting; sizes and safe names as text |
| `src/main.rs` | Options, terminal, loop |

---

### Task 1: Leaner tree and stage 1 leftovers

**Interfaces — Produces:** `Entry.key` becomes `Option<FileId>` with `pub struct FileId(pub u64)`; `FileKey` is removed. `scan_with` returns `io::Result<Scan>`. `Tree`'s public methods are unchanged.

- [ ] **Step 1: Write failing tests**

| Test | Asserts |
|---|---|
| `tree.rs` unit: `nodes_stay_small` | `size_of::<Node>() == 32` |
| `tests/tree.rs`: `totals_do_not_overflow` | two files of `u64::MAX` bytes: total is `u64::MAX` |
| `scanner.rs` unit: `starts_with_fewer_threads` | with a spawner that fails after 2 threads, the scan completes; with one that always fails, it is an error |
| `linux.rs` unit: `only_folders_are_mounts` | a regular file with another device number is `File` with its size and no key |

- [ ] **Step 2: Implement.** A scan never leaves its volume, so the hard-link set stores only `FileId`. Move `first_child` and `child_count` into `folders: Vec<Folder { node, first_child, child_count }>`, which is sorted by `node` because nodes are added in order; find one by binary search. Use `saturating_add` for totals. Start threads with `thread::Builder` through an injectable spawner.

- [ ] **Step 3: Measure** C: with `scripts/compare-gdu.ps1 -Runs 3`. Expected: under 100 MB per million files and no slower than before. Update `docs/scanner-results.md`.

- [ ] **Step 4: Commit** `perf: use less memory per file`

---

### Task 2: Drives

**Interfaces — Produces:**

```rust
pub struct Drive { pub name: String, pub root: PathBuf, pub used: u64, pub total: u64 } // Clone, Debug
pub fn drives() -> Vec<Drive>; // sorted by root
```

- [ ] **Step 1: Write failing tests**

| Test | Asserts |
|---|---|
| Windows: `lists_the_system_drive` | one drive has root `C:\`, `0 < used <= total`, and a name starting `C:` |
| Linux unit: `parses_mounts` | on sample text: `/` (ext4, `/dev/sdd`), `/mnt/my disk` (written `my\040disk`) and WSL's `/mnt/c` (9p, `aname=drvfs`) are kept; proc, tmpfs, overlay, squashfs and nfs are not |
| Linux unit: `same_device_appears_once` | two mounts of `8:48`: only the shortest path is kept |
| Linux: `lists_a_drive` | `drives()` is not empty and `0 < used <= total` for each |

- [ ] **Step 2: Implement.**
  - Windows: `GetLogicalDrives`, keeping `DRIVE_FIXED`, `DRIVE_REMOVABLE` and `DRIVE_RAMDISK`. The name is `C: Label`, or `C:` without a label. Skip drives that report no size, such as empty card readers, and use `SetThreadErrorMode(SEM_FAILCRITICALERRORS)` so Windows shows no "insert a disk" box.
  - Linux: `fn parse_mounts(text: &str) -> Vec<Mount>` over `/proc/self/mountinfo`, undoing `\040`-style codes. Keep sources under `/dev/` except squashfs, plus zfs and WSL drives. Get space from `rustix::fs::statvfs`; `used` is total minus free. The name is the mount path.

- [ ] **Step 3: Commit** `feat: list drives with used space`

---

### Task 3: Colours

**Interfaces — Produces:**

```rust
// palette.rs
pub enum Role { Large, Medium, Small, Selected, Message } // Copy, Eq
pub struct Rgb(pub u8, pub u8, pub u8);
pub struct TerminalColors { pub palette: [Rgb; 16], pub foreground: Rgb, pub background: Rgb }
pub enum Ink { Background, Foreground, Palette(u8) } // Copy, Eq
pub struct Palette { /* private */ }
impl Palette {
    pub fn new(colors: Option<&TerminalColors>, no_color: bool) -> Palette;
    pub fn fill(&self, role: Role) -> Color;  // the tile itself
    pub fn text(&self, role: Role) -> Style;  // text on that tile
    pub fn is_plain(&self) -> bool;           // NO_COLOR
}
pub fn role_for_share(share: f64) -> Role;
fn best_ink(tile: Rgb, colors: &TerminalColors) -> Ink;
// ask.rs
pub fn terminal_colors(limit: Duration) -> Option<TerminalColors>;
fn parse_reply(reply: &str) -> Option<TerminalColors>;
```

- [ ] **Step 1: Write failing tests**

```rust
assert_eq!(role_for_share(0.25), Role::Large);
assert_eq!(role_for_share(0.249), Role::Medium);
assert_eq!(role_for_share(0.08), Role::Medium);
assert_eq!(role_for_share(0.079), Role::Small);
// Default Windows colours: white on magenta (5.4 to 1) beats black (3.2 to 1)
assert_eq!(best_ink(Rgb(0xB4, 0x00, 0x9E), &campbell()), Ink::Palette(15));
assert_eq!(best_ink(Rgb(0x76, 0x76, 0x76), &campbell()), Ink::Background);
// Catppuccin Mocha: the demo's dark text on grey was hard to read
assert_eq!(best_ink(Rgb(0x58, 0x5B, 0x70), &mocha()), Ink::Foreground);
// Without an answer from the terminal
assert!(Palette::new(None, false).text(Role::Large).add_modifier.contains(Modifier::REVERSED));
assert_eq!(Palette::new(None, true).fill(Role::Large), Color::Reset);
```

  For `parse_reply`: a full reply parses; `rgb:15/16/1e` and `rgb:1515/1616/1e1e` give the same colour; replies ending in either `ESC \` or `BEL` parse; one missing colour, an empty reply, or only the final marker gives `None`.

- [ ] **Step 2: Implement `palette.rs`.** `best_ink` picks the highest WCAG contrast among background, foreground and palette colours 0, 7 and 15; on a tie the earlier one wins. `Ink::Background` is drawn with `REVERSED`, because there is no other way to use the default background as a text colour.

- [ ] **Step 3: Implement `ask.rs`.** Send `ESC]4;N;?ESC\` for 0-15, then `ESC]10;?ESC\`, `ESC]11;?ESC\` and finally `ESC[c`. Every terminal answers the last one, so one that does not share colours is recognised at once instead of after the time limit. Windows: turn on `ENABLE_VIRTUAL_TERMINAL_INPUT` for the duration, read with `ReadConsoleInputW`, then restore the previous mode. Linux: `rustix::event::poll` and `read` on the terminal, already in raw mode. Tested on this PC: Windows Terminal 1.25 answers in under 1 ms; the older Windows console answers only the last question.

- [ ] **Step 4: Commit** `feat: use the terminal's own colours with readable text`

---

### Task 4: Layout

**Interfaces — Produces:**

```rust
pub struct Rect { pub x: f64, pub y: f64, pub w: f64, pub h: f64 } // half-character pixels: 2 per column, 2 per row
pub struct Item<K> { pub key: K, pub size: u64 }
pub struct Placed<K> { pub key: K, pub rect: Rect }
pub struct Layout<K> { pub tiles: Vec<Placed<K>>, pub hidden: usize, pub hidden_size: u64, pub more: Option<Rect> }
pub fn arrange<K: Copy>(items: Vec<Item<K>>, area: Rect) -> Layout<K>;
```

- [ ] **Step 1: Write failing tests** over 500 seeded random sets of 0 to 5,000 items, in areas from 60x20 to 422x114 pixels:

| Test | Asserts |
|---|---|
| `tiles_fill_the_area` | tiles plus `more` cover every pixel exactly once |
| `areas_follow_sizes` | before rounding, each tile's area is within 1% of its share of the drawn total |
| `bigger_items_come_first` | tiles are ordered by size, largest first |
| `nothing_is_lost` | `tiles.len() + hidden` equals the item count, and the sizes add up |
| `one_small_item_is_not_grouped` | `hidden` is never 1 |
| `zero_sizes_and_no_items` | no crash; zero-size items count as hidden; no items gives an empty layout |
| `a_huge_folder_is_quick` | 1,000,000 items in under 100 ms in a release build |

- [ ] **Step 2: Implement** the squarified treemap algorithm, treating rows as 3 times their height so tiles come out wide enough for labels. Items needing under 150 pixels are hidden, and at most 100 tiles are drawn. The `more` tile gets at least 150 pixels. Select the largest 100 before sorting. Round shared edges to the same whole pixel so no gaps appear.

- [ ] **Step 3: Commit** `feat: arrange sizes as a treemap`

---

### Task 5: Motion and canvas

**Interfaces — Produces:**

```rust
// motion.rs
pub struct Spring { pub value: f64, pub target: f64, /* private */ }
impl Spring { pub fn at(value: f64) -> Self; pub fn step(&mut self, seconds: f64); pub fn is_still(&self) -> bool; pub fn jump(&mut self); }
pub struct MovingRect(/* four springs */);
impl MovingRect { pub fn at(r: Rect) -> Self; pub fn aim(&mut self, r: Rect); pub fn now(&self) -> Rect; /* step, is_still, jump as above */ }
// canvas.rs
pub struct Canvas { /* width and height in pixels */ }
impl Canvas {
    pub fn new(columns: u16, rows: u16) -> Self;
    pub fn fill(&mut self, r: Rect, corner: f64, owner: u32, role: impl Fn(f64, f64) -> Role);
    pub fn clear(&mut self, r: Rect);
    pub fn owner(&self, column: u16, row: u16) -> Option<(u32, Role)>; // only if all 4 pixels agree on both
    pub fn paint(&self, buffer: &mut Buffer, top: u16, palette: &Palette);
}
```

- [ ] **Step 1: Write failing tests**

| Test | Asserts |
|---|---|
| `settles_in_time` | from 0 to 400 pixels, still after 0.2 to 0.3 s, at both 60 and 20 frames per second |
| `overshoots_a_little` | the peak is above the target by 1% to 8% |
| `survives_a_long_pause` | one step of 5 seconds ends still, on target |
| `half_blocks` | a 1x1 pixel fill paints `▘`, a full cell `█`, the left half `▌` |
| `corners_are_cut` | corner 3 leaves out one pixel at each corner; corner 0 leaves out none |
| `drawing_outside_is_ignored` | rectangles beyond every edge, or with negative size, change nothing and do not crash |
| `gap_wins_over_neighbour` | a cell with two roles and an empty pixel paints the empty part as background |

- [ ] **Step 2: Implement.** Springs use angular frequency 31 and damping ratio 0.74, integrated in steps of at most 4 ms. A pixel is a quarter of a character, and characters are twice as tall as wide, so corner distances count vertical pixels double.

- [ ] **Step 3: Commit** `feat: add springs and half-character drawing`

---

### Task 6: State and input

**Interfaces — Consumes:** Tasks 1, 2, 4, 5. **Produces:**

```rust
pub type StartScan = Box<dyn Fn(&Path) -> io::Result<Scan>>;
pub struct Settings { pub motion: bool, pub start: Option<PathBuf> }
pub enum Key { Left, Right, Up, Down, Open, Back, SwitchSize, Rescan, Quit }
pub enum TileKey { Drive(usize), Item(NodeId), More } // Copy, Eq
pub struct Tile { pub key: TileKey, pub name: OsString, pub is_folder: bool, pub size: u64, pub share: f64, pub rect: MovingRect, pub corner: Spring }
pub struct Zoom { pub inward: bool, pub others: Vec<Tile>, pub rect: MovingRect }
pub enum Notice { Empty, Unreadable(String) }
impl App {
    pub fn new(settings: Settings, drives: Vec<Drive>, start_scan: StartScan) -> io::Result<App>;
    pub fn resize(&mut self, columns: u16, rows: u16); // the treemap area
    pub fn press(&mut self, key: Key);
    pub fn click(&mut self, column: u16, row: u16);    // within the treemap area
    pub fn tick(&mut self, seconds: f64);              // scan messages, then motion
    pub fn needs_redraw(&mut self) -> bool;            // true once per change, always while moving or scanning
    pub fn wants_quit(&self) -> bool;
    pub fn tiles(&self) -> &[Tile];
    pub fn selected(&self) -> Option<TileKey>;
    pub fn highlight(&self) -> Rect;
    pub fn zoom(&self) -> Option<&Zoom>;
    pub fn notice(&self) -> Option<Notice>;
    pub fn header(&self) -> Header;
    pub fn message(&self) -> Option<&str>;
}
pub struct Header { pub path: Vec<OsString>, pub total: u64, pub shows_file_size: bool, pub progress: Progress, pub unread: usize, pub not_visible: Option<u64> }
pub enum Progress { None, Percent(u8), Files(u64) }
```

- [ ] **Step 1: Write failing tests** with a stand-in scan that hands out prepared messages:

| Test | Asserts |
|---|---|
| `starts_with_drives_without_scanning` | a tile per drive sized by used space; `start_scan` not called |
| `opening_a_drive_scans_it` | one call with its root; tiles appear as messages arrive |
| `going_up_cancels_an_unfinished_scan` | the scan's channel is closed; opening the drive again starts a new scan |
| `finished_scans_are_kept` | leave and reopen: still one call, same tiles |
| `selection_is_remembered` | open a folder and go back: that folder is selected; reopen it: the earlier selection returns |
| `selection_survives_a_growing_scan` | tiles reorder as sizes change; the same item stays selected |
| `arrows_move_to_the_neighbour` | on a fixed layout, all four directions pick the tile that touches and lines up best; at an edge nothing changes |
| `clicking_selects_then_opens` | first click selects, second opens; a gap does nothing |
| `keys_work_mid_animation` | Open, then Open again before settling: two levels down |
| `switching_size_uses_file_size` | tile sizes and the total change; again changes back |
| `rescan_starts_over` | a second call; the view returns to the drive's top level |
| `progress_never_says_100_early` | capped at 99 until `Done`, then `Progress::None`; a plain folder reports `Files` |
| `not_visible_needs_a_finished_drive` | only at the top of a finished drive scan, when over 1% of used space is missing |
| `unreadable_drive_says_why`, `empty_folder_says_so` | the matching `Notice` |
| `opening_a_file_or_more_explains` | messages `That's a file, nothing to open` and `Too small to draw here`, gone after 3.5 s |
| `starts_at_a_path` | with `start`, scanning begins at once; Back from its top shows the drives |
| `idle_means_no_redraw` | after settling, `needs_redraw` is false |
| `without_motion_everything_jumps` | after any key, all rectangles are still |
| `random_input_never_panics` | 20,000 random keys, clicks and resizes, including 0x0 and 1x1, while a scan runs |

- [ ] **Step 2: Implement.** `tick` takes messages for at most 8 ms, and lays out again at most every 100 ms while scanning, so the screen stays responsive on huge drives. Tiles are matched by key between layouts and move from where they are; new ones grow from their centre. On open, the new level grows out of the tile; on back, it shrinks into it. The selected tile's corner is 8, others 3. The highlight is a `MovingRect` that glides between tiles.

- [ ] **Step 3: Commit** `feat: explore drives and folders`

---

### Task 7: Drawing

**Interfaces — Consumes:** `App`, `Canvas`, `Palette`. **Produces:**

```rust
// text.rs
pub fn size(bytes: u64) -> String;               // "412 GB", "9.1 GB", "340 MB"; GiB and so on for Linux
pub fn clean(name: &OsStr) -> String;            // control and invisible direction characters become '·'
pub fn fit(text: &str, columns: usize) -> String; // cut with '…', counting wide characters as 2
// draw.rs
pub fn draw(app: &App, palette: &Palette, clock: f64, buffer: &mut Buffer);
pub const HEADER_ROWS: u16 = 3;
pub const FOOTER_ROWS: u16 = 2;
```

- [ ] **Step 1: Write failing tests for `text.rs`:** `size` gives one decimal below 10 and none above (`1.6 TB`, `50 GB`, `0 B`); `clean("a\x1b[2Jb\n")` is `"a·[2Jb·"`; `clean` replaces U+202E; `fit("写真フォルダ", 6)` is `"写真…"`; `fit` never returns more columns than asked, for 1,000 random strings.

- [ ] **Step 2: Write failing screen tests** in `tests/screens.rs`, comparing against text files in `tests/screens/`, rewritten only when `UPDATE_SCREENS=1`: drives at 80x24, a folder at 120x32, mid-scan at 80x24, an empty folder, an unreadable drive, 29x9, and `NO_COLOR`. Sizes in these files use a fixed unit so one file serves both systems. Check colours separately: the selected tile is bright magenta, and a 30% tile is bright blue.

- [ ] **Step 3: Implement.** Match `docs/superpowers/specs/assets/storr-look.png`:
  - Row 1: pills for `storr` and each folder in the path, ends drawn with `▐` and `▌`. If they do not fit, drop from the left after `storr` and show `…`.
  - Row 2: total and item count, then a moving wave made of `▂▃▄▅▆` with a percentage while scanning; afterwards unreadable folders and `22 GB not visible to storr`.
  - Tiles: a gap of 2 pixels right and 1 below; name in bold, then size and share, starting one column in. A tile too small for text shows none.
  - Footer pills: `←↑↓→ move`, `⏎ open`, `bksp up`, `s size`, `r rescan`, `q quit`.
  - Notices are centred: `This folder is empty`, or `Can't read this drive` with the reason below it.
  - `NO_COLOR`: tiles use the default text colour, and the selected tile is an outline.

- [ ] **Step 4: Look at it.** Render the screen tests to pictures with the demo's scratch script in three themes, and compare them with the reference.

- [ ] **Step 5: Commit** `feat: draw the treemap`

---

### Task 8: The program

**Files:** Create `src/main.rs`, `tests/program.rs`, `tests/frame_time.rs`

- [ ] **Step 1: Write failing tests** that run the program: `--version` prints `storr 0.1.0`; `--help` lists both options and every key; an unknown option exits 2; a missing path exits 1 and names it; output sent to a file exits 1 with `storr needs a terminal to draw in`, and writes nothing to that file.

- [ ] **Step 2: Implement.** Order: read options, check the terminal, start the scan if a path was given so errors print normally, enter full screen, ask for colours with a 100 ms limit, then loop. Restore the terminal, including the mouse, on quit, on error and in a panic hook. The loop draws only when `needs_redraw`, waits up to 12 ms for input while something moves or a scan runs, and 250 ms otherwise. Ctrl+C quits. Esc does nothing yet.

- [ ] **Step 3: Write `tests/frame_time.rs`,** ignored by default: 200 frames at 211x57 with 100 tiles. Run it with `cargo test --release -- --ignored`. Expected: under 5 ms per frame.

- [ ] **Step 4: Try it for real** in a Windows Terminal window: open each drive, move, zoom, resize, quit. Measure time to first tiles (under 200 ms), CPU use when idle (near zero), and check the terminal is normal after quitting and after a forced panic. Start it in WSL as well.

- [ ] **Step 5: Commit** `feat: add the storr program`, then ask the user to try it before stage 3 is planned.
