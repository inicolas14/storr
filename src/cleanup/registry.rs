//! Reads Windows settings.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::ptr;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
pub use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows_sys::Win32::System::Registry::{
    HKEY, KEY_READ, REG_EXPAND_SZ, REG_SZ, RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW,
};

/// The longest name a value can have, in characters. Keys have shorter ones.
const LONGEST_NAME: usize = 16_384;

/// An open key.
struct Key(HKEY);

impl Key {
    fn open(root: HKEY, path: &str) -> Option<Self> {
        let mut key = ptr::null_mut();
        // SAFETY: the path ends in a zero, and everything outlives the call.
        let result = unsafe { RegOpenKeyExW(root, wide(path).as_ptr(), 0, KEY_READ, &mut key) };
        (result == ERROR_SUCCESS).then_some(Self(key))
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key is open, and nobody uses it after this.
        unsafe { RegCloseKey(self.0) };
    }
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// The names of the keys directly inside a key. Empty if there is no such key.
pub fn keys(root: HKEY, path: &str) -> Vec<String> {
    let Some(key) = Key::open(root, path) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    let mut buffer = vec![0; LONGEST_NAME];
    for i in 0.. {
        let mut len = buffer.len() as u32;
        // SAFETY: the key is open, the buffer is as long as stated, and the rest may be null.
        let result = unsafe {
            RegEnumKeyExW(
                key.0,
                i,
                buffer.as_mut_ptr(),
                &mut len,
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if result != ERROR_SUCCESS {
            break;
        }
        names.push(String::from_utf16_lossy(&buffer[..len as usize]));
    }
    names
}

/// The contents of all text values in a key.
pub fn texts(root: HKEY, path: &str) -> Vec<OsString> {
    let Some(key) = Key::open(root, path) else {
        return Vec::new();
    };
    let mut texts = Vec::new();
    let mut name = vec![0; LONGEST_NAME];
    // Long enough for the longest path.
    let mut data = vec![0_u16; 1 << 15];
    for i in 0.. {
        let mut name_len = name.len() as u32;
        let mut data_len = (data.len() * 2) as u32;
        let mut kind = 0;
        // SAFETY: the key is open, both buffers are as long as stated, and the rest may be null.
        let result = unsafe {
            RegEnumValueW(
                key.0,
                i,
                name.as_mut_ptr(),
                &mut name_len,
                ptr::null(),
                &mut kind,
                data.as_mut_ptr().cast(),
                &mut data_len,
            )
        };
        if result != ERROR_SUCCESS {
            break;
        }
        if [REG_SZ, REG_EXPAND_SZ].contains(&kind) {
            let text = &data[..data_len as usize / 2];
            let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
            texts.push(OsString::from_wide(&text[..end]));
        }
    }
    texts
}

#[cfg(test)]
mod tests {
    use super::*;

    const VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

    #[test]
    fn reads_settings() {
        let keys = keys(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows");
        assert!(keys.iter().any(|key| key == "CurrentVersion"));
        let texts = texts(HKEY_LOCAL_MACHINE, VERSION);
        assert!(
            texts
                .iter()
                .any(|text| text.to_string_lossy().starts_with("Windows"))
        );
    }

    #[test]
    fn what_is_not_there_is_empty() {
        let nowhere = r"SOFTWARE\storr has no such key";
        assert!(keys(HKEY_LOCAL_MACHINE, nowhere).is_empty());
        assert!(texts(HKEY_LOCAL_MACHINE, nowhere).is_empty());
    }
}
