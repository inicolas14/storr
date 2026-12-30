# storr: design

Status: approved 2026-12-30
Date: 2026-12-30

Items tagged **(call)** were not discussed. They are proposals, open to change.

## Intent

`storr` is a fast, modern, cross-platform treemap for your terminal. You open it, see at a glance what is
filling a drive, dig in, and clean up safely.

It exists because we want to make polished terminal apps and release them as free software. Success is
strangers installing it, trusting its numbers and starring it. The nearest ancestor is diskonaut, whose last
push was in March 2024. gdu and dua-cli are strong but list-based, so the treemap is where we stand out and
where most of the polish goes.

## Goals

- A treemap that starts filling in almost immediately and is a pleasure to move around in
- Sizes people can trust, including what could not be read
- Cleanup that cannot permanently delete anything
- Windows and Linux from v1, installed with one command
- At home in any terminal theme

## Non-goals for v1

- macOS
- Instant NTFS scanning through the file index (planned for later; the design leaves room for it)
- Duplicate finder, comparing scans over time, export, custom themes, plugins
- Permanent delete, or emptying the Recycle Bin

## Anti-goals

It has failed, even if it works, if it: deletes something beyond recovery, shows totals that quietly miss
data, makes you wait for an animation, or is unreadable in a common theme.

## Approaches considered

| | Approach | Trade-off |
|---|---|---|
| **A (chosen)** | Our own scanner inside one app | Accurate sizes in one pass, at the cost of more low-level code |
| B | An existing folder-walking library | Quickest start, but likely needs an extra lookup per file on Windows for on-disk size and hard links |
| C | Our scanner, published as its own library | Reusable, but commits us to a public interface too early |

A was chosen because accurate sizes and a fast fill-in are the core of the product. The scanner stays cleanly
separated so C remains possible.

## What it does

### Starting

- `storr` opens the drive picker: a treemap of drives sized by used space, which the OS reports instantly.
  Opening a drive starts its scan. **(call)** The demo scanned every drive at once; scanning on demand avoids
  hammering drives you did not ask about.
- `storr <path>` scans that folder directly.
- Options: `--no-motion`, `--help`, `--version`. `NO_COLOR` is respected.
- Finished scans are kept until you quit. `r` rescans. **(call)**
- In the list of drives, `r` lists them again. A folder given as PATH appears there too. **(call)**
- The picker lists local and removable drives. Network drives work through `storr <path>`. **(call)**

### Treemap

- Fills the screen and shows one folder level at a time.
- Fills in live during a scan; tiles move smoothly to new sizes.
- No tile takes more than half the screen. The other items share the rest in proportion to each other. Sizes and
  percentages stay exact, and the header says "not to scale".
- Items without room for a name go into a "+37 more" tile. It opens a page with only those items, which can have
  its own "+N more". Backspace goes back one page.
- The path is one continuous bar, such as `C: \ Program Files \ Adobe`, with the current folder as the active tab.
  Clicking another folder in it goes there, and clicking `storr` leads to the drives. **(call)** Folders at the start
  are left out if there is no room.
- The header also shows the folder total, scan progress, marked total, what is still in the bin, and
  unreadable-folder count.

### Keys

| Key | Action |
|---|---|
| Arrows or `hjkl` | Move |
| Enter | Open |
| Esc or Backspace | Up one folder, or back one page |
| Space | Mark or unmark |
| `d` | Review marked items |
| `/` | Filter by name |
| `b` | Biggest files |
| `s` | Switch between space on disk and file size |
| `e` | List folders that could not be read |
| `r` / `?` / `q` | Rescan / help / quit |

The footer shows every key as a coloured key cap with its action next to it, on a faint bar. Each arrow has its own
place. Narrower windows get shorter labels first, then one place for all arrows, and
lose the least important keys. `d` appears once something is marked, and the review panel has a footer of its own.
**(call)**

Mouse: click selects, clicking the selected tile opens it. In a panel, Esc only closes that. It never quits. The
letters for `b`, `s` and `e` are **(call)**.

- **Filter (call):** matches names anywhere under the current folder, ignoring case. The treemap redraws using
  only matching items.
- **Biggest files (call):** the 100 largest files under the current folder. They can be marked from the list.

## What "size" means

- Default is space used on disk. `s` switches to file size.
- Online-only cloud files count as whatever they occupy locally, roughly zero.
- A hard-linked file counts once per scan, at the first place found. **(call)** Later links show as zero and
  are labelled as links.
- Symbolic links, junctions and other mounted drives are not followed.
- Units are 1024-based, labelled GB on Windows to match Explorer and GiB on Linux. **(call)**
- If the drive's used space is larger than what we found, the header shows the difference as "not visible to
  storr". **(call)** This covers protected folders and file system overhead.

## Look and motion

Reference: `assets/storr-look.png`, rendered from the throwaway demo with made-up data.

![Three storr demo screens](assets/storr-look.png)

- **Shape:** filled tiles with gaps and softened corners, drawn at half-character resolution. The selected tile
  has rounder corners. Labels and keys are filled pills. No special fonts, and only symbols found in
  Cascadia Mono.
- **Colour:** only the terminal's own 16 colours, each with one job. The one exception is the faint bar, because none
  of the 16 is faint in every theme.

| Job | Colour |
|---|---|
| 25% of the folder or more | Bright blue |
| 8% to 25% | Cyan |
| Active tab and keys | Bright blue |
| Bar behind the path and the keys | The terminal's background with 20% of its text colour, or bright black if it does not report them |
| Under 8% | Bright black, or the quietest visible colour in themes that hide it, such as Solarized Dark |
| Selected | Bright magenta |
| Marked, plus a ✓ | Yellow |
| Review panel and messages | Default text colour |

- A tile that is both selected and marked uses the selected colour and keeps its ✓.
- **Readable text:** at startup, ask the terminal for its real colours and wait at most 100 ms **(call)**. For
  each tile colour, use whichever palette colour gives the strongest contrast. If the terminal does not answer,
  draw text in the terminal's background colour, as the demo does.
- **Without colour:** every tile uses the default text colour; the selected one is outlined. **(call)**
- **Motion:** the selected tile changes colour at once while its corners spring rounder, folders spring open and closed, and the review panel slides in.
  Each settles in 200-300 ms. Keys always act immediately, even mid-animation. When nothing moves, nothing is
  redrawn.
- Below 30x10 characters, show "Make the window bigger".

Using the terminal palette replaces two earlier ideas: a generated palette with separate light and dark
versions, and a 256-colour fallback. Neither is needed with 16 colours.

## Cleaning up

1. Mark items in the treemap or lists. Marking a folder covers everything in it, so marks inside it are dropped.
2. `d` opens the review panel with every item, its size and the total.
3. Enter moves them to the Recycle Bin (Trash on Linux). The treemap closes the gap.
4. The header shows "38 GB still in Recycle Bin". The user empties it.
5. If something stayed, the panel stays open and shows the reason under each of those items. They stay marked.

Safety rules:

- **Never delete permanently.** If an item cannot go to the bin, leave it alone and say why. Windows can
  permanently delete items that are too big for the bin or on drives without one, so this must be blocked
  explicitly and proven by test before cleanup ships.
- **Check again before acting.** If an item was replaced or became a link since the scan, skip it.
- **Protected locations** cannot be marked, and neither can any folder containing one:
  - Windows: drive roots, the Windows folder and everything in it, system files such as `pagefile.sys`,
    `System Volume Information` and `$Recycle.Bin`. `Program Files`, `ProgramData`, `Users` and your own profile
    folder are protected themselves, but their contents are not. **(call)**
  - Linux: `/`, and `/boot`, `/etc`, `/usr`, `/bin`, `/sbin`, `/lib*`, `/proc`, `/sys`, `/dev`, `/run` with
    everything in them. `/home`, `/var`, `/opt` and your home folder are protected themselves only. **(call)**
- Items can be marked during a scan, but moving to the bin waits until it finishes. **(call)**
- Partial failures are reported per item. Successful moves stand.
- Moving something that would take the bin over its size limit is refused, because Windows makes room by deleting the
  oldest items in it. The size is measured just before the move, not taken from the scan. **(call)**
- Files and folders in a synced cloud folder (OneDrive, Proton Drive) cannot be marked, because moving them out also
  deletes them on other devices. Only Windows can tell storr which folders those are. **(call)**
- Links, mounted drives and special files cannot be marked. Neither can folders that hold a mounted drive or could not
  be read completely. On Linux this includes folders mounted from the same drive. **(call)**
- On Linux, items move only within their own drive. storr never copies and deletes. **(call)**
- Rescanning a drive, or leaving its unfinished scan, forgets its marks and says so. **(call)**
- While items move, Esc and `q` stop after the current one. storr closes only when that has arrived.
- When the counted copy of a hard-linked file moves, the others still show 0 B until a rescan.

## How it is built

One Rust package producing one program, with these parts:

| Part | Job | Knows nothing about |
|---|---|---|
| Scanner | Lists folders in parallel, sends batches of results | The tree, the screen |
| Tree | Holds names and sizes, keeps folder totals current | Where results came from |
| Layout | Turns sizes into tile rectangles | Colour, terminal |
| Interface | State, keys, animation, drawing | File system calls |
| Cleanup | Protected-location checks, moves to the bin | The screen |
| Drives | Lists drives with used and free space | The rest |

- The interface uses `ratatui` with `crossterm`. The scanner runs on its own threads and never blocks drawing.
  Quitting or leaving a scan cancels it.
- **Scanner boundary:** a platform listing takes a folder and returns its entries: name, kind, file size, size on
  disk, and an ID for spotting hard links. The future NTFS reader replaces the whole walk, so it must produce the
  same result batches.
- **Windows listing:** request entries in bulk with their on-disk size and file ID. NTFS can hold outdated sizes
  in folder listings for hard-linked files, so compare against per-file lookups before relying on it.
- **Linux listing:** read each folder and look up each entry's allocated blocks, device, ID and link count.
- Long Windows paths and names that are not valid Unicode must scan, display and move to the bin correctly.
- Folders that cannot be read are recorded and counted, never fatal.

The demo is a reference for look and feel only. The real code is written fresh, with tests.

## Speed and memory targets (call)

- First tiles within 200 ms of opening a drive
- A full scan no slower than gdu on the same drive, measured with repeated runs in alternating order
- Under 100 MB of memory per million files
- A frame drawn in under 5 ms at 211x57

## Testing

- **Scanner:** temporary folders containing hard links, links to folders, sparse files, unreadable folders, long
  paths and odd names, with exact expected totals
- **Layout:** areas match sizes except for the half-screen limit, every item is on some page, tiles never overlap or leave the screen
- **Cleanup:** decisions tested against a stand-in bin; a few real-bin tests touch only files the test created
- **Interface:** saved screen comparisons, plus random keys at many window sizes
- **Accuracy by hand:** compare drive totals with WinDirStat on Windows and `du` on Linux
- Automated runs on Windows and Linux for every change. Outside Linux testers before calling it stable.

## Build order

1. **Scanner and timing.** A bare command that scans and prints totals, timed on real drives. **Decision point:**
   if it is over 1.5 times slower than gdu, or its sizes are wrong, revisit the approach before going on.
2. **Treemap.** Drive picker, live fill-in, navigation, colours, motion.
3. **Cleanup.** Marking, review, bin, safety rules.
4. **Finding things.** Filter, biggest files, unreadable list, help.
5. **Release.** README with a recorded demo, automated builds, packages.

## Release

- Repository `wka-storr`; command and crate `storr`; MIT licence. crates.io had no `storr` crate on 2026-12-30.
- GitHub Releases with 64-bit Windows and Linux programs, `winget`, and `cargo install storr`. Linux distro
  packages come later.
- The Windows program will be unsigned at first, so Windows may warn on first run. The README should say so.
  **(call)**
- Publishing anything, including pushing the repository, needs a separate go-ahead.

## Known risks

| Risk | Response |
|---|---|
| Windows bulk listing gives wrong or slow results | Step 1 tests exactly this first |
| Windows permanently deletes instead of recycling | Blocked explicitly; cleanup does not ship until proven |
| Terminals that never report their colours | Time limit and the demo's fallback |
| Crowded field | Judge each feature against the one-line identity above |

Building on this PC currently needs a fix: Visual Studio 2026's C++ tools are incomplete, so plain `cargo build`
fails. Add "Desktop development with C++" in the Visual Studio Installer.

## Left to the builder

Internal data structures, thread counts, batch sizes, exact spring values, wording of messages, and the library
used for the Recycle Bin, provided the safety rules hold.
