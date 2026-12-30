use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use rustix::fs::statvfs;

use super::Drive;

pub fn drives() -> Vec<Drive> {
    // Nothing sensible can be listed without this file, so a problem reading it means no drives.
    let text = std::fs::read("/proc/self/mountinfo").unwrap_or_default();
    let mounts = parse_mounts(&String::from_utf8_lossy(&text));
    let drives: Vec<Drive> = mounts.into_iter().filter_map(|m| drive(m.path)).collect();
    if drives.is_empty() {
        // Containers have none of the usual drives, but can still be explored.
        return drive("/".into()).into_iter().collect();
    }
    drives
}

/// `None` if there is nothing to explore, as with a single mounted file.
fn drive(root: PathBuf) -> Option<Drive> {
    let space = statvfs(&root).ok()?;
    let total = space.f_blocks.saturating_mul(space.f_frsize);
    if total == 0 || !root.is_dir() {
        return None;
    }
    Some(Drive {
        name: root.to_string_lossy().into_owned(),
        used: total.saturating_sub(space.f_bfree.saturating_mul(space.f_frsize)),
        total,
        root,
    })
}

struct Mount {
    path: PathBuf,
    device: String,
    /// Which part of the device is mounted. `/` is all of it.
    part: String,
    /// A scan of one part misses the others, so each is a drive of its own.
    has_subvolumes: bool,
}

/// Picks the real drives out of `/proc/self/mountinfo`. A drive that is mounted more than once is
/// taken where most of it can be seen, and then at its shortest path.
fn parse_mounts(text: &str) -> Vec<Mount> {
    let mut mounts: Vec<Mount> = Vec::new();
    for mount in text.lines().filter_map(parse_mount) {
        let same = |m: &&mut Mount| {
            m.device == mount.device && (!mount.has_subvolumes || m.part == mount.part)
        };
        let lengths = |m: &Mount| (m.part.len(), m.path.as_os_str().len());
        match mounts.iter_mut().find(same) {
            Some(known) if lengths(&mount) < lengths(known) => *known = mount,
            Some(_) => {}
            None => mounts.push(mount),
        }
    }
    mounts
}

/// A line is: ID, parent, device, part, path, options, any extra fields, `-`, type, source, more
/// options.
fn parse_mount(line: &str) -> Option<Mount> {
    let (place, source) = line.split_once(" - ")?;
    let mut place = place.split(' ').skip(2);
    let (device, part, path) = (place.next()?, place.next()?, place.next()?);
    let mut source = source.split(' ');
    let (kind, name, options) = (source.next()?, source.next()?, source.next()?);
    let is_drive = match kind {
        "squashfs" => false, // programs packed as read-only drives
        "zfs" | "drvfs" => true,
        "9p" => options.contains("aname=drvfs"), // Windows drives seen from WSL
        _ => name.starts_with("/dev/"),
    };
    is_drive.then(|| Mount {
        path: unescape(path),
        device: device.into(),
        part: part.into(),
        has_subvolumes: kind == "btrfs",
    })
}

/// Spaces and a few other characters are written as a backslash and three octal digits.
fn unescape(text: &str) -> PathBuf {
    let mut rest = text.as_bytes();
    let mut path = Vec::new();
    while let Some((&first, after)) = rest.split_first() {
        let code = after.get(..3).and_then(|digits| {
            let digits = std::str::from_utf8(digits).ok()?;
            u8::from_str_radix(digits, 8).ok()
        });
        match code {
            Some(byte) if first == b'\\' => {
                path.push(byte);
                rest = &after[3..];
            }
            _ => {
                path.push(first);
                rest = after;
            }
        }
    }
    OsString::from_vec(path).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(text: &str) -> Vec<String> {
        let paths = parse_mounts(text).into_iter().map(|m| m.path);
        paths.map(|p| p.to_str().unwrap().to_owned()).collect()
    }

    #[test]
    fn parses_mounts() {
        let text = r"82 67 8:48 / / rw,relatime - ext4 /dev/sdd rw,discard
90 82 8:64 / /mnt/my\040disk rw shared:9 master:2 - ntfs3 /dev/sde1 rw
133 82 0:71 / /mnt/c rw,noatime - 9p C:\134 rw,aname=drvfs;path=C:\;uid=1000,cache=0x5
79 82 0:36 / /usr/lib/wsl/drivers ro,noatime - 9p drivers ro,aname=drivers;fmask=222
95 82 0:50 / /tank rw - zfs tank rw,xattr
114 82 0:61 / /proc rw,nosuid shared:16 - proc proc rw
78 82 0:34 / /mnt/wsl rw,relatime shared:1 - tmpfs none rw
77 82 0:31 / /merged rw - overlay none rw,lowerdir=/modules
99 82 7:1 / /snap/core/1 ro - squashfs /dev/loop1 ro
98 82 0:55 / /mnt/share rw - nfs server:/files rw,addr=10.0.0.2
a line that makes no sense
";
        assert_eq!(paths(text), ["/", "/mnt/my disk", "/mnt/c", "/tank"]);
    }

    #[test]
    fn same_device_appears_once() {
        let text = "84 83 8:48 / /mnt/wslg/distro ro - ext4 /dev/sdd rw
82 67 8:48 / / rw,relatime - ext4 /dev/sdd rw
85 83 8:48 /data /srv/data rw - ext4 /dev/sdd rw
";
        assert_eq!(paths(text), ["/"]);
    }

    /// A data disk with one of its folders mounted at a shorter path.
    #[test]
    fn whole_disks_win_over_their_parts() {
        let text = "70 60 8:16 / /mnt/storage rw - ext4 /dev/sdb1 rw
71 60 8:16 /home /home rw - ext4 /dev/sdb1 rw
72 60 8:32 /a/b /x rw - ext4 /dev/sdc1 rw
73 60 8:32 /a /longer rw - ext4 /dev/sdc1 rw
";
        assert_eq!(paths(text), ["/mnt/storage", "/longer"]);
    }

    /// A scan does not cross from one subvolume into another, so each has to be offered.
    #[test]
    fn btrfs_subvolumes_are_separate() {
        let text = "60 1 0:33 /root / rw - btrfs /dev/sda3 rw,subvol=/root
61 60 0:33 /home /home rw - btrfs /dev/sda3 rw,subvol=/home
62 60 0:33 /home /mnt/again rw - btrfs /dev/sda3 rw,subvol=/home
";
        assert_eq!(paths(text), ["/", "/home"]);
    }
}
