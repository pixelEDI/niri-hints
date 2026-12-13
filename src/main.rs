mod ipc;
mod niri;
mod ui;

use gtk::prelude::*;
use serde_json::json;
use std::{fs::OpenOptions, path::PathBuf, rc::Rc};

fn main() {
    if std::env::args_os()
        .skip(1)
        .any(|arg| arg == "-v" || arg == "--version")
    {
        println!("niri-hints {}\n(c) pixeledi.eu", env!("CARGO_PKG_VERSION"));
        return;
    }

    let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR") else {
        eprintln!("niri-hints: XDG_RUNTIME_DIR is not set");
        return;
    };
    let lock_path = PathBuf::from(runtime_dir).join("niri-hints.lock");
    let Ok(lock_file) = OpenOptions::new().create(true).write(true).open(lock_path) else {
        eprintln!("niri-hints: could not open the lock file");
        return;
    };
    if lock_file.try_lock().is_err() {
        return;
    }
    let hints = match niri::read_hints() {
        Ok(hints) => Rc::new(hints),
        Err(error) => {
            eprintln!("niri-hints: could not read windows: {error}");
            return;
        }
    };
    if let Err(error) = niri::action(json!({"OpenOverview": {}})) {
        eprintln!("niri-hints: could not open the overview: {error}");
        return;
    }
    let app = gtk::Application::builder()
        .application_id("de.pixeledi.niri-hints")
        .flags(gtk::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.connect_activate(move |app| ui::activate(app, hints.clone()));
    app.run();
    if let Err(error) = niri::action(json!({"CloseOverview": {}})) {
        eprintln!("niri-hints: could not close the overview: {error}");
    }
}
