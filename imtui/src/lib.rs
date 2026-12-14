//! # imtui
//!
//! A double-buffered, **immediate-mode** TUI toolkit — a Rust port of the
//! tokamak `tui` module. Instead of managing widgets as persistent objects,
//! you describe the entire UI each frame:
//!
//! ```ignore
//! let mut cx = imtui::Context::new()?;
//! loop {
//!     match cx.tick()? {
//!         imtui::Event::Render(mut ui) => my_app(&mut ui), // describe the frame
//!         imtui::Event::Key(k) => match k {
//!             imtui::Key::CtrlC | imtui::Key::Escape => break,
//!             k => cx.pending_key = Some(k), // let widgets consume it
//!         },
//!         imtui::Event::Idle => {}
//!     }
//! }
//! ```
//!
//! See `examples/counter.rs` for a complete program. Core concepts: a
//! [Builder] per frame with layout scopes (`push`/`stack`/`row`/`grid`/
//! `push_eq`; sizes may be absolute, `-1` fill, or negative N from the
//! edge), widget methods (`ui.button()`, `ui.text()`, ...),
//! `ui.control(&value)` for interactive elements (Tab/Shift+Tab cycles
//! focus), `ui.state(default)` for hook-like persistent state (call order
//! must be stable), and swappable [Theme]s.
//!
//! A [Builder] is only valid for the render callback that produced it; a
//! real TTY is required.

pub mod builder;
pub mod context;
pub mod control;
pub mod input;
mod macros;
pub mod screen;
pub mod theme;
pub mod util;
pub mod widgets;

pub use builder::{Border, Builder, Rect};
pub use context::{Context, Event, N_MAX_COLS, Tick, resolve};
pub use control::Control;
pub use input::Key;
pub use screen::Screen;
pub use theme::{Color, Theme, ThemeColor};
