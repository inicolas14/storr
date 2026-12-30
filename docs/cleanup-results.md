# Cleanup results, 2026-12-31

Stage 3 on the same PC as `scanner-results.md`. The real program ran in a Windows pseudo-terminal of 120x32 and in WSL,
driven by scripts, in folders made for each trial.

| Trial | Result |
|---|---|
| Mark a folder and a file, review, move | Both in the Recycle Bin with their contents. Explorer's own Restore put both back |
| One of three files held open | Two moved. The third stayed, with "In use by another program" |
| A marked file replaced by another, and a folder by a link, while the panel was open | Both stayed. The new file and what the link led to were untouched |
| Quit while a folder of 20,000 files moved | storr closed after 7.1 s. The whole folder was in the bin, and the next item was still in its place |
| Mark a Proton Drive folder, the folder above one, `C:\Windows` and `C:\Users` | All refused |
| The first trial on Linux, in the user's Trash and on another drive | Moved with a correct information file, each to the Trash of its own drive |

Drawing with the review panel open takes 2.5 to 2.9 ms at 211x57. Without it, this branch takes as long as the version
before it, measured in turns (2.0 to 3.8 ms on that day). Scanning C: took 8.7 to 15.2 s, and 10.0 to 18.1 s with the
version before. The PC was busier than on the day of `treemap-results.md`.

## What Windows does

Found by experiment on Windows 11, before writing the code. This decided how storr recycles.

- `ITransferSource::RecycleItem` without flags fails, and leaves the item whole, if it is in use, larger than the bin, or
  on a network path. A test repeats the case of the item that is too large.
- It lets a bin go over its size limit. Windows is known to drop the oldest items then, so storr refuses before that.
  It measures the item just before the move, one file at a time and with every hard link. The scan cannot be used for
  this: it counts repeated hard links as nothing, and the item may have grown since. Measuring makes large folders
  slower: the one with 20,000 files took 4.7 s before storr did this, and 7.1 s after.
- The shell reads `dot.` as `dot`, which can be another file. storr compares the identity of what the shell found with
  that of the marked item, and also the name, because hard links share an identity. The same goes for names that end in a space, so such items cannot be recycled at all.

## Not tested

- **A USB stick, and a drive whose bin is set to "Don't move files to the Recycle Bin".** Until someone has tried both,
  only the code and its unit tests say that items stay there.
- OneDrive. Only Proton Drive was tested. storr looks up both in the same list that Windows keeps of synced folders.
- Network drives and group policies that turn the bin off.

## Known gaps

- Quitting during a scan took 1.6 and 2.6 s in two early tries. It did not happen again in later ones, which took 0.01
  to 0.04 s, also with the version before this branch. The cause is not known.
- An item that grows between being measured and being moved can still take the bin over its limit.
- After "Windows didn't confirm the move", the treemap can be out of date until a rescan.
- A folder that holds a file with a name Windows reserves, such as `nul`, stays with "You don't have permission to move
  this", which is not the real reason.
- Drives made with `subst` probably refuse everything with "A folder in its path is a link now". This was not tried.
- The same item can be marked twice if storr was started with a folder and its drive is open too. The total then counts
  it twice, and only the first one moves.
- Linux has no common way to tell which folders are synced, so storr cannot protect those there.
- Between storr's last check and the move there is a moment in which another program could still swap an item. What moves
  then is whatever has that name, and it can be restored from the bin.
