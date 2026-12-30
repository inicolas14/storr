# Scanner results, 2026-12-30

Stage 1 of the plan ends with a decision: is our own scanner fast and accurate enough to build on?
**Yes. On Windows it is about twice as fast as gdu on repeat scans, and accurate.** Scans that start with nothing cached have not been compared with gdu.

All numbers were taken again after the final code review, except where marked "before the review".
Memory was measured again in stage 2.

## Setup

- Intel Core i5-11400 (6 cores, 12 threads), 32 GB of memory, Windows 11 Pro, Defender on, no administrator rights
- C: and D: are NVMe SSDs. E: is a spinning hard disk (SATA). All are NTFS.
- gdu 6.0.0, official Windows build, checksum verified
- Median of 5 runs each in alternating order, after one uncounted pair: `scripts/compare-gdu.ps1`
- Those runs had folder data already cached by Windows, so they compare the programs more than the drives

## Speed

| Drive | Files | storr | gdu | storr takes |
|---|---|---|---|---|
| C: | 1,395,707 | 6.7 s | 13.6 s | 0.49 times as long |
| D: | 153,419 | 0.11 s | 0.26 s | 0.40 times as long |
| E: | 218,698 | 0.10 s | 0.24 s | 0.40 times as long |

First scan of each drive in this session, storr only, before the review: C: 41 s, D: 0.7 s, E: 27 s. The first folder arrived in
under 1 ms every time.

### Threads (cached, three runs each, median, before the review)

| Threads | C: | E: |
|---|---|---|
| 1 | 30.2 s | 431 ms |
| 4 | 10.5 s | 175 ms |
| 8 | 7.4 s | 121 ms |
| 12 | 7.5 s | 121 ms |
| 24 | 6.6 s | 92 ms |

The default stays at one thread per processor, up to 16: 12 on this PC. On these cached runs, 12 threads took 14%
longer than 24 on C: and 32% longer on E:. The default was still not raised, because a spinning disk may get slower
with more threads when nothing is cached, and that could not be measured.

## Accuracy

| Check | Result |
|---|---|
| Every file on C: that could be opened, compared with a direct lookup | 1,140,297 files, 0.002% too low in total |
| Repeat hard links on C: confirmed to have several names | 255,055 of 255,055 |
| One in 20 files on D: and E:, before the review | No differences |

- 351 files on C: could not be opened, so they were not checked.
- The remaining 7.5 MB is files whose length changed as well, which points to files in use.
- Before the review the same check was 0.096% too low. Part of the improvement is a fix: files that a listing shows as
  taking no space are now looked up directly. The rest may be the first check itself, because opening a file can
  bring its listing up to date. Expect a first scan to land somewhere between the two.
- One-in-20 samples of C: gave answers from 5 to 41 MB because a few large files dominate. Check every file
  before relying on this number.
- The review found that files compressed with `compact /exe` counted as 0 bytes. This PC hardly uses that, so the checks
  above did not show it. It is fixed and has a test.
- gdu reports about 25 GB more on C:. It counts a hard-linked file once per name: a 10 MiB file with two names
  shows as 20 MiB. Counting ours that way would add 26 GB.
- Before the review, C: had 383.4 GiB in use, of which we found 361.0 GiB. The other 22.4 GiB was not broken down.
  474 folders could not be read without administrator rights, and NTFS keeps its own records too. This is what the
  "not visible to storr" figure is for.

## Memory

| Drive | Peak storr | Peak gdu |
|---|---|---|
| C:, end of stage 1 | 159 MB | 59 MB |
| C:, after the stage 2 fix | 134 MB | 64 MB |

C: now works out at 96 MB per million files, down from 114. The target is under 100, so there is little room to spare.
A drive with unusually long names could go over it.

- The fix: hard links are remembered with 8 bytes per file instead of 16, and what only folders need is stored apart
  from files.
- The scan is no slower: four alternating runs each gave medians of 6.3 s before and 6.0 s after, with ranges that
  overlap.
- gdu ran in summary mode, which may not keep every item as a browsable tree must, so its figure is not a
  like-for-like target.

## Not measured

- Uncached scans by thread count, or against gdu. Clearing the Windows cache needs administrator rights. This
  matters most for the spinning disk, where fewer threads might be faster.
- Speed on Linux. Only the tests ran there.
- OneDrive with real cloud files. The OneDrive folder on this PC holds one ordinary file. The rule for cloud folders
  is tested only with made-up values.
- USB sticks and network drives.
