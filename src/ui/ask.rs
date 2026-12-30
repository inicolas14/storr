//! Asks the terminal which colours it uses. Many answer; the rest are recognised quickly.

use std::io::{self, IsTerminal, Write};
use std::time::{Duration, Instant};

use super::palette::{Rgb, TerminalColors};

/// `None` if the terminal does not say, or takes longer than `limit`.
///
/// The terminal must be in raw mode. Anything typed meanwhile is lost.
pub fn terminal_colors(limit: Duration) -> Option<TerminalColors> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return None;
    }
    let reply = system::ask(&question(), Instant::now() + limit).ok()?;
    parse_reply(&reply)
}

/// Every terminal answers the last part, which asks what kind it is. One that skips the colours is
/// noticed that way, without waiting for the time limit.
fn question() -> String {
    let mut text = String::new();
    for slot in 0..16 {
        text += &format!("\x1b]4;{slot};?\x1b\\");
    }
    text + "\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b[c"
}

/// True once the answer to the last part has arrived.
fn is_complete(reply: &str) -> bool {
    reply
        .rsplit_once("\x1b[?")
        .is_some_and(|(_, last)| last.ends_with('c'))
}

fn parse_reply(reply: &str) -> Option<TerminalColors> {
    let (mut palette, mut foreground, mut background) = ([None; 16], None, None);
    for answer in reply.split("\x1b]").skip(1) {
        let end = answer.find(['\x07', '\x1b']).unwrap_or(answer.len());
        let mut parts = answer[..end].split(';');
        match (parts.next()?, parts.next()?, parts.next()) {
            ("4", slot, Some(color)) => {
                *palette.get_mut(slot.parse::<usize>().ok()?)? = parse_color(color);
            }
            ("10", color, None) => foreground = parse_color(color),
            ("11", color, None) => background = parse_color(color),
            _ => {}
        }
    }
    let mut colors = TerminalColors {
        palette: [Rgb(0, 0, 0); 16],
        foreground: foreground?,
        background: background?,
    };
    for (color, answer) in colors.palette.iter_mut().zip(palette) {
        *color = answer?;
    }
    Some(colors)
}

/// Reads `rgb:15/16/1e`, with one to four digits for each part.
fn parse_color(text: &str) -> Option<Rgb> {
    let (kind, parts) = text.split_once(':')?;
    if !matches!(kind, "rgb" | "rgba") {
        return None;
    }
    let mut parts = parts.split('/').map(|digits| {
        if digits.len() > 4 {
            return None;
        }
        let value = u32::from(u16::from_str_radix(digits, 16).ok()?);
        let largest = 16u32.pow(digits.len() as u32) - 1;
        Some((value * 255 / largest) as u8)
    });
    Some(Rgb(parts.next()??, parts.next()??, parts.next()??))
}

fn send(question: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(question.as_bytes())?;
    out.flush()
}

#[cfg(target_os = "linux")]
mod system {
    use std::io;
    use std::time::Instant;

    use rustix::event::{PollFd, PollFlags, Timespec, poll};

    pub fn ask(question: &str, deadline: Instant) -> io::Result<String> {
        super::send(question)?;
        let input = io::stdin();
        let mut reply = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let left = Timespec::try_from(left).map_err(io::Error::other)?;
            let mut waiting = [PollFd::new(&input, PollFlags::IN)];
            if poll(&mut waiting, Some(&left))? == 0 {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let mut bytes = [0; 1024];
            // Read directly, because `io::Stdin` could keep part of the input to itself.
            let len = rustix::io::read(&input, &mut bytes)?;
            if len == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            reply.extend_from_slice(&bytes[..len]);
            let text = String::from_utf8_lossy(&reply);
            if super::is_complete(&text) {
                return Ok(text.into_owned());
            }
        }
    }
}

#[cfg(windows)]
mod system {
    use std::io;
    use std::time::Instant;

    use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Console::{
        ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
        GetConsoleMode, GetStdHandle, INPUT_RECORD, KEY_EVENT, ReadConsoleInputW, STD_INPUT_HANDLE,
        STD_OUTPUT_HANDLE, SetConsoleMode,
    };
    use windows_sys::Win32::System::Threading::WaitForSingleObject;

    /// Changes how a console handle behaves, and changes it back when dropped.
    struct Mode {
        handle: HANDLE,
        before: u32,
    }

    impl Mode {
        fn change(handle: HANDLE, new: impl Fn(u32) -> u32) -> io::Result<Self> {
            let mut before = 0;
            // SAFETY: the output outlives the call. A bad handle is reported as an error.
            if unsafe { GetConsoleMode(handle, &mut before) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: as above.
            if unsafe { SetConsoleMode(handle, new(before)) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self { handle, before })
        }
    }

    impl Drop for Mode {
        fn drop(&mut self) {
            // SAFETY: the handle worked before, and a failure here changes nothing.
            unsafe { SetConsoleMode(self.handle, self.before) };
        }
    }

    pub fn ask(question: &str, deadline: Instant) -> io::Result<String> {
        // SAFETY: neither call takes a pointer.
        let (input, output) = unsafe {
            (
                GetStdHandle(STD_INPUT_HANDLE),
                GetStdHandle(STD_OUTPUT_HANDLE),
            )
        };
        let _output = Mode::change(output, |mode| {
            mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING
        })?;
        // On its own, so that the answer arrives exactly as the terminal sent it.
        let _input = Mode::change(input, |_| ENABLE_VIRTUAL_TERMINAL_INPUT)?;
        super::send(question)?;

        let mut reply = String::new();
        while !super::is_complete(&reply) {
            let left = deadline.saturating_duration_since(Instant::now());
            // SAFETY: takes no pointers.
            if unsafe { WaitForSingleObject(input, left.as_millis() as u32) } != WAIT_OBJECT_0 {
                return Err(io::ErrorKind::TimedOut.into());
            }
            read(input, &mut reply)?;
        }
        Ok(reply)
    }

    /// Adds the characters that are waiting to be read.
    fn read(input: HANDLE, reply: &mut String) -> io::Result<()> {
        const EMPTY: INPUT_RECORD = INPUT_RECORD {
            EventType: 0,
            // SAFETY: zeros are valid for every kind of input event.
            Event: unsafe { std::mem::zeroed() },
        };
        let mut events = [EMPTY; 128];
        let mut count = 0;
        // SAFETY: the buffer is as long as stated, and both outputs outlive the call.
        let ok = unsafe {
            ReadConsoleInputW(input, events.as_mut_ptr(), events.len() as u32, &mut count)
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        for event in &events[..count as usize] {
            if u32::from(event.EventType) != KEY_EVENT {
                continue;
            }
            // SAFETY: the type says that this is a key event, and its character is plain data.
            let (down, unit) = unsafe {
                let key = event.Event.KeyEvent;
                (key.bKeyDown != 0, key.uChar.UnicodeChar)
            };
            // Answers are plain ASCII, so half of a longer character is of no interest.
            if down && unit != 0 {
                reply.extend(char::from_u32(unit.into()));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reply giving every colour the value `color(n)`; 16 is the text and 17 the background.
    fn reply(end: &str, color: impl Fn(usize) -> String) -> String {
        let mut text = String::new();
        for n in 0..16 {
            text += &format!("\x1b]4;{n};{}{end}", color(n));
        }
        text += &format!("\x1b]10;{}{end}\x1b]11;{}{end}", color(16), color(17));
        text + "\x1b[?61;4;6c"
    }

    #[test]
    fn reads_a_full_reply() {
        for end in ["\x1b\\", "\x07"] {
            let colors = parse_reply(&reply(end, |n| format!("rgb:{n:02x}{n:02x}/1616/1e1e")));

            let colors = colors.expect("all colours were given");
            assert_eq!(colors.palette[0], Rgb(0, 0x16, 0x1E));
            assert_eq!(colors.palette[15], Rgb(15, 0x16, 0x1E));
            assert_eq!(colors.foreground, Rgb(16, 0x16, 0x1E));
            assert_eq!(colors.background, Rgb(17, 0x16, 0x1E));
        }
    }

    #[test]
    fn colours_come_in_several_lengths() {
        let read = |color: &str| {
            parse_reply(&reply("\x07", |_| color.into()))
                .unwrap()
                .background
        };

        assert_eq!(read("rgb:15/16/1e"), Rgb(0x15, 0x16, 0x1E));
        assert_eq!(read("rgb:1515/1616/1e1e"), Rgb(0x15, 0x16, 0x1E));
        assert_eq!(read("rgb:f/0/f"), Rgb(255, 0, 255));
        assert_eq!(read("rgba:1515/1616/1e1e/ffff"), Rgb(0x15, 0x16, 0x1E));
    }

    #[test]
    fn incomplete_replies_are_not_used() {
        let full = reply("\x07", |_| "rgb:15/16/1e".into());

        assert_eq!(parse_reply(""), None);
        assert_eq!(parse_reply("\x1b[?61;4;6c"), None);
        assert_eq!(
            parse_reply(&full.replace("\x1b]4;7;rgb:15/16/1e\x07", "")),
            None
        );
        assert_eq!(
            parse_reply(&full.replace("rgb:15/16/1e", "rgb:15/16/xx")),
            None
        );
        let absurd = format!("rgb:{}/16/1e", "0".repeat(99));
        assert_eq!(parse_reply(&full.replace("rgb:15/16/1e", &absurd)), None);
        assert_eq!(parse_reply(&full.replace("]4;7;", "]4;99;")), None);
    }

    #[test]
    fn the_last_answer_ends_the_reply() {
        let full = reply("\x1b\\", |_| "rgb:15/16/1e".into());

        assert!(is_complete(&full));
        assert!(is_complete("\x1b[?1;0c"));
        assert!(!is_complete(&full[..full.len() - 1]));
        assert!(!is_complete("\x1b]4;0;rgb:0c0c"));
        assert!(!is_complete(""));
    }
}
