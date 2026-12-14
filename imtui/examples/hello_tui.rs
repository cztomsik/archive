//! A tour of imtui widgets: panels, tabs, tree, collapsibles, inputs,
//! slider, progress, select, menu bar, and a modal with focus shifting —
//! described declaratively with the `ui!` macro.
//!
//! Run: cargo run --example hello_tui

use imtui::{ui, Builder, Context, Event, Key, Theme, Tick};

fn main() -> std::io::Result<()> {
    let mut cx = Context::new()?;
    let mut state = State::default();

    while !state.quit {
        cx.theme = if state.dark_mode {
            Theme::NORD
        } else {
            Theme::CATPPUCCIN_LATTE
        };

        match cx.tick()? {
            Event::Render(mut ui) => my_app(&mut ui, &mut state),
            Event::Key(k) => match k {
                Key::CtrlC | Key::Escape => break,
                Key::ScrollUp => state.slider_val -= 0.01,
                Key::ScrollDown => state.slider_val += 0.01,
                k => cx.pending_key = Some(k),
            },
            Event::Idle => cx.next_tick = Tick::Render, // animate spinner
        }
    }

    Ok(())
}

#[derive(Clone)]
struct State {
    slider_val: f32,
    number_val: i32,
    text_buf: [u8; 64],
    text_len: usize,
    textarea_buf: [u8; 256],
    textarea_len: usize,
    flags: [bool; 5],
    confirm_reset: bool,
    tab_sel: usize,
    tree_sel: usize,
    dark_mode: bool,
    quit: bool,
}

impl Default for State {
    fn default() -> Self {
        let mut text_buf = [0u8; 64];
        text_buf[..5].copy_from_slice(b"hello");
        let mut textarea_buf = [0u8; 256];
        textarea_buf[..26].copy_from_slice(b"hello\nmulti-line text area");
        State {
            slider_val: 0.123,
            number_val: 123,
            text_buf,
            text_len: 5,
            textarea_buf,
            textarea_len: 26,
            flags: [true; 5],
            confirm_reset: false,
            tab_sel: 0,
            tree_sel: 0,
            dark_mode: true,
            quit: false,
        }
    }
}

const TAB_ITEMS: [&str; 3] = ["Overview", "Settings", "Data"];

fn my_app(ui: &mut Builder<'_>, state: &mut State) {
    ui! {
        ui;
        do appbar(ui, state);
        grid(&[30, -1], -1) {
            do sidebar(&mut ui, state);
            do mainarea(&mut ui, state);
        }
        menu(4) {
            item(Key::F1, "Help") => state.flags[0] = !state.flags[0];
            item(Key::F5, "Reset") => state.confirm_reset = true;
            item(Key::F9, "Dark") => state.dark_mode = !state.dark_mode;
            item(Key::F10, "Quit") => state.quit = true;
        }
        if state.confirm_reset {
            reset_modal(ui, state);
        };
    }
}

fn appbar(ui: &mut Builder<'_>, state: &mut State) {
    ui! {
        ui;
        panel(3) {
            row(&[-30, 30]) {
                label("MyApp");
                tabs(TAB_ITEMS.len(), &mut state.tab_sel) {
                    do for item in TAB_ITEMS { ui.item(item); };
                }
            }
        }
    }
}

fn sidebar(ui: &mut Builder<'_>, state: &mut State) {
    ui! {
        ui;
        panel(-1) {
            header("Navigation");
            tree(
                &["Root", "Child A", "Leaf 1", "Leaf 2", "Child B", "Leaf 3"],
                &[0, 1, 2, 2, 1, 2],
                &mut state.tree_sel,
            );
        }
    }
}

fn mainarea(ui: &mut Builder<'_>, state: &mut State) {
    ui! {
        ui;
        panel(-1) {
            grid(&[-32, -1], -1) {
                stack(-1) {
                    collapsible("Buttons", &mut state.flags[0]) => {
                        button("Show hello") => ui.flash("Hello world!");
                        button("Reset All...") => state.confirm_reset = true;
                    }
                    collapsible("Settings", &mut state.flags[1]) => {
                        checkbox("Notifications", &mut state.flags[2]);
                        checkbox("Dark mode", &mut state.dark_mode);
                    }
                    collapsible("Inputs", &mut state.flags[4]) => {
                        text_input(&mut state.text_buf, &mut state.text_len);
                        text_area(&mut state.textarea_buf, &mut state.textarea_len, 4);
                        number_input(&mut state.number_val, 1);
                        spinner();
                    }
                    separator();
                    row(&[20, 5, -1]) {
                        slider(&mut state.slider_val, 0.05);
                        num(state.slider_val);
                        progress(0.7 * state.slider_val);
                    }
                }
                stack(-1) {
                    header("Details");
                    kv_row("Name: ", "Imtui");
                    kv_row("Version: ", "1.0.0");
                    kv_row("Status: ", "Running");
                    spacer(1);
                    header("Select");
                    select(3, &mut state.tab_sel) {
                        item("Option A");
                        item("Option B");
                        item("Option C");
                    }
                    header("Paragraph");
                    let lorem = "Lorem ipsum dolor sit amet. ".repeat(10);
                    paragraph(&lorem, -1);
                    paragraph(&lorem, 2);
                }
            }
        }
    }
}

fn reset_modal(ui: &mut Builder<'_>, state: &mut State) {
    ui! {
        ui;
        modal(&mut state.confirm_reset, "Confirm", 36, 5) {
            label("Do you want to reset all values?");
            row(&[10, 10]) {
                button("Reset") => {
                    *state = State::default();
                }
                button("Cancel") => state.confirm_reset = false;
            }
        }
    }
}
