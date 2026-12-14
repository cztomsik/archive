//! Raw terminal management and the double-buffered cell canvas.
//!
//! The [Screen] owns a back buffer (the drawing target) and a front buffer
//! (the last flushed state); [Screen::flush] diffs them and emits minimal
//! ANSI escape sequences for the cells that changed.
//!
//! # Safety model
//!
//! Drawing methods take `&self` and mutate the back buffer through an
//! `UnsafeCell` — sound because the single `Builder` handed out by
//! `Context::tick` is the sole owner of the screen during the render
//! phase, and all structural mutations (resize, buffer swap) happen in
//! `tick` phases where no `Builder` exists.

use std::cell::UnsafeCell;
use std::ffi::c_int;
use std::io;
use std::mem;
use std::ptr;

use libc::{
    STDIN_FILENO, STDOUT_FILENO, TCSAFLUSH, TIOCGWINSZ, ioctl, isatty, tcgetattr, tcsetattr,
    winsize,
};

use crate::theme::{Theme, ThemeColor};

// Terminal DEC private modes
pub const ALT_SCREEN: u32 = 1049; // separate screen buffer
pub const BRACKETED_PASTE: u32 = 2004; // paste without interpreting as keys
pub const MOUSE_BUTTONS: u32 = 1000; // mouse press/release
pub const MOUSE_DRAG: u32 = 1002; // mouse drag
pub const MOUSE_ANY: u32 = 1003; // all mouse movement
pub const MOUSE_SGR: u32 = 1006; // SGR mouse encoding
pub const SHOW_CURSOR: u32 = 25; // show the terminal cursor

/// One terminal cell. `ch` is a unicode scalar; 0 marks "empty" (used to
/// force an initial full redraw).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: u32,
    pub fg: ThemeColor,
    pub bg: ThemeColor,
    pub z: i8,
}

impl Cell {
    pub const fn default() -> Cell {
        Cell {
            ch: ' ' as u32,
            fg: ThemeColor::Text,
            bg: ThemeColor::Base1,
            z: 0,
        }
    }
}

/// A w*h cell grid.
pub struct Buffer {
    pub size: (i32, i32), // (w, h)
    cells: UnsafeCell<Vec<Cell>>,
}

impl Buffer {
    fn new(size: (i32, i32)) -> Buffer {
        let n = (size.0 as usize) * (size.1 as usize);
        Buffer {
            size,
            cells: UnsafeCell::new(vec![Cell::default(); n]),
        }
    }

    /// A cell with no glyph, to force a redraw of every position.
    fn new_empty(size: (i32, i32)) -> Buffer {
        let mut b = Buffer::new(size);
        for c in b.exclusive_mut() {
            c.ch = 0;
        }
        b
    }

    // Exclusive access: only valid while no Builder exists (tick phases).
    fn exclusive_mut(&mut self) -> &mut Vec<Cell> {
        unsafe { &mut *self.cells.get() }
    }

    // Draw-phase access: valid only while the Builder owns the screen.
    // SAFETY: guaranteed by the single-Builder invariant (see module docs).
    // This is the intentional interior-mutability core of the screen.
    #[allow(clippy::mut_from_ref)]
    fn draw_mut(&self) -> &mut Vec<Cell> {
        unsafe { &mut *self.cells.get() }
    }

    fn draw_shared(&self) -> &Vec<Cell> {
        unsafe { &*self.cells.get() }
    }

    fn resize(&mut self, new_size: (i32, i32)) {
        let new_n = (new_size.0 as usize) * (new_size.1 as usize);
        let cells = self.exclusive_mut();
        cells.resize(new_n, Cell::default());
        self.size = new_size;
    }

    fn clear(&mut self) {
        let cells = self.exclusive_mut();
        for c in cells.iter_mut() {
            *c = Cell::default();
        }
    }
}

pub struct Screen {
    pub(crate) back: Buffer,  // drawing target
    front: Buffer, // last flushed state (what is currently displayed)
    orig_termios: libc::termios,
    truecolor: bool,
    restored: bool,
}

impl Screen {
    pub fn new() -> io::Result<Screen> {
        let stdin = STDIN_FILENO;
        if unsafe { isatty(stdin) } != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "stdin is not a TTY",
            ));
        }

        let mut orig: libc::termios = unsafe { mem::zeroed() };
        if unsafe { tcgetattr(stdin, &mut orig) } != 0 {
            return Err(io::Error::last_os_error());
        }

        // Raw mode: no echo, no canonical line buffering, 8-bit clean.
        let mut raw = orig;
        raw.c_iflag = 0;
        raw.c_lflag = 0;
        raw.c_cflag = (raw.c_cflag & !libc::CSIZE) | libc::CS8;
        raw.c_cc[libc::VMIN] = 0;
        raw.c_cc[libc::VTIME] = 1;

        if unsafe { tcsetattr(stdin, TCSAFLUSH, &raw) } != 0 {
            unsafe { tcsetattr(stdin, TCSAFLUSH, &orig) };
            return Err(io::Error::last_os_error());
        }

        let truecolor = std::env::var("COLORTERM")
            .map(|ct| ct == "truecolor" || ct == "24bit")
            .unwrap_or(false);

        let size = query_size(STDOUT_FILENO)?;

        let screen = Screen {
            back: Buffer::new(size),
            front: Buffer::new_empty(size),
            orig_termios: orig,
            truecolor,
            restored: false,
        };

        // Enable default features
        set_feature(ALT_SCREEN, true)?;
        set_feature(BRACKETED_PASTE, true)?;
        set_feature(MOUSE_BUTTONS, true)?;
        set_feature(MOUSE_DRAG, true)?;
        set_feature(MOUSE_ANY, true)?;
        set_feature(MOUSE_SGR, true)?;
        set_feature(SHOW_CURSOR, false)?;

        Ok(screen)
    }

    /// Put the terminal back the way we found it.
    pub fn restore(&mut self) {
        if self.restored {
            return;
        }
        self.restored = true;

        // Disable features in reverse order
        set_feature(SHOW_CURSOR, true).ok();
        set_feature(MOUSE_SGR, false).ok();
        set_feature(MOUSE_ANY, false).ok();
        set_feature(MOUSE_DRAG, false).ok();
        set_feature(MOUSE_BUTTONS, false).ok();
        set_feature(BRACKETED_PASTE, false).ok();
        set_feature(ALT_SCREEN, false).ok();

        unsafe { tcsetattr(STDIN_FILENO, TCSAFLUSH, &self.orig_termios) };
    }

    pub fn stdin_fd(&self) -> c_int {
        STDIN_FILENO
    }

    /// Query the terminal size and resize both buffers if it changed.
    pub fn refresh(&mut self) -> io::Result<()> {
        let size = query_size(STDOUT_FILENO)?;

        if self.back.size != size {
            self.back.resize(size);
            self.front.resize(size);

            // Always re-render after a resize
            self.front.clear();
            for c in self.front.exclusive_mut() {
                c.ch = 0; // force update
            }
        }
        Ok(())
    }

    pub fn clear(&mut self) {
        self.back.clear();
    }

    /// Draw a chunk of text once at (x, y).
    pub fn draw(&self, x: i32, y: i32, z: i8, text: &str, fg: ThemeColor) {
        let (w, h) = self.back.size;
        if y < 0 || y >= h {
            return;
        }

        let cells = self.back.draw_mut();
        let mut col = x;
        for ch in text.chars() {
            if col >= w {
                break;
            }
            let idx = (y * w + col) as usize;
            if z < cells[idx].z {
                continue;
            }
            cells[idx].ch = ch as u32;
            cells[idx].fg = fg;
            cells[idx].z = z;
            col += 1;
        }
    }

    /// Repeat a chunk across `n` cells starting at (x, y).
    pub fn splat(&self, x: i32, y: i32, z: i8, chunk: &str, n: i32, fg: ThemeColor) {
        if n <= 0 {
            return;
        }
        let stride = chunk.chars().count() as i32;
        if stride == 0 {
            return;
        }
        for rep in 0..n {
            self.draw(x + rep * stride, y, z, chunk, fg);
        }
    }

    /// Fill a row segment with a background color.
    pub fn fill(&self, x: i32, y: i32, z: i8, w: i32, bg: ThemeColor) {
        let (bw, bh) = self.back.size;
        if y < 0 || y >= bh || w <= 0 {
            return;
        }

        let cells = self.back.draw_mut();
        let start = x.max(0);
        let end = (x + w).min(bw);
        if start >= end {
            return;
        }

        let row_start = (y * bw) as usize;
        for col in start..end {
            let idx = row_start + col as usize;
            if z < cells[idx].z {
                continue;
            }
            cells[idx] = Cell {
                bg,
                z,
                ..Cell::default()
            };
        }
    }

    /// Diff back against front, emit ANSI for changed cells, swap buffers.
    pub fn flush(&mut self, theme: &Theme) -> io::Result<()> {
        let (width, height) = self.back.size;
        if width == 0 || height == 0 {
            return Ok(());
        }

        let mut out: Vec<u8> = Vec::new();
        let mut char_buf = [0u8; 4];
        let back_cells = self.back.draw_shared();
        let front_cells = self.front.draw_shared();

        // Track cursor position and active colors to avoid redundant ANSI
        // sequences for consecutive cells sharing the same attributes.
        let mut cursor: (i32, i32) = (-1, -1);
        let mut current: Option<(ThemeColor, ThemeColor)> = None;
        let mut first = true;

        for row in 0..height {
            for col in 0..width {
                let idx = (row * width + col) as usize;
                let back = &back_cells[idx];
                let front = &front_cells[idx];
                if back == front {
                    continue;
                }

                let (r, c) = (row, col);

                // Position cursor only when it moves away from where it is.
                if first || r != cursor.0 || c != cursor.1 {
                    out.extend_from_slice(format!("\x1B[{};{}H", r + 1, c + 1).as_bytes());
                    cursor = (r, c);
                    first = false;
                }

                // Emit color only when fg or bg changes (or on the first cell).
                if first || current != Some((back.fg, back.bg)) {
                    let (fr, fgc, fb) = back.fg.resolve(theme).to_rgb();
                    let (br, bgc, bb) = back.bg.resolve(theme).to_rgb();
                    if self.truecolor {
                        out.extend_from_slice(
                            format!("\x1B[38;2;{fr};{fgc};{fb};48;2;{br};{bgc};{bb}m").as_bytes(),
                        );
                    } else {
                        let f256 = back.fg.resolve(theme).to_256();
                        let b256 = back.bg.resolve(theme).to_256();
                        out.extend_from_slice(format!("\x1B[38;5;{f256};48;5;{b256}m").as_bytes());
                    }
                    current = Some((back.fg, back.bg));
                }

                // Encode the codepoint to UTF-8
                let ch = char::from_u32(back.ch).unwrap_or(' ');
                out.extend_from_slice(ch.encode_utf8(&mut char_buf).as_bytes());

                // Advance: the terminal cursor moves one cell per glyph
                cursor.1 += 1;
            }
        }

        // Swap buffers
        let (b, f) = (self.back.cells.get(), self.front.cells.get());
        unsafe { ptr::swap(b, f) };

        write_all(STDOUT_FILENO, &out)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.restore();
    }
}

/// Write a DEC private mode: `\x1b[?<code>h` (enable) / `\x1b[?<code>l`.
pub fn set_feature(code: u32, enabled: bool) -> io::Result<()> {
    let seq = format!("\x1b[?{code}{}", if enabled { 'h' } else { 'l' });
    write_all(STDOUT_FILENO, seq.as_bytes())
}

fn query_size(fd: c_int) -> io::Result<(i32, i32)> {
    let mut ws: winsize = unsafe { mem::zeroed() };
    if unsafe { ioctl(fd, TIOCGWINSZ as _, &mut ws) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((ws.ws_col as i32, ws.ws_row as i32))
}

fn write_all(fd: c_int, bytes: &[u8]) -> io::Result<()> {
    use libc::write;
    let mut written = 0;
    while written < bytes.len() {
        let n = unsafe {
            write(
                fd,
                bytes[written..].as_ptr() as *const _,
                bytes.len() - written,
            )
        };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        written += n as usize;
    }
    Ok(())
}
