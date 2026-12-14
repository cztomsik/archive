//! The [Builder]: your entry point into a frame.
//!
//! On each [crate::context::Event::Render] you get a [Builder] rooted at
//! the full screen: push layout scopes (`push`, `stack`, `row`, `grid`,
//! `push_eq`), claim cells (`next`/`peek`), register controls
//! (`control`), and call widget methods.
//!
//! A [Builder] is a layout scope: a canvas ([Rect] plus foreground and
//! z-order) plus a cursor for claiming cells inside it, paired with a raw
//! pointer to the
//! [crate::context::Context]. Scopes are values handed back by `push`,
//! `next`, and friends, so they live in caller locals rather than in a
//! context-owned stack. The context pointer is only valid during the
//! render frame that produced the scope — sound because `Context::tick`
//! hands out exactly one root scope per frame and all interior access
//! goes through methods on this type.
//!
//! Widget methods and `next`/`push` *claim* the next cell from the canvas;
//! canvas ops (`draw`, `draw_text`, `fill`, `splat`, `border`, `sub`,
//! `hcenter`, ...) draw or narrow the canvas without claiming a cell —
//! narrowed copies are fresh scopes that claim from the top-left of their
//! own canvas.
//! `with_fg` returns a copy of the scope with a different foreground.
//! `text` and `pad` are deliberately *not* forwarded: `text` is the
//! claiming text widget (draw on the canvas without claiming with
//! `draw_text`) and `pad` is the consuming scope-shrinker.

use std::marker::PhantomData;

use crate::context::{resolve, Context, Layout, N_MAX_COLS, Tick};
use crate::control::Control;
use crate::input::Key;
use crate::screen::Screen;
use crate::theme::ThemeColor;
use crate::util::word_wrap;

/// An absolute rectangle in cells.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    /// Shrink/grow all four sides. `sides = [top, right, bottom, left]`;
    /// positive shrinks, negative grows.
    pub fn pad(self, sides: [i32; 4]) -> Rect {
        Rect {
            x: self.x + sides[3],
            y: self.y + sides[0],
            w: self.w - sides[1] - sides[3],
            h: self.h - sides[0] - sides[2],
        }
    }

    /// True if the rect has no area to draw into.
    pub fn empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
}

/// A layout scope (see module docs). Valid only for the render frame
/// that produced it.
#[derive(Clone, Copy)]
pub struct Builder<'a> {
    pub(crate) ctx: *mut Context,
    pub rect: Rect,
    pub fg: ThemeColor,
    pub z: i8,
    pub index: usize,
    pub layout: Layout,
    pub(crate) _marker: PhantomData<&'a mut Context>,
}

impl Builder<'_> {
    /// A fresh scope with no context pointer yet (stamped by the caller).
    pub(crate) fn new<'a>(
        rect: Rect,
        fg: ThemeColor,
        z: i8,
        widths: &[i32],
        spacing: i32,
    ) -> Builder<'a> {
        let n = widths.len().min(N_MAX_COLS);
        let mut ws = [-1; N_MAX_COLS];
        ws[..n].copy_from_slice(&widths[..n]);
        Builder {
            ctx: std::ptr::null_mut(),
            rect,
            fg,
            z,
            index: 0,
            layout: Layout {
                widths: ws,
                n_widths: n as u8,
                spacing,
                ..Layout::default()
            },
            _marker: PhantomData,
        }
    }

    /// Get the resolved rect of the next cell without advancing the cursor.
    pub fn peek(&self, width: i32, height: i32) -> Option<Rect> {
        let n_widths = self.layout.n_widths.max(1) as usize;
        let col = (self.index % n_widths) as i32;
        let wrap = col == 0 && self.index > 0;
        let cx = if wrap { 0 } else { self.layout.cursor[0] };
        let cy = self.layout.cursor[1]
            + if wrap {
                self.layout.line_height + self.layout.spacing
            } else {
                0
            };
        let w = resolve(
            if width == -1 {
                self.layout.widths[col as usize]
            } else {
                width
            },
            self.rect.w - cx,
        );
        let h = resolve(height, self.rect.h - cy);

        if w <= 0 || h <= 0 {
            return None;
        }
        Some(Rect {
            x: self.rect.x + cx,
            y: self.rect.y + cy,
            w,
            h,
        })
    }

    /// Advance the cursor and return the next cell rect.
    pub(crate) fn next_rect(&mut self, width: i32, height: i32) -> Option<Rect> {
        let rect = self.peek(width, height)?;
        self.layout.cursor[0] = rect.x - self.rect.x + rect.w + self.layout.spacing;
        self.layout.cursor[1] = rect.y - self.rect.y;
        // Track the tallest cell of the current row; reset on wrap.
        let base = if self
            .index
            .is_multiple_of(self.layout.n_widths.max(1) as usize)
        {
            0
        } else {
            self.layout.line_height
        };
        self.layout.line_height = base.max(rect.h);
        self.index += 1;
        Some(rect)
    }
}

impl<'a> Builder<'a> {
    // --- Internals ---------------------------------------------------------

    fn ctx_mut(&mut self) -> &mut Context {
        // SAFETY: the scope is the sole owner of the context during a frame.
        unsafe { &mut *self.ctx }
    }

    fn screen_ref(&self) -> &'a Screen {
        // SAFETY: the context (and its screen) is alive for 'a.
        unsafe { &(*self.ctx).screen }
    }

    /// Stamp the context pointer onto a fresh scope.
    /// The child inherits this scope's foreground and z-order.
    fn child(self, rect: Rect, widths: &[i32]) -> Builder<'a> {
        let mut c = Builder::new(rect, self.fg, self.z, widths, self.layout.spacing);
        c.ctx = self.ctx;
        c
    }

    // --- Scope views ---------------------------------------------------------

    /// The root (full-screen) scope — draw-only, claims no cell.
    pub fn root(&self) -> Builder<'a> {
        // SAFETY: shared read; the context is alive for 'a.
        let rect = unsafe { (*self.ctx).root };
        let mut b = Builder::new(rect, ThemeColor::Text, 0, &[-1], 0);
        b.ctx = self.ctx;
        b
    }

    /// A copy of this scope with the foreground color replaced.
    pub fn with_fg(self, fg: ThemeColor) -> Builder<'a> {
        let mut c = self;
        c.fg = fg;
        c
    }

    // --- Layout ------------------------------------------------------------

    /// Claim the next cell (filling the width) and push a child scope.
    ///
    /// The child's canvas is the claimed cell itself — as wide as the
    /// whole row — so drawing and claiming can still span across the
    /// columns, not just inside them.
    pub fn push(&mut self, widths: &[i32], height: i32) -> Option<Builder<'a>> {
        let rect = self.next_rect(-1, height)?;
        Some(self.child(rect, widths))
    }

    /// Push a child scope at `rect`, without claiming a cell.
    /// The child inherits this scope's foreground and z-order.
    pub fn push_with_frame(&mut self, widths: &[i32], rect: Rect) -> Option<Builder<'a>> {
        Some(self.child(rect, widths))
    }

    /// Like `push`, but for `n` equal-sized columns tiling the claimed cell.
    pub fn push_eq(&mut self, n: u8, height: i32) -> Option<Builder<'a>> {
        if n == 0 {
            return None;
        }
        let mut new = self.push(&[], height)?;
        let w = new.rect.w;
        let each = w / n as i32;
        new.layout.n_widths = n;
        for (i, cw) in new.layout.widths.iter_mut().take(n as usize).enumerate() {
            // Last column absorbs the remainder so the columns tile exactly.
            *cw = if i + 1 == n as usize { w - each * i as i32 } else { each };
        }
        Some(new)
    }

    /// Advance the cursor and return the next cell as a new scope.
    ///
    /// Unlike [Builder::push], the child's canvas is *exactly* the claimed
    /// cell, and its layout starts as a single fill column — so you can
    /// keep claiming, call widgets, or draw inside the cut-out piece.
    pub fn next(&mut self, width: i32, height: i32) -> Option<Builder<'a>> {
        let rect = self.next_rect(width, height)?;
        Some(self.child(rect, &[-1]))
    }

    /// Shrink the scope on all sides and continue with the returned scope.
    /// `sides = [top, right, bottom, left]`. Consumes the current scope —
    /// keep using the returned one for further cells. Returns `None` if
    /// the frame became empty.
    pub fn pad(self, sides: [i32; 4]) -> Option<Builder<'a>> {
        let mut c = self;
        c.rect = c.rect.pad(sides);
        if c.rect.empty() {
            None
        } else {
            Some(c)
        }
    }

    // --- State & controls --------------------------------------------------

    /// Persistent per-widget state, keyed by (type, call order) — like a
    /// React hook: the call order must be stable across frames.
    pub fn state<T: Copy + 'static>(&mut self, default: T) -> &mut T {
        self.ctx_mut().get_state(default)
    }

    /// Register an interactive control bound to `value`.
    ///
    /// Focus and the pending key are snapshotted now; writes via the control
    /// go back through `value`.
    pub fn control<T: Copy>(&mut self, value: &mut T) -> Control<'a, T> {
        let raw = self.ctx;
        let ctx = self.ctx_mut();
        let id = ctx.n_controls;
        let focused = ctx.focus == id;
        ctx.n_controls += 1;
        let pending_key = if focused { ctx.pending_key } else { None };
        Control::new(raw, value as *mut T, focused, pending_key)
    }

    /// Register a control with no value (used by widgets like `button`).
    pub(crate) fn register(&mut self) -> Control<'a, ()> {
        let raw = self.ctx;
        let ctx = self.ctx_mut();
        let id = ctx.n_controls;
        let focused = ctx.focus == id;
        ctx.n_controls += 1;
        let pending_key = if focused { ctx.pending_key } else { None };
        Control::new(raw, std::ptr::null_mut(), focused, pending_key)
    }

    pub fn set_focus(&mut self, focus: u32) {
        self.ctx_mut().focus = focus;
    }

    pub fn pending_key(&self) -> Option<Key> {
        unsafe { (*self.ctx).pending_key }
    }

    pub fn set_pending_key(&mut self, key: Option<Key>) {
        self.ctx_mut().pending_key = key;
    }

    pub fn frame_count(&self) -> u64 {
        unsafe { (*self.ctx).frame_count }
    }

    /// Request a re-render (equivalent to setting `next_tick = Tick::Clear`).
    pub fn request_render(&mut self) {
        self.ctx_mut().next_tick = Tick::Clear;
    }

    /// Shift focus to the next control to be registered (used by modals).
    pub(crate) fn focus_to_modal(&mut self) {
        let ctx = self.ctx_mut();
        if ctx.focus < ctx.n_controls {
            ctx.focus = ctx.focus.max(ctx.n_controls);
            ctx.pending_key = None; // prevent instant interactivity
        }
    }

    // --- Canvas ops: draw on / narrow the canvas, no cell claim -------------

    /// Draw a chunk once at (x, y) within the canvas.
    pub fn draw(&self, x: i32, y: i32, chunk: &str) {
        let r = self.rect;
        self.screen_ref()
            .draw(r.x + x, r.y + y, self.z, chunk, self.fg);
    }

    /// Draw one frame of an animation at (x, y), cycling by `tick`.
    pub fn draw_anim(&self, x: i32, y: i32, frames: &[&str], tick: u64) {
        self.draw(x, y, frames[(tick % frames.len() as u64) as usize])
    }

    /// Draw text at the canvas origin, wrapping at the canvas width.
    /// Honors '\n' and clips to the canvas height. No cell claim.
    pub fn draw_text(&self, txt: &str) {
        let r = self.rect;
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        let lines = word_wrap(txt, r.w as usize);
        for (row, line) in lines.iter().enumerate().take(r.h as usize) {
            self.screen_ref()
                .draw(r.x, r.y + row as i32, self.z, line, self.fg);
        }
    }

    /// Fill the entire canvas background.
    pub fn fill(&self, bg: ThemeColor) {
        for row in 0..self.rect.h {
            self.screen_ref().fill(
                self.rect.x,
                self.rect.y + row,
                self.z,
                self.rect.w,
                bg,
            );
        }
    }

    /// Fill the entire canvas by repeating a chunk per cell (fg only).
    pub fn splat(&self, chunk: &str) {
        for row in 0..self.rect.h {
            self.screen_ref().splat(
                self.rect.x,
                self.rect.y + row,
                self.z,
                chunk,
                self.rect.w,
                self.fg,
            );
        }
    }

    /// Draw a horizontal line of `─` characters.
    pub fn hline(&self, x: i32, y: i32, len: i32) {
        for col in 0..len {
            self.draw(x + col, y, "─");
        }
    }

    /// Draw a vertical line of `│` characters.
    pub fn vline(&self, x: i32, y: i32, len: i32) {
        for row in 0..len {
            self.draw(x, y + row, "│");
        }
    }

    /// Draw a box border made of the given parts.
    pub fn border(&self, bord: Border) {
        let p = bord.parts;
        let w = self.rect.w;
        let h = self.rect.h;

        // Draw corners (nw, ne, se, sw)
        if !p[0].is_empty() {
            self.draw(0, 0, p[0]);
        }
        if !p[2].is_empty() {
            self.draw(w - 1, 0, p[2]);
        }
        if !p[4].is_empty() {
            self.draw(w - 1, h - 1, p[4]);
        }
        if !p[6].is_empty() {
            self.draw(0, h - 1, p[6]);
        }

        // Draw middle parts for top/bottom
        if !p[1].is_empty() {
            self.hline(1, 0, w - 2);
        }
        if !p[5].is_empty() {
            self.hline(1, h - 1, w - 2);
        }

        // And also for right/left
        if !p[3].is_empty() {
            self.vline(w - 1, 1, h - 2);
        }
        if !p[7].is_empty() {
            self.vline(0, 1, h - 2);
        }
    }

    /// Draw a drop shadow (1-cell offset, bottom and right).
    pub fn shadow(&self) {
        let r = self.rect;
        let screen = self.screen_ref();
        let z = self.z;
        screen.fill(r.x + 1, r.y + r.h, z, r.w, ThemeColor::Base1);
        for row in 0..r.h {
            screen.fill(r.x + r.w, r.y + 1 + row, z, 1, ThemeColor::Base1);
        }
    }

    /// Fill the left `v` fraction of the canvas (0.0..1.0).
    pub fn hbar(&self, v: f32, bg: ThemeColor) {
        let r = self.rect;
        let filled = (r.w as f32 * v.clamp(0.0, 1.0)) as i32;
        let screen = self.screen_ref();
        let z = self.z;
        for row in 0..r.h {
            screen.fill(r.x, r.y + row, z, filled, bg);
        }
    }

    /// Fill the bottom `v` fraction of the canvas (0.0..1.0).
    pub fn vbar(&self, v: f32, bg: ThemeColor) {
        let r = self.rect;
        let filled = (r.h as f32 * v.clamp(0.0, 1.0)) as i32;
        let screen = self.screen_ref();
        let z = self.z;
        for row in (r.h - filled)..r.h {
            screen.fill(r.x, r.y + row, z, r.w, bg);
        }
    }

    /// A narrowed copy of this scope: a fresh canvas (`rect`) whose
    /// claiming starts at its top-left; `spacing` is inherited.
    fn narrow(self, rect: Rect) -> Builder<'a> {
        self.child(rect, &[-1])
    }

    /// Sub-canvas at relative (x, y) with given size, clamped to the canvas.
    pub fn sub(&self, x: i32, y: i32, w: i32, h: i32) -> Builder<'a> {
        let r = self.rect;
        self.narrow(Rect {
            x: r.x + x,
            y: r.y + y,
            w: w.min(r.w - x),
            h: h.min(r.h - y),
        })
    }

    /// Sub-canvas at relative (x, y) with the same size.
    pub fn at(&self, x: i32, y: i32) -> Builder<'a> {
        self.sub(x, y, self.rect.w, self.rect.h)
    }

    /// A scope shifted by (x, y) without clamping.
    pub fn offset(&self, x: i32, y: i32) -> Builder<'a> {
        let r = self.rect;
        self.narrow(Rect {
            x: r.x + x,
            y: r.y + y,
            ..r
        })
    }

    /// Narrow to width `w`, anchored to the left edge.
    pub fn left(&self, w: i32) -> Builder<'a> {
        self.sub(0, 0, w, self.rect.h)
    }

    /// Narrow to width `w`, anchored to the right edge.
    pub fn right(&self, w: i32) -> Builder<'a> {
        self.sub(self.rect.w - w, 0, w, self.rect.h)
    }

    /// Narrow to height `h`, anchored to the top edge.
    pub fn top(&self, h: i32) -> Builder<'a> {
        self.sub(0, 0, self.rect.w, h)
    }

    /// Narrow to height `h`, anchored to the bottom edge.
    pub fn bottom(&self, h: i32) -> Builder<'a> {
        self.sub(0, self.rect.h - h, self.rect.w, h)
    }

    /// Narrow to width `w`, centered horizontally.
    pub fn hcenter(&self, w: i32) -> Builder<'a> {
        self.sub((self.rect.w - w) / 2, 0, w, self.rect.h)
    }

    /// Narrow to height `h`, centered vertically.
    pub fn vcenter(&self, h: i32) -> Builder<'a> {
        self.sub(0, (self.rect.h - h) / 2, self.rect.w, h)
    }

    /// Narrow to `w`x`h`, centered on both axes.
    pub fn center(&self, w: i32, h: i32) -> Builder<'a> {
        self.sub(
            (self.rect.w - w) / 2,
            (self.rect.h - h) / 2,
            w,
            h,
        )
    }

}

/// Box-drawing parts, in order:
/// north-west, north, north-east, east, south-east, south, south-west, west.
#[derive(Clone, Copy)]
pub struct Border {
    pub parts: [&'static str; 8],
}

impl Border {
    #[allow(clippy::too_many_arguments)] // a box has exactly 8 parts
    pub const fn nesw(
        nw: &'static str,
        n: &'static str,
        ne: &'static str,
        e: &'static str,
        se: &'static str,
        s: &'static str,
        sw: &'static str,
        w: &'static str,
    ) -> Border {
        Border {
            parts: [nw, n, ne, e, se, s, sw, w],
        }
    }

    pub const ALL: Border = Border::nesw("┌", "─", "┐", "│", "┘", "─", "└", "│");
    pub const TOP: Border = Border::nesw("─", "─", "─", "", "", "", "", "");
    pub const RIGHT: Border = Border::nesw("", "", "│", "│", "│", "", "", "");
    pub const BOTTOM: Border = Border::nesw("", "", "", "", "─", "─", "─", "");
    pub const LEFT: Border = Border::nesw("│", "", "", "", "", "", "│", "│");
}
