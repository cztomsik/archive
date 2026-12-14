//! Non-blocking keyboard input from a raw-mode terminal, including CSI/SS3
//! escape sequences, UTF-8, bracketed paste, and SGR mouse reporting.

use std::ffi::c_int;
use std::io;

use libc::{EINTR, POLLIN, poll, pollfd, read};

/// A decoded key press.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Char(char),
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Tab,
    ShiftTab,
    Enter,
    Backspace,
    Delete,
    Escape,
    CtrlC,
    CtrlD,
    PasteStart,
    PasteEnd,
    ScrollUp,
    ScrollDown,
    DragStart,
    DragEnd,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    Unknown,
}

impl Key {
    /// The key's tag name (for menu bar labels).
    pub fn name(self) -> std::borrow::Cow<'static, str> {
        use std::borrow::Cow;
        match self {
            Key::Char(c) => Cow::Owned(c.to_string()),
            k => Cow::Borrowed(match k {
                Key::Char(_) => unreachable!(),
                Key::Up => "up",
                Key::Down => "down",
                Key::Left => "left",
                Key::Right => "right",
                Key::Home => "home",
                Key::End => "end",
                Key::PageUp => "page_up",
                Key::PageDown => "page_down",
                Key::Tab => "tab",
                Key::ShiftTab => "shift_tab",
                Key::Enter => "enter",
                Key::Backspace => "backspace",
                Key::Delete => "delete",
                Key::Escape => "escape",
                Key::CtrlC => "ctrl_c",
                Key::CtrlD => "ctrl_d",
                Key::PasteStart => "paste_start",
                Key::PasteEnd => "paste_end",
                Key::ScrollUp => "scroll_up",
                Key::ScrollDown => "scroll_down",
                Key::DragStart => "drag_start",
                Key::DragEnd => "drag_end",
                Key::F1 => "f1",
                Key::F2 => "f2",
                Key::F3 => "f3",
                Key::F4 => "f4",
                Key::F5 => "f5",
                Key::F6 => "f6",
                Key::F7 => "f7",
                Key::F8 => "f8",
                Key::F9 => "f9",
                Key::F10 => "f10",
                Key::F11 => "f11",
                Key::F12 => "f12",
                Key::Unknown => "unknown",
            }),
        }
    }
}

/// Poll for a key without blocking. Returns `None` if no key is available.
/// `timeout_ms` is the poll timeout.
pub fn poll_key(fd: c_int, timeout_ms: i32) -> io::Result<Option<Key>> {
    Ok(if poll_readable(fd, timeout_ms)? {
        Some(read_key(fd)?)
    } else {
        None
    })
}

/// True if `fd` has input available within the timeout.
pub fn poll_readable(fd: c_int, timeout_ms: i32) -> io::Result<bool> {
    let mut pfd = pollfd {
        fd,
        events: POLLIN,
        revents: 0,
    };
    let rc = unsafe { poll(&mut pfd, 1 as libc::nfds_t, timeout_ms as libc::c_int) };
    if rc < 0 {
        let e = io::Error::last_os_error();
        if e.kind() == io::ErrorKind::Interrupted {
            return Ok(false);
        }
        return Err(e);
    }
    Ok(rc > 0)
}

/// Read a single (possibly multi-byte) key from `fd`. `fd` must have data.
pub fn read_key(fd: c_int) -> io::Result<Key> {
    let ch = read_byte(fd)?;

    Ok(match ch {
        0x03 => Key::CtrlC,
        0x04 => Key::CtrlD,
        // A lone ESC is an escape; ESC followed by more bytes is an escape sequence.
        0x1B => {
            if poll_readable(fd, 100)? {
                read_csi(fd)?
            } else {
                Key::Escape
            }
        }
        b'\t' => Key::Tab,
        b'\r' | b'\n' => Key::Enter,
        0x7F | 0x08 => Key::Backspace,
        _ => Key::Char(read_utf8(fd, ch)?),
    })
}

/// Read a CSI (or SS3) escape sequence. `fd` has already yielded the ESC.
fn read_csi(fd: c_int) -> io::Result<Key> {
    match read_more(fd)? {
        // SS3: macOS terminal app
        b'O' => match read_more(fd)? {
            b'P' => Ok(Key::F1),
            b'Q' => Ok(Key::F2),
            b'R' => Ok(Key::F3),
            b'S' => Ok(Key::F4),
            _ => Ok(Key::Unknown),
        },
        b'[' => {
            // Read until the final byte (0x40..=0x7E)
            let mut seq = [0u8; 32];
            let mut i = 0;
            loop {
                let ch = read_more(fd)?;
                seq[i] = ch;
                i += 1;
                if (0x40..=0x7E).contains(&ch) {
                    break; // this was the final byte
                }
                if i == seq.len() {
                    break;
                }
            }
            Ok(decode_csi(&seq[..i]))
        }
        _ => Ok(Key::Unknown),
    }
}

/// Read a full UTF-8 codepoint given its first byte.
fn read_utf8(fd: c_int, first: u8) -> io::Result<char> {
    let seq_len = first_len(first);
    if seq_len == 1 {
        return Ok(first as char);
    }
    let mut buf = [0u8; 4];
    buf[0] = first;
    for b in buf[1..seq_len].iter_mut() {
        *b = read_more(fd)?;
    }
    Ok(std::str::from_utf8(&buf[..seq_len])
        .ok()
        .and_then(|s| s.chars().next())
        .unwrap_or(first as char))
}

/// The number of bytes in the UTF-8 sequence starting with `first`.
fn first_len(first: u8) -> usize {
    if first < 0x80 {
        1
    } else if first & 0xE0 == 0xC0 {
        2
    } else if first & 0xF0 == 0xE0 {
        3
    } else if first & 0xF8 == 0xF0 {
        4
    } else {
        1
    }
}

/// Read one byte, blocking (polling) until it is available.
fn read_more(fd: c_int) -> io::Result<u8> {
    loop {
        if !poll_readable(fd, 1_000)? {
            continue;
        }
        let mut b = [0u8; 1];
        let n = unsafe { read(fd, b.as_mut_ptr() as *mut _, 1) };
        if n == 1 {
            return Ok(b[0]);
        }
        if n < 0 && io::Error::last_os_error().raw_os_error() == Some(EINTR) {
            continue;
        }
        return Err(io::Error::last_os_error());
    }
}

fn read_byte(fd: c_int) -> io::Result<u8> {
    let mut b = [0u8; 1];
    let n = unsafe { read(fd, b.as_mut_ptr() as *mut _, 1) };
    if n == 1 {
        return Ok(b[0]);
    }
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    Err(io::Error::new(io::ErrorKind::UnexpectedEof, "stdin closed"))
}

/// Decode a CSI sequence (bytes after ESC `[`, including the final byte).
pub fn decode_csi(seq: &[u8]) -> Key {
    let final_byte = *seq.last().unwrap_or(&b'~');
    let params = &seq[..seq.len().saturating_sub(1)];

    // NOTE: the original Zig code guarded this with 'A'..='F', which made the
    // 'H' (cursor home) case dead code — widened to actually decode ESC[H.
    if (b'A'..=b'H').contains(&final_byte) {
        return match final_byte {
            b'A' => Key::Up,
            b'B' => Key::Down,
            b'C' => Key::Right,
            b'D' => Key::Left,
            b'H' => Key::Home,
            b'F' => Key::End,
            _ => Key::Unknown,
        };
    }

    if final_byte == b'Z' && params.is_empty() {
        return Key::ShiftTab;
    }

    if final_byte == b'M' || final_byte == b'm' {
        // SGR mouse events
        if params.starts_with(b"<64") {
            return Key::ScrollUp;
        }
        if params.starts_with(b"<65") {
            return Key::ScrollDown;
        }
        if params.starts_with(b"<16") {
            return Key::DragStart;
        }
        if params.starts_with(b"<17") {
            return Key::DragEnd;
        }
        return Key::Unknown;
    }

    if final_byte != b'~' {
        return Key::Unknown;
    }

    let n: u32 = params
        .iter()
        .fold(0, |acc, d| acc * 10 + d.wrapping_sub(b'0') as u32);
    match n {
        1 | 7 => Key::Home,
        3 => Key::Delete,
        4 | 8 => Key::End,
        5 => Key::PageUp,
        6 => Key::PageDown,
        11 => Key::F1,
        12 => Key::F2,
        13 => Key::F3,
        14 => Key::F4,
        15 => Key::F5,
        17 => Key::F6,
        18 => Key::F7,
        19 => Key::F8,
        20 => Key::F9,
        21 => Key::F10,
        23 => Key::F11,
        24 => Key::F12,
        200 => Key::PasteStart,
        201 => Key::PasteEnd,
        _ => Key::Unknown,
    }
}
