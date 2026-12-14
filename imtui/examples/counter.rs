//! A minimal counter app, described with the `ui!` macro.
//!
//! Run: cargo run --example counter

use imtui::{ui, Context, Event, Key};

fn main() -> std::io::Result<()> {
    let mut cx = Context::new()?;
    let mut counter: i32 = 0;

    loop {
        match cx.tick()? {
            Event::Render(mut ui) => {
                ui! {
                    ui;
                    stack(-1) {
                        label(&format!("Counter: {counter}"));
                        button("Increment") => counter += 1;
                        button("Decrement") => counter -= 1;
                        button("Quit") => break;
                    }
                }
            }
            Event::Key(k) => match k {
                Key::CtrlC | Key::Escape => break,
                k => cx.pending_key = Some(k),
            },
            Event::Idle => {}
        }
    }

    Ok(())
}
