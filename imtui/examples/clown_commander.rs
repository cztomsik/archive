//! A dual-pane file manager, ported from the tokamak `clown-commander`
//! example. Enter opens the selected directory, F5 copies a file to the
//! other pane, F7 mkdir, F8 delete, Tab switches panes, F10 quits.
//!
//! Run: cargo run --example clown_commander

use imtui::{Builder, Context, Event, Key, ThemeColor};
use std::io;
use std::path::{Path, PathBuf};

struct FileEntry {
    name: String,
    dir: bool,
}

struct Panel {
    path: String,
    files: Vec<FileEntry>,
    selected: usize,
}

impl Panel {
    fn refresh(&mut self) -> io::Result<()> {
        self.files.clear();
        self.selected = 0;

        if self.path != "/" {
            self.files.push(FileEntry {
                name: "..".into(),
                dir: true,
            });
        }

        for entry in std::fs::read_dir(&self.path)? {
            let entry = entry?;
            let dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            self.files.push(FileEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                dir,
            });
        }

        // Directories first, then case-insensitive by name
        self.files.sort_by(|a, b| match (a.dir, b.dir) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        });

        Ok(())
    }

    fn current(&self) -> Option<&FileEntry> {
        self.files.get(self.selected)
    }

    fn enter(&mut self, name: &str) -> io::Result<()> {
        let new_path: PathBuf = if name == ".." {
            Path::new(&self.path)
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| PathBuf::from("/"))
        } else {
            Path::new(&self.path).join(name)
        };
        self.path = new_path.to_string_lossy().into_owned();
        self.refresh()
    }

    fn join(&self, name: &str) -> String {
        Path::new(&self.path)
            .join(name)
            .to_string_lossy()
            .into_owned()
    }
}

struct Commander {
    panels: [Panel; 2],
    active: usize,
    mkdir_buf: [u8; 256],
    mkdir_len: usize,
    mkdir_active: bool,
    quit: bool,
}

impl Commander {
    fn init(path: &str) -> io::Result<Commander> {
        let mut panels = [
            Panel {
                path: path.into(),
                files: Vec::new(),
                selected: 0,
            },
            Panel {
                path: path.into(),
                files: Vec::new(),
                selected: 0,
            },
        ];
        panels[0].refresh()?;
        panels[1].refresh()?;
        Ok(Commander {
            panels,
            active: 0,
            mkdir_buf: [0; 256],
            mkdir_len: 0,
            mkdir_active: false,
            quit: false,
        })
    }

    fn active_panel(&mut self) -> &mut Panel {
        &mut self.panels[self.active]
    }

    fn inactive_panel(&mut self) -> &mut Panel {
        &mut self.panels[1 - self.active]
    }
}

// --- UI ---

fn app(ui: &mut Builder<'_>, cmd: &mut Commander) {
    if let Some(mut g) = ui.push_eq(2, -1) {
        file_panel(&mut g, cmd, 0);
        file_panel(&mut g, cmd, 1);
    }

    if cmd.mkdir_active {
        if let Some(mut m) = ui.modal(&mut cmd.mkdir_active, "New directory name", 40, 5) {
            m.text_input(&mut cmd.mkdir_buf, &mut cmd.mkdir_len);
            if let Some(mut r) = m.row(&[10, 10]) {
                if r.button("OK") {
                    confirm_mkdir(cmd);
                    cmd.mkdir_active = false;
                    cmd.mkdir_len = 0;
                }
                if r.button("Cancel") {
                    cmd.mkdir_active = false;
                    cmd.mkdir_len = 0;
                }
            }
        }

        ui.status_bar("New directory name  (Enter: confirm  Esc: cancel)");
    } else if let Some(mut m) = ui.menu(6) {
        if m.item(Key::Enter, "open") {
            open_entry(cmd);
        }
        let _ = m.item(Key::Tab, "switch"); // file lists are controls, so tab just works
        if m.item(Key::F5, "copy") {
            copy_file(cmd);
        }
        if m.item(Key::F7, "mkdir") {
            cmd.mkdir_active = true;
            cmd.mkdir_len = 0;
            cmd.mkdir_buf = [0; 256];
            ui.set_focus(2);
        }
        if m.item(Key::F8, "delete") {
            delete_entry(cmd);
        }
        if m.item(Key::F10, "quit") {
            cmd.quit = true;
        }
    }
}

fn file_panel(ui: &mut Builder<'_>, cmd: &mut Commander, idx: usize) {
    if let Some(mut p) = ui.panel(-1) {
        p.layout.spacing = 0;
        p.label(&cmd.panels[idx].path);
        p.separator();
        file_list(&mut p, cmd, idx, -2);
    }
}

fn file_list(ui: &mut Builder<'_>, cmd: &mut Commander, idx: usize, height: i32) {
    let n_files = cmd.panels[idx].files.len();
    let selected = cmd.panels[idx].selected;
    let mut inner = match ui.stack(height) {
        Some(b) => b,
        None => return,
    };
    inner.layout.spacing = 0;

    let visible = inner.rect.h.max(0) as usize;
    let scroll = if selected >= visible {
        selected - visible + 1
    } else {
        0
    };

    let panel = &mut cmd.panels[idx];
    let ctrl = ui.control(&mut panel.selected);
    ctrl.navigate(Key::Up, Key::Down, n_files);

    // The focused panel becomes the active one
    if ctrl.focused {
        cmd.active = idx;
    }

    let mut i = scroll;
    while i < panel.files.len() && i < scroll + visible {
        let mut f = match inner.next(-1, 1) {
            Some(f) => f,
            None => return,
        };
        let is_sel = i == selected;
        if ctrl.focused && is_sel {
            f.fg = ThemeColor::Primary;
        }
        if is_sel {
            f.fill(ThemeColor::Primary);
        }
        let file = &panel.files[i];
        if file.dir {
            if is_sel {
                f.fg = ThemeColor::Text;
            }
            f.text(&format!("/{}", file.name));
        } else {
            f.fg = if is_sel {
                ThemeColor::Text
            } else {
                ThemeColor::Secondary
            };
            f.text(&file.name);
        }
        i += 1;
    }
}

// --- Operations ---

fn open_entry(cmd: &mut Commander) {
    let panel = cmd.active_panel();
    let file = match panel.current() {
        Some(f) => f,
        None => return,
    };
    if !file.dir {
        return;
    }
    let name = file.name.clone();
    panel.enter(&name).ok();
}

fn copy_file(cmd: &mut Commander) {
    let src = cmd.active_panel();
    let file = match src.current() {
        Some(f) => f,
        None => return,
    };
    if file.dir {
        return;
    }

    let src_path = src.join(&file.name);
    let file_name = file.name.clone();
    let dst_path = cmd.inactive_panel().join(&file_name);

    std::fs::copy(&src_path, &dst_path).ok();
    cmd.inactive_panel().refresh().ok();
}

fn delete_entry(cmd: &mut Commander) {
    let panel = cmd.active_panel();
    let file = match panel.current() {
        Some(f) => f,
        None => return,
    };
    let path = panel.join(&file.name);

    if file.dir {
        std::fs::remove_dir(&path).ok();
    } else {
        std::fs::remove_file(&path).ok();
    }
    panel.refresh().ok();
}

fn confirm_mkdir(cmd: &mut Commander) {
    let name = String::from_utf8_lossy(&cmd.mkdir_buf[..cmd.mkdir_len]).into_owned();
    if name.is_empty() {
        return;
    }
    let panel = cmd.active_panel();
    let path = panel.join(&name);
    std::fs::create_dir(&path).ok();
    panel.refresh().ok();
}

// --- Entry point ---

fn main() -> io::Result<()> {
    let cwd = std::env::current_dir()?;
    let mut cmd = Commander::init(&cwd.to_string_lossy())?;
    let mut cx = Context::new()?;

    while !cmd.quit {
        match cx.tick()? {
            Event::Render(mut ui) => app(&mut ui, &mut cmd),
            Event::Key(k) => match k {
                Key::CtrlC => cmd.quit = true,
                k => cx.pending_key = Some(k),
            },
            Event::Idle => {}
        }
    }

    Ok(())
}
