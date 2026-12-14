//! Widgets: immediate-mode methods on [Builder] that render UI and
//! handle interactivity. Container widgets return an optional [Builder]
//! for the inner scope (`if let Some(p) = ui.panel(...)`); container
//! builders (SelectBuilder, TabBuilder, MenuBuilder) enforce what can go
//! inside.
//!
//! Most widgets keep their state in user-provided pointers; some (text
//! inputs) keep their own (e.g. cursor position) in the context's state
//! pool — hook-like, but way more limited.

use std::borrow::Cow;

use crate::builder::Builder;
use crate::control::Control;
use crate::builder::Border;
use crate::input::Key;
use crate::theme::ThemeColor;
use crate::util::count_lines;

impl<'a> Builder<'a> {
    /// Render an empty spacer of the given height.
    pub fn spacer(&mut self, height: i32) {
        let _ = self.next(-1, height);
    }

    /// Push a single-column layout scope.
    pub fn stack(&mut self, height: i32) -> Option<Builder<'a>> {
        self.grid(&[-1], height)
    }

    /// Push a 1-row, multi-column scope.
    pub fn row(&mut self, widths: &[i32]) -> Option<Builder<'a>> {
        self.push(widths, 1)
    }

    /// Push a multi-column grid layout scope.
    pub fn grid(&mut self, widths: &[i32], height: i32) -> Option<Builder<'a>> {
        self.push(widths, height)
    }

    /// Render a single line of text clipped to the next layout cell's width.
    pub fn text(&mut self, txt: &str) {
        if let Some(f) = self.next(-1, 1) {
            f.draw_text(txt);
        }
    }

    /// Alias of `text`.
    pub fn label(&mut self, txt: &str) {
        self.text(txt);
    }

    /// Render any Display-able value as text.
    pub fn num(&mut self, value: impl std::fmt::Display) {
        self.text(&format!("{value}"));
    }

    /// Render multiple lines of text, wrapping at width. Reserves the
    /// required height from layout (`max_height = -1` means auto).
    pub fn paragraph(&mut self, txt: &str, max_height: i32) {
        let max_w = match self.peek(-1, 1) {
            Some(r) => r.w,
            None => return,
        };
        let n_lines = count_lines(txt, max_w as usize).max(1);
        let h = if max_height == -1 {
            n_lines as i32
        } else {
            (n_lines as i32).min(max_height)
        };
        if let Some(f) = self.next(-1, h) {
            f.draw_text(txt);
        }
    }

    /// Draw an ASCII border around a `stack` and return the inner scope.
    pub fn panel(&mut self, height: i32) -> Option<Builder<'a>> {
        let s = self.stack(height)?;
        s.border(Border::ALL);
        s.pad([1, 1, 1, 1])
    }

    /// Render a titled separator: `─ Title ──────`.
    pub fn header(&mut self, title: &str) {
        if let Some(f) = self.next(-1, 1) {
            f.splat("─");
            f.draw_text(&format!("─ {title} "));
        }
    }

    /// Render a collapsible section. Toggles `open` on Enter/Space.
    pub fn collapsible(&mut self, title: &str, open: &mut bool) -> bool {
        let Some(f) = self.next(-1, 1) else {
            return *open;
        };
        let ctrl = self.control(open);
        if ctrl.pressed() {
            ctrl.toggle();
        }

        let mut f2 = f.with_fg(if ctrl.focused {
            ThemeColor::Primary
        } else {
            f.fg
        });
        f2.text(&format!("{} {}", if *open { "▼" } else { "▶" }, title));

        *open
    }

    /// Render a horizontal separator line.
    pub fn separator(&mut self) {
        if let Some(f) = self.next(-1, 1) {
            f.splat("-");
        }
    }

    /// Render a centered button with a solid background.
    /// Returns true when clicked (Enter/Space).
    pub fn button(&mut self, lbl: &str) -> bool {
        let Some(f) = self.next(-1, 1) else {
            return false;
        };
        let ctrl = self.register();

        f.fill(if ctrl.focused {
            ThemeColor::Primary
        } else {
            ThemeColor::Accent
        });
        f.hcenter(lbl.chars().count() as i32).text(lbl);

        if ctrl.pressed() {
            self.request_render();
            return true;
        }

        false
    }

    /// Render a checkbox. Enter/Space toggles the value.
    pub fn checkbox(&mut self, lbl: &str, checked: &mut bool) {
        let Some(f) = self.next(-1, 1) else {
            return;
        };
        let ctrl = self.control(checked);
        if ctrl.pressed() {
            ctrl.toggle();
        }

        let mut f2 = f.with_fg(if ctrl.focused {
            ThemeColor::Primary
        } else {
            f.fg
        });
        f2.text(&format!("{} {}", if *checked { "[x]" } else { "[ ]" }, lbl));
    }

    /// Render an interactive number input.
    pub fn number_input(&mut self, value: &mut i32, step: i32) {
        let Some(f) = self.next(-1, 1) else {
            return;
        };
        let ctrl = self.control(value);
        ctrl.edit_number();
        ctrl.step_number(-1000, 1000, step);

        let mut f2 = f.with_fg(if ctrl.focused {
            ThemeColor::Primary
        } else {
            f.fg
        });
        f2.text(&format!("{value}"));
    }

    /// Render an editable single-line text field.
    pub fn text_input(&mut self, buf: &mut [u8], len: &mut usize) {
        let Some(f) = self.next(-1, 1) else {
            return;
        };
        let ctrl = self.control(len);
        let cur = self.state(*len);
        ctrl.edit_text(buf, len, cur);

        let mut f2 = f.with_fg(if ctrl.focused {
            ThemeColor::Primary
        } else {
            f.fg
        });

        let w = f2.rect.w as usize;
        let content = str_of(&buf[..*len]);

        // Convert byte cursor to display column count.
        let cur_col = content[..*cur].chars().count();
        // Scroll so the cursor is always visible within the frame width.
        let scroll_cols = if w > 0 && cur_col >= w {
            cur_col - w + 1
        } else {
            0
        };
        // Find byte offset corresponding to scroll_cols display columns.
        let scroll = col_to_byte_offset(&content, scroll_cols);
        f2.text(&content[scroll..]);
        if ctrl.focused {
            f2.sub((cur_col - scroll_cols) as i32, 0, 1, 1).fill(f2.fg);
        }
    }

    /// Render an editable multi-line text field with wrapping.
    pub fn text_area(&mut self, buf: &mut [u8], len: &mut usize, height: i32) {
        let Some(f) = self.next(-1, height) else {
            return;
        };
        let ctrl = self.control(len);
        let cur = self.state(*len);
        ctrl.edit_text_area(buf, len, cur);

        let f2 = f.with_fg(if ctrl.focused {
            ThemeColor::Primary
        } else {
            f.fg
        });
        let content = str_of(&buf[..*len]);
        // Multi-line canvas: draw on the whole canvas, not a claimed row.
        f2.draw_text(&content);

        if ctrl.focused {
            let (col, line) = text_area_cursor_pos(&content[..*cur], f2.rect.w as usize);
            if line < f2.rect.h as usize {
                f2.sub(col as i32, line as i32, 1, 1).fill(f2.fg);
            }
        }
    }

    /// Render a radio-style picker. Up/down moves selection.
    pub fn select(&mut self, n: usize, selected: &mut usize) -> Option<SelectBuilder<'a>> {
        let ctrl = self.control(selected);
        let mut st = self.stack(n as i32)?;
        st.layout.spacing = 0; // TODO: either remove spacing, or make the API easier to use
        ctrl.navigate(Key::Up, Key::Down, n);
        Some(SelectBuilder { ui: st, ctrl })
    }

    /// Render an interactive slider. Left/right keys adjust the value by `step`.
    pub fn slider(&mut self, value: &mut f32, step: f32) {
        let Some(f) = self.next(-1, 1) else {
            return;
        };
        let ctrl = self.control(value);
        ctrl.step_number(0.0, 1.0, step);

        let f2 = f.with_fg(if ctrl.focused {
            ThemeColor::Primary
        } else {
            f.fg
        });
        f2.draw(0, 0, "◄");
        f2.draw(f2.rect.w - 1, 0, "►");

        let track = f2.hcenter(f2.rect.w - 4);
        track.hline(0, 0, track.rect.w);
        track.draw((*value * track.rect.w as f32) as i32, 0, "●");
    }

    /// Render an animated spinner character.
    pub fn spinner(&mut self) {
        if let Some(f) = self.next(-1, 1) {
            f.draw_anim(0, 0, &["|", "/", "-", "\\"], self.frame_count());
        }
    }

    /// Render a progress bar as a background fill, value in 0.0..1.0.
    pub fn progress(&mut self, value: f32) {
        if let Some(f) = self.next(-1, 1) {
            f.hbar(value, ThemeColor::Secondary);
        }
    }

    /// Render a centered overlay with z=100, always on top of other content.
    pub fn overlay(&mut self, width: i32, height: i32) -> Option<Builder<'a>> {
        let rect = self.root().center(width, height).rect;
        let mut o = self.push_with_frame(&[-1], rect)?;
        o.z = 100;
        Some(o)
    }

    /// Render a short message in an always-on-top overlay.
    pub fn flash(&mut self, msg: &str) {
        if let Some(o) = self.overlay(48, 10) {
            o.fill(ThemeColor::Base3);
            o.border(Border::ALL);
            // Multi-line canvas: wrap across all rows, not a claimed one.
            o.sub(1, 1, 46, 8).draw_text(msg);
            o.shadow();
        }
    }

    /// Render a centered modal overlay with border, shadow, and title.
    /// Escape closes it; focus is shifted into the modal's content.
    pub fn modal(&mut self, open: &mut bool, title: &str, w: i32, h: i32) -> Option<Builder<'a>> {
        if self.pending_key() == Some(Key::Escape) {
            *open = false;
            self.set_pending_key(None);
            return None;
        }

        self.focus_to_modal();

        let rect = self.root().center(w, h).rect;
        let m = self.push_with_frame(&[-1], rect)?;
        m.fill(ThemeColor::Base3);
        m.border(Border::ALL);
        m.top(1)
            .hcenter(title.chars().count() as i32)
            .text(title);
        m.shadow();
        m.pad([1, 1, 1, 1])
    }

    /// Render text pinned to the bottom row of the screen, outside the layout.
    pub fn status_bar(&mut self, txt: &str) {
        let f = self.root().bottom(1);
        f.fill(ThemeColor::Accent);
        f.with_fg(ThemeColor::Base3).text(txt);
    }

    /// Begin a menu bar pinned to the bottom of the screen.
    pub fn menu(&mut self, n: u8) -> Option<MenuBuilder<'a>> {
        let mut bar = self.push_eq(n, 1)?;
        bar.rect = self.root().bottom(1).rect;
        bar.fill(ThemeColor::Base3);
        Some(MenuBuilder { ui: bar })
    }

    /// Begin a tab bar. Left/right keys switch tabs.
    pub fn tabs(&mut self, n: usize, selected: &mut usize) -> Option<TabBuilder<'a>> {
        if n == 0 {
            return None;
        }
        let ctrl = self.control(selected);
        let r = self.push_eq(n as u8, 1)?;
        ctrl.navigate(Key::Left, Key::Right, n);
        Some(TabBuilder { ui: r, ctrl })
    }

    /// Render a key-value pair: `label value` with the label dimmed.
    pub fn kv_row(&mut self, lbl: &str, value: &str) {
        let Some(f) = self.next(-1, 1) else {
            return;
        };
        let lw = lbl.chars().count() as i32 + 2;
        f.with_fg(ThemeColor::Accent).left(lw).text(lbl);
        f.at(lw, 0).draw(0, 0, value);
    }

    /// Render a tree view with indentation. `depths` gives the nesting level per item.
    pub fn tree(&mut self, items: &[&str], depths: &[u8], selected: &mut usize) {
        let ctrl = self.control(selected);
        ctrl.navigate(Key::Up, Key::Down, items.len());

        for (i, item) in items.iter().enumerate() {
            let Some(f) = self.next(-1, 1) else {
                return;
            };
            let depth = *depths.get(i).unwrap_or(&0) as i32;
            let indent = depth * 2;

            let f = f.with_fg(if ctrl.focused && *selected == i {
                ThemeColor::Primary
            } else {
                f.fg
            });
            f.at(indent, 0).text(&format!(
                "{} {}",
                if *selected == i { ">" } else { " " },
                item
            ));
        }
    }
}

/// One item of a [Builder::select] picker.
pub struct SelectBuilder<'a> {
    ui: Builder<'a>,
    ctrl: Control<'a, usize>,
}

impl<'a> SelectBuilder<'a> {
    /// Render one selectable item.
    pub fn item(&mut self, lbl: &str) {
        let i = self.ui.index;
        let Some(f) = self.ui.next(-1, 1) else {
            return;
        };

        let mut f = f.with_fg(if self.ctrl.focused && self.ctrl.value() == i {
            ThemeColor::Primary
        } else {
            f.fg
        });
        f.text(&format!(
            "{} {}",
            if self.ctrl.value() == i { "(*" } else { "( " },
            lbl
        ));
    }
}

/// One item of a [Builder::menu] bar.
pub struct MenuBuilder<'a> {
    ui: Builder<'a>,
}

impl<'a> MenuBuilder<'a> {
    /// Render a menu item; returns true when its key was pressed.
    pub fn item(&mut self, key: Key, txt: &str) -> bool {
        let Some(f) = self.ui.next(-1, 1) else {
            return false;
        };
        let key_name = key.name();
        let kw = key_name.chars().count() as i32;
        f.left(kw).fill(ThemeColor::Accent);
        f.with_fg(ThemeColor::Base1).text(&key_name);
        f.at(kw, 0).with_fg(ThemeColor::Secondary).text(txt);

        if self.ui.pending_key() == Some(key) {
            self.ui.request_render();
            return true;
        }

        false
    }
}

/// One item of a [Builder::tabs] bar.
pub struct TabBuilder<'a> {
    ui: Builder<'a>,
    ctrl: Control<'a, usize>,
}

impl<'a> TabBuilder<'a> {
    /// Render one tab.
    pub fn item(&mut self, lbl: &str) {
        let i = self.ui.index;
        let Some(f) = self.ui.next(-1, 1) else {
            return;
        };
        if self.ctrl.value() == i {
            f.fill(if self.ctrl.focused {
                ThemeColor::Primary
            } else {
                ThemeColor::Base2
            });
        }
        f.at(1, 0).text(lbl);
    }
}

// --- helpers ----------------------------------------------------------------

/// Lossy &str view of a UTF-8 byte slice.
fn str_of(bytes: &[u8]) -> Cow<'_, str> {
    std::str::from_utf8(bytes)
        .map(Cow::Borrowed)
        .unwrap_or_else(|_| Cow::Owned(String::new()))
}

/// Count display columns (1 codepoint = 1 column).
fn col_count(s: &str) -> usize {
    s.chars().count()
}

/// Return the byte offset in `s` that corresponds to `cols` display columns.
fn col_to_byte_offset(s: &str, cols: usize) -> usize {
    s.char_indices()
        .nth(cols)
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(s.len())
}

/// (col, line) of the cursor for a wrapped text area.
fn text_area_cursor_pos(s: &str, width: usize) -> (usize, usize) {
    let lines = crate::util::word_wrap(s, width.max(1));
    if lines.is_empty() {
        return (0, 0);
    }
    let mut col = col_count(lines.last().unwrap());
    let line = lines.len() - 1;
    if s.ends_with('\n') {
        col = 0;
    }
    (col, line)
}
