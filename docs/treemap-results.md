# Treemap results, 2026-12-30

Stage 2 on the same PC as `scanner-results.md`. The program ran in a Windows pseudo-terminal of 120x32, driven by a
script, with folder data already cached by Windows.

| Check | Target | Result |
|---|---|---|
| First tiles after opening a drive | 200 ms | C: 8 ms, D: 27 ms, E: 39 ms |
| One frame at 211x57 with 100 tiles, still, moving and zooming | 5 ms | 1.1 to 1.5 ms |
| Processor use and output when idle, over 4 s | none | none |
| Memory after a full scan of C: | 100 MB per million files | 132 MB for 1.4 million files |
| Full scan of C: with the treemap on screen | | 7.6 s |

- Quitting, Ctrl+C and a deliberate crash all left the terminal usable, on Windows and in WSL. On Linux the terminal
  settings were compared before and after, and were the same.
- A deliberate crash in a scanning thread left storr running, with that folder listed as unreadable.

## Not measured

- First tiles on a drive that Windows has not cached yet.
- Terminals other than Windows Terminal and the Windows console. Colours in others are tested only with made-up
  answers.
- Speed over SSH or on slow terminals.

## Known gaps

Found in review, not fixed yet.

- On Linux, stopping storr with SIGTERM or by closing its connection leaves the terminal in full screen mode.
- `storr --help | true` can print a crash report about a broken pipe.
- In Solarized Dark, small tiles and the footer are only fixed if the terminal tells storr its colours. In terminals
  that do not answer, they still blend into the background.
- Later hard links to the same file show as 0 B files, without saying that they are links.
- Windows drives that refuse to say how full they are, perhaps including locked BitLocker drives, are left out without
  a message.
- "+1000000 more" has no thousands separators.
- No automatic test covers a crash of the whole program. It was checked by hand on Windows and Linux.
