//! Sizes and names as text that is safe to show.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// How sizes are labelled. Both count in steps of 1024.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Units {
    /// GB, as in Explorer.
    Windows,
    /// GiB.
    Linux,
}

impl Units {
    /// What people on this system are used to.
    pub fn here() -> Self {
        if cfg!(windows) {
            Units::Windows
        } else {
            Units::Linux
        }
    }
}

/// A short form such as `9.1 GB` or `340 MB`.
pub fn size(bytes: u64, units: Units) -> String {
    const LETTERS: [&str; 7] = ["", "K", "M", "G", "T", "P", "E"];
    let mut value = bytes as f64;
    let mut step = 0;
    // What would round to 1024 is written as 1.0 of the next unit.
    while value >= 1023.5 && step + 1 < LETTERS.len() {
        value /= 1024.0;
        step += 1;
    }
    let ending = match units {
        Units::Linux if step > 0 => "iB",
        _ => "B",
    };
    let decimals = usize::from(step > 0 && value < 9.95);
    format!("{value:.decimals$} {}{ending}", LETTERS[step])
}

/// A whole number with a comma between every three digits.
pub fn count(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// A name that is safe to show. Names can hold control characters, which would move the cursor or
/// change the terminal's settings, and invisible ones that make text run the other way, which can
/// make a program look like a picture.
pub fn clean(name: &OsStr) -> String {
    let is_unsafe = |c: char| {
        c.is_control()
            || matches!(
                c,
                '\u{61C}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
            )
    };
    name.to_string_lossy()
        .chars()
        .map(|c| if is_unsafe(c) { '·' } else { c })
        .collect()
}

/// The name for the folder that storr was started with: its path, the way people write it.
pub fn root_name(root: &Path) -> OsString {
    let text = root.to_string_lossy();
    let Some(plain) = text.strip_prefix(r"\\?\") else {
        return root.into();
    };
    // Windows writes the full form of a network path in this way.
    match plain.strip_prefix(r"UNC\") {
        Some(share) => format!(r"\\{share}").into(),
        None => plain.into(),
    }
}

/// Splits text into what people see as single characters, with the columns each takes up.
pub(super) fn characters(text: &str) -> impl Iterator<Item = (&str, usize)> {
    text.graphemes(true)
        .map(|character| (character, character.width()))
        .filter(|(_, width)| *width > 0)
}

/// How many columns the text takes up.
pub fn width(text: &str) -> usize {
    characters(text).map(|(_, width)| width).sum()
}

/// Cuts text that is too long, and shows that with `…`.
pub fn fit(text: &str, columns: usize) -> String {
    if width(text) <= columns {
        return text.into();
    }
    let Some(room) = columns.checked_sub(1) else {
        return String::new();
    };
    let mut cut = String::new();
    let mut used = 0;
    for (character, width) in characters(text) {
        if used + width > room {
            break;
        }
        cut += character;
        used += width;
    }
    cut + "…"
}

/// Cuts a path that is too long, but keeps its last name if there is any room for that.
pub fn fit_path(path: &str, columns: usize, separator: char) -> String {
    let name = path.rsplit(separator).next().unwrap_or(path);
    if width(path) <= columns {
        return path.into();
    }
    let Some(room) = columns.checked_sub(width(name) + 2) else {
        return fit(name, columns);
    };
    let mut start = String::new();
    let mut used = 0;
    for (character, width) in characters(path) {
        used += width;
        if used > room {
            break;
        }
        start += character;
    }
    format!("{start}…{separator}{name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    #[test]
    fn sizes_are_short() {
        let windows = |bytes| size(bytes, Units::Windows);
        assert_eq!(windows(0), "0 B");
        assert_eq!(windows(1023), "1023 B");
        assert_eq!(windows(1024), "1.0 KB");
        assert_eq!(windows(340 << 20), "340 MB");
        assert_eq!(windows(9 * GB + GB / 10), "9.1 GB");
        assert_eq!(windows(50 * GB), "50 GB");
        assert_eq!(windows(1024 * GB + 600 * GB), "1.6 TB");
        assert_eq!(windows(u64::MAX), "16 EB");
    }

    #[test]
    fn sizes_round_into_the_next_unit() {
        assert_eq!(size(10 * GB - 1, Units::Windows), "10 GB");
        assert_eq!(size(1024 * GB - 1, Units::Windows), "1.0 TB");
    }

    #[test]
    fn linux_has_its_own_labels() {
        assert_eq!(size(5, Units::Linux), "5 B");
        assert_eq!(size(2048, Units::Linux), "2.0 KiB");
        assert_eq!(size(50 * GB, Units::Linux), "50 GiB");
    }

    #[test]
    fn long_numbers_are_grouped() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1_000), "1,000");
        assert_eq!(count(1_396_641), "1,396,641");
    }

    /// Names can hold anything. Some of it would change the terminal or mislead the reader.
    #[test]
    fn names_are_made_safe() {
        let clean = |name: &str| super::clean(OsStr::new(name));
        assert_eq!(clean("a\x1b[2Jb\n"), "a·[2Jb·");
        assert_eq!(clean("photo\u{202E}gpj.exe"), "photo·gpj.exe");
        assert_eq!(clean("\u{2066}\u{200F}\u{9B}31m"), "···31m");
        assert_eq!(clean("写真 naïve 🎉.txt"), "写真 naïve 🎉.txt");
    }

    /// `\\\\?\\` lifts the length limit on Windows. It means nothing to people.
    #[test]
    fn root_names_are_plain() {
        let name = |path: &str| root_name(std::path::Path::new(path));
        assert_eq!(name(r"\\?\D:\Games"), r"D:\Games");
        assert_eq!(name(r"\\?\UNC\server\share"), r"\\server\share");
        assert_eq!(name("/home/me"), "/home/me");
    }

    #[test]
    fn long_text_is_cut() {
        assert_eq!(fit("Downloads", 9), "Downloads");
        assert_eq!(fit("Downloads", 8), "Downloa…");
        assert_eq!(fit("Downloads", 1), "…");
        assert_eq!(fit("Downloads", 0), "");
        assert_eq!(fit("写真フォルダ", 12), "写真フォルダ");
        assert_eq!(fit("写真フォルダ", 6), "写真…");
        assert_eq!(fit("e\u{301}te\u{301}s", 3), "e\u{301}t…");
    }

    #[test]
    fn cut_text_always_fits() {
        const PIECES: [&str; 10] = [
            "a",
            "写",
            "🎉",
            "👩‍🚀",
            "\u{301}",
            " ",
            "ﾊﾟ",
            "·",
            "🇳🇱",
            "\u{200B}",
        ];
        let mut seed = 99u64;
        let mut below = |limit: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % limit) as usize
        };
        for _ in 0..1000 {
            let text: String = (0..below(20)).map(|_| PIECES[below(10)]).collect();
            let columns = below(25);
            let cut = fit(&text, columns);
            assert!(width(&cut) <= columns, "{text:?} in {columns} gave {cut:?}");
            assert_eq!(cut == text, width(&text) <= columns);
        }
    }

    #[test]
    fn paths_are_cut_in_the_middle() {
        let path = r"C:\Users\me\Downloads\windows.iso";
        let fit = |columns| fit_path(path, columns, '\\');
        assert_eq!(fit(34), path);
        assert_eq!(fit(28), r"C:\Users\me\Dow…\windows.iso");
        assert_eq!(fit(14), r"C…\windows.iso");
        assert_eq!(fit(13), r"…\windows.iso");
        assert_eq!(fit(12), "windows.iso");
        assert_eq!(fit(8), "windows…");
        assert_eq!(fit(0), "");
        assert_eq!(fit_path("/home/me/写真.zip", 11, '/'), "/…/写真.zip");
        for columns in 0..40 {
            assert!(width(&fit(columns)) <= columns);
        }
    }
}
