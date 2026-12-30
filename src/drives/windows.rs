use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::ptr;

use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};
use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
use windows_sys::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE};

use super::Drive;

pub fn drives() -> Vec<Drive> {
    let mut before = 0;
    // Without this, Windows may ask for a disk to be inserted into an empty card reader.
    // SAFETY: the output outlives the call.
    unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, &mut before) };
    // SAFETY: takes no arguments.
    let present = unsafe { GetLogicalDrives() };
    let drives = ('A'..='Z')
        .enumerate()
        .filter(|(i, _)| present & (1 << i) != 0)
        .filter_map(|(_, letter)| drive(letter))
        .collect();
    // SAFETY: Windows allows leaving out the second argument.
    unsafe { SetThreadErrorMode(before, ptr::null_mut()) };
    drives
}

/// `None` for network and disc drives, and for drives with nothing in them.
fn drive(letter: char) -> Option<Drive> {
    let root = format!("{letter}:\\");
    let wide: Vec<u16> = OsStr::new(&root).encode_wide().chain([0]).collect();
    // SAFETY: `wide` ends in a zero and outlives the call.
    let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
    if ![DRIVE_FIXED, DRIVE_REMOVABLE, DRIVE_RAMDISK].contains(&kind) {
        return None;
    }
    let (mut total, mut free) = (0, 0);
    // SAFETY: `wide` ends in a zero, everything outlives the call, and the null output is optional.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), ptr::null_mut(), &mut total, &mut free) };
    if ok == 0 || total == 0 {
        return None;
    }
    let name = match label(&wide) {
        Some(label) => format!("{letter}: {label}"),
        None => format!("{letter}:"),
    };
    Some(Drive {
        name,
        root: root.into(),
        used: total.saturating_sub(free),
        total,
    })
}

fn label(root: &[u16]) -> Option<String> {
    let mut label = [0; 261]; // the longest that Windows returns
    // SAFETY: `root` ends in a zero, the buffer is as long as stated, and the rest is optional.
    let ok = unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            label.as_mut_ptr(),
            label.len() as u32,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            0,
        )
    };
    let end = label.iter().position(|c| *c == 0)?;
    let label = OsString::from_wide(&label[..end]);
    (ok != 0 && !label.is_empty()).then(|| label.to_string_lossy().into_owned())
}
