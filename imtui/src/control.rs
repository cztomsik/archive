//! Interactive controls: focus registration, key handling, and text editing.
//!
//! A [Control] is created per frame via `ui.control(&value)`; it snapshots
//! focus and the pending key and writes state changes back through the
//! original pointer (immediate mode). Tab / Shift+Tab cycle focus through
//! all controls registered last frame.
//!
//! # Safety
//!
//! `Control` holds raw pointers into the context and the value, sound
//! while the control lives within the render callback that created it
//! (the `Builder` keeps the context alive, the app keeps the value alive
//! for the frame).

use std::marker::PhantomData;
use std::ops::{Add, Not, Sub};

use crate::context::{Context, Tick};
use crate::input::Key;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PasteMode {
    SingleLine,
    PreserveNewlines,
}

pub struct Control<'a, T: 'a> {
    ctx: *mut Context,
    value: *mut T,
    pub focused: bool,
    pending_key: Option<Key>,
    _marker: PhantomData<&'a mut T>,
}

impl<'a, T: 'a> Control<'a, T> {
    pub(crate) fn new(
        ctx: *mut Context,
        value: *mut T,
        focused: bool,
        pending_key: Option<Key>,
    ) -> Control<'a, T> {
        Control {
            ctx,
            value,
            focused,
            pending_key,
            _marker: PhantomData,
        }
    }
}

impl<'a, T: 'a + Copy> Control<'a, T> {
    /// Read the controlled value.
    pub fn value(&self) -> T {
        // SAFETY: the value is alive for the duration of the frame.
        unsafe { *self.value }
    }

    /// Set the value and request a re-render.
    pub fn set(&self, new_value: T) {
        // SAFETY: same as above; the context is alive via the Builder.
        unsafe {
            *self.value = new_value;
            (*self.ctx).next_tick = Tick::Clear;
        }
    }

    /// Toggle the value (for bools).
    pub fn toggle(&self)
    where
        T: Not<Output = T>,
    {
        self.set(!self.value());
    }

    /// True if Enter or Space was pressed while focused.
    pub fn pressed(&self) -> bool {
        matches!(self.pending_key, Some(Key::Enter) | Some(Key::Char(' ')))
    }

    /// Step the value with left/right, clamped to [min, max].
    pub fn step_number(&self, min: T, max: T, step: T)
    where
        T: Copy + PartialOrd + Add<Output = T> + Sub<Output = T>,
    {
        if let Some(k) = self.pending_key {
            let v = match k {
                Key::Left => self.value() - step,
                Key::Right => self.value() + step,
                _ => return,
            };
            // min/max are inherent methods, so clamp via comparisons
            let v = if v < min { min } else if v > max { max } else { v };
            self.set(v);
        }
    }

    /// Edit a single-line text buffer. `cur` is the cursor in bytes.
    pub fn edit_text(&self, buf: &mut [u8], len: &mut usize, cur: &mut usize) {
        *cur = (*cur).min(*len);

        let key = match self.pending_key {
            Some(k) => k,
            None => return,
        };

        match key {
            Key::Char(ch) => {
                if !insert_codepoint(buf, len, cur, ch) {
                    return;
                }
            }
            Key::PasteStart => {
                if !self.paste_text(buf, len, cur, PasteMode::SingleLine) {
                    return;
                }
            }
            Key::Backspace => {
                if *cur > 0 {
                    let n = prev_codepoint_len(&buf[..*cur]);
                    buf.copy_within(*cur..*len, *cur - n);
                    *cur -= n;
                    *len -= n;
                }
            }
            Key::Delete => {
                if *cur < *len {
                    let n = std::str::from_utf8(&buf[*cur..])
                        .ok()
                        .and_then(|s| s.chars().next())
                        .map(|c| c.len_utf8())
                        .unwrap_or(1);
                    let end = (*cur + n).min(*len);
                    buf.copy_within(end..*len, *cur);
                    *len -= end - *cur;
                }
            }
            Key::Left => {
                if *cur > 0 {
                    *cur -= prev_codepoint_len(&buf[..*cur]);
                }
            }
            Key::Right => {
                if *cur < *len {
                    let n = std::str::from_utf8(&buf[*cur..])
                        .ok()
                        .and_then(|s| s.chars().next())
                        .map(|c| c.len_utf8())
                        .unwrap_or(1);
                    *cur = (*cur + n).min(*len);
                }
            }
            Key::Home | Key::Up => *cur = 0,
            Key::End | Key::Down => *cur = *len,
            _ => return,
        }

        unsafe {
            (*self.ctx).next_tick = Tick::Clear;
        }
    }

    /// Edit a multi-line text buffer (Enter inserts newlines).
    pub fn edit_text_area(&self, buf: &mut [u8], len: &mut usize, cur: &mut usize) {
        *cur = (*cur).min(*len);

        match self.pending_key {
            Some(Key::Enter) => {
                if !insert_codepoint(buf, len, cur, '\n') {
                    return;
                }
            }
            Some(Key::PasteStart) => {
                if !self.paste_text(buf, len, cur, PasteMode::PreserveNewlines) {
                    return;
                }
            }
            _ => {
                self.edit_text(buf, len, cur);
                return;
            }
        }

        unsafe {
            (*self.ctx).next_tick = Tick::Clear;
        }
    }

    fn paste_text(
        &self,
        buf: &mut [u8],
        len: &mut usize,
        cur: &mut usize,
        mode: PasteMode,
    ) -> bool {
        let mut inserted = false;

        loop {
            let maybe_key = crate::input::poll_key(unsafe { (*self.ctx).stdin_fd() }, 1_000);
            let maybe_key = match maybe_key {
                Ok(k) => k,
                Err(_) => break,
            };
            let key = match maybe_key {
                Some(k) => k,
                None => break,
            };

            match key {
                Key::PasteEnd => break,
                Key::Char(ch) => {
                    if (ch as u32) >= 0x20 && (ch as u32) != 0x7F {
                        inserted = insert_codepoint(buf, len, cur, ch) || inserted;
                    }
                }
                Key::Enter => {
                    let ch = if mode == PasteMode::PreserveNewlines {
                        '\n'
                    } else {
                        ' '
                    };
                    inserted = insert_codepoint(buf, len, cur, ch) || inserted;
                }
                Key::Tab => {
                    inserted = insert_codepoint(buf, len, cur, ' ') || inserted;
                }
                _ => {}
            }
        }

        inserted
    }
}

impl<'a> Control<'a, usize> {
    /// Navigate among `len` items with two keys (e.g. up/down), wrapping.
    pub fn navigate(&self, key_a: Key, key_b: Key, len: usize) {
        if len == 0 {
            return;
        }
        let Some(k) = self.pending_key else {
            return;
        };
        if k == key_a {
            self.set((self.value() + len - 1) % len);
        }
        if k == key_b {
            self.set((self.value() + 1) % len);
        }
    }
}

impl<'a> Control<'a, i32> {
    /// Edit a number: type digits, backspace removes the last, '-' flips sign.
    pub fn edit_number(&self) {
        let key = match self.pending_key {
            Some(k) => k,
            None => return,
        };
        match key {
            Key::Backspace => {
                let v = self.value();
                self.set(v / 10);
            }
            Key::Char(ch) => match ch {
                '0'..='9' => {
                    let digit = ch as i32 - '0' as i32;
                    let v = self.value();
                    self.set(if v >= 0 {
                        v.wrapping_mul(10).wrapping_add(digit)
                    } else {
                        v.wrapping_mul(10).wrapping_sub(digit)
                    });
                }
                '-' => self.set(self.value().wrapping_neg()),
                _ => {}
            },
            _ => {}
        }
    }
}

/// Insert a codepoint at the cursor position. Returns false on overflow.
fn insert_codepoint(buf: &mut [u8], len: &mut usize, cur: &mut usize, ch: char) -> bool {
    let mut enc = [0u8; 4];
    let s = ch.encode_utf8(&mut enc);
    let n = s.len();
    if *len + n > buf.len() {
        return false;
    }
    buf.copy_within(*cur..*len, *cur + n);
    buf[*cur..*cur + n].copy_from_slice(s.as_bytes());
    *cur += n;
    *len += n;
    true
}

/// Return the byte length of the codepoint just before `pos` in `text`.
fn prev_codepoint_len(text: &[u8]) -> usize {
    let mut i = text.len();
    while i > 0 {
        i -= 1;
        // Continuation bytes have the pattern 10xxxxxx
        if text[i] & 0xC0 != 0x80 {
            break;
        }
    }
    text.len() - i
}
