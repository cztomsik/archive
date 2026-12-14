//! The render loop core: [Context], layout scopes, and the persistent
//! state pool.
//!
//! Layout is a row-wrapping grid where any size may be absolute, `-1`
//! (fill remaining), or negative N (N from the edge). Rows auto-grow if a
//! next cell is taller, and the cursor advances by the claimed cell width
//! even if the column is narrower — so layouts you can't describe exactly
//! can often be cheated into shape with some `-1`s. Hats off to microui,
//! where I first saw this.
//!
//! `tick()` drives the cycle clear → render → flush → poll → idle: on
//! [Event::Render] you get a [Builder] to describe the frame; on
//! [Event::Key] you either handle the key globally or store it in
//! `context.pending_key` so widgets can consume it on the next render.

use std::any::TypeId;
use std::io;
use std::marker::PhantomData;

use crate::builder::Builder;
use crate::builder::Rect;
use crate::input::Key;
use crate::screen::Screen;
use crate::theme::Theme;
use crate::theme::ThemeColor;

pub const N_MAX_COLS: usize = 16;

/// Resolve a layout size: absolute (>= 0), fill (-1), or distance from the
/// edge (other negatives).
pub fn resolve(n: i32, rem: i32) -> i32 {
    match n {
        -1 => rem, // fill all
        n if n >= 0 => n, // abs
        _ => rem + n - 1, // N from the right/bottom edge
    }
}

/// The next phase of the render loop.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tick {
    /// A control changed state: drop the pending key and re-render.
    Clear,
    /// Hand the app a Builder to describe the frame.
    Render,
    /// Diff & flush the screen, then poll for input.
    Flush,
    /// Poll for a key.
    Poll,
    /// Nothing to do.
    Idle,
}

pub enum Event<'a> {
    Render(Builder<'a>),
    Key(Key),
    Idle,
}

/// Row-wrapping grid state for one [crate::builder::Builder] scope.
#[derive(Clone, Copy)]
pub struct Layout {
    pub widths: [i32; N_MAX_COLS],
    pub n_widths: u8,
    pub spacing: i32,
    pub cursor: [i32; 2],
    pub line_height: i32,
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            widths: [-1; N_MAX_COLS],
            n_widths: 1,
            spacing: 1,
            cursor: [0, 0],
            line_height: 0,
        }
    }
}

#[derive(Clone, Copy)]
struct StateSlot {
    key: u64,
    tid: TypeId,
    data: [u8; 8],
}

/// Owns the screen, the root layout scope, focus, and the per-frame state pool.
pub struct Context {
    pub(crate) screen: Screen,
    /// The root (full-screen) canvas rect; refreshed by [Context::tick].
    pub(crate) root: Rect,
    pub theme: Theme,
    state: Vec<StateSlot>,
    n_state: usize,
    pub(crate) n_controls: u32,
    pub focus: u32,
    pub pending_key: Option<Key>,
    pub next_tick: Tick,
    pub frame_count: u64,
}

impl Context {
    /// Initialize the raw terminal and both screen buffers.
    pub fn new() -> io::Result<Context> {
        let screen = Screen::new()?;
        Ok(Context {
            screen,
            root: Rect::default(),
            theme: Theme::default(),
            state: Vec::new(),
            n_state: 0,
            n_controls: 0,
            focus: 0,
            pending_key: None,
            next_tick: Tick::Render,
            frame_count: 0,
        })
    }

    pub fn stdin_fd(&self) -> std::ffi::c_int {
        self.screen.stdin_fd()
    }

    /// Advance the render loop by one phase.
    pub fn tick(&mut self) -> io::Result<Event<'_>> {
        loop {
            match self.next_tick {
                Tick::Clear => {
                    self.frame_count = self.frame_count.wrapping_sub(1);
                    self.pending_key = None;
                    self.next_tick = Tick::Render;
                }
                Tick::Render => {
                    self.screen.refresh()?;

                    // Tab/Shift+Tab cycle focus through the last frame's controls
                    if let Some(k) = self.pending_key {
                        match k {
                            Key::Tab => self.focus = (self.focus + 1) % self.n_controls.max(1),
                            Key::ShiftTab => {
                                self.focus = (self.focus + self.n_controls.max(1) - 1)
                                    % self.n_controls.max(1)
                            }
                            _ => {}
                        }
                    }

                    let (w, h) = self.screen.back.size;
                    self.root = Rect { x: 0, y: 0, w, h };
                    self.state.truncate(self.n_state);
                    self.n_state = 0;
                    self.n_controls = 0;
                    self.frame_count += 1;

                    self.screen.clear();
                    self.screen.fill(0, 0, 0, w, ThemeColor::Base1);

                    self.next_tick = Tick::Flush;
                    let ui = Builder {
                        ctx: self as *mut Context,
                        rect: self.root,
                        fg: ThemeColor::Text,
                        z: 0,
                        index: 0,
                        layout: Layout::default(),
                        _marker: PhantomData,
                    };
                    return Ok(Event::Render(ui));
                }
                Tick::Flush => {
                    self.pending_key = None;
                    self.screen.flush(&self.theme)?;
                    self.next_tick = Tick::Poll;
                }
                Tick::Poll => match crate::input::poll_key(self.screen.stdin_fd(), 100)? {
                    Some(k) => {
                        self.next_tick = Tick::Render;
                        return Ok(Event::Key(k));
                    }
                    None => self.next_tick = Tick::Idle,
                },
                Tick::Idle => {
                    self.next_tick = Tick::Poll;
                    return Ok(Event::Idle);
                }
            }
        }
    }

    /// Get a reference to persistent state keyed by (type, call order).
    ///
    /// Like React hooks: the call order must be stable across frames, and
    /// state that is not touched for a frame is released. Values must fit in
    /// 8 bytes.
    pub fn get_state<T: Copy + 'static>(&mut self, default: T) -> &mut T {
        debug_assert!(
            std::mem::size_of::<T>() <= 8 && std::mem::align_of::<T>() <= 8,
            "state values must fit in 8 bytes"
        );
        let tid = TypeId::of::<T>();
        let key = self.n_state as u64;

        // Search for entry with matching type AND hash (or point to the end)
        let mut i = self.n_state;
        while i < self.state.len() && (self.state[i].tid != tid || self.state[i].key != key) {
            i += 1;
        }

        // Swap so that this is in-order next time
        if i != self.n_state {
            self.state.swap(i, self.n_state);
        }

        // If not found (i == len), initialize new entry
        if i == self.state.len() {
            self.state.push(StateSlot {
                key,
                tid,
                data: [0; 8],
            });
            let data: &mut T = unsafe { &mut *(self.state[i].data.as_mut_ptr() as *mut T) };
            *data = default;
        }

        let slot = self.n_state;

        self.n_state += 1;
        // SAFETY: the slot is unique per call (n_state) and typed by (tid, key);
        // debug_assert above guarantees T fits in the 8-byte slot.
        unsafe { &mut *(self.state[slot].data.as_mut_ptr() as *mut T) }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        self.screen.restore();
    }
}
