use gtk::{gdk, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use serde_json::Value;
use std::{
    cell::RefCell, collections::HashMap, fs::OpenOptions, path::PathBuf, process::Command, rc::Rc,
    time::Duration,
};

#[derive(Clone)]
struct Hint {
    id: u64,
    output: String,
    title: String,
    label: String,
    is_focused: bool,
}

fn ipc(args: &[&str]) -> Option<Value> {
    let output = Command::new("niri").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    serde_json::from_slice(&output.stdout).ok()
}

fn read_hints() -> Vec<Hint> {
    let windows = ipc(&["msg", "--json", "windows"])
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let workspaces = ipc(&["msg", "--json", "workspaces"])
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let focused_id = windows
        .iter()
        .find(|window| window.get("is_focused").and_then(Value::as_bool) == Some(true))
        .and_then(|window| window.get("id"))
        .and_then(Value::as_u64)
        .or_else(|| {
            workspaces
                .iter()
                .find(|workspace| {
                    workspace.get("is_focused").and_then(Value::as_bool) == Some(true)
                })
                .and_then(|workspace| workspace.get("active_window_id"))
                .and_then(Value::as_u64)
        });
    let outputs = ipc(&["msg", "--json", "outputs"]).unwrap_or(Value::Null);
    let output_x: HashMap<String, i64> = outputs
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, output)| {
            Some((name.clone(), output.get("logical")?.get("x")?.as_i64()?))
        })
        .collect();
    let workspace_info: HashMap<u64, (String, u64)> = workspaces
        .iter()
        .filter_map(|ws| {
            Some((
                ws.get("id")?.as_u64()?,
                (
                    ws.get("output")?.as_str()?.to_owned(),
                    ws.get("idx")?.as_u64()?,
                ),
            ))
        })
        .collect();

    let mut entries: Vec<_> = windows
        .into_iter()
        .filter_map(|w| {
            let id = w.get("id")?.as_u64()?;
            let ws = w.get("workspace_id")?.as_u64()?;
            let (output, workspace_idx) = workspace_info.get(&ws)?.clone();
            let layout = w.get("layout")?;
            let tile = layout
                .get("pos_in_scrolling_layout")
                .and_then(Value::as_array);
            let column = tile
                .and_then(|t| t.first())
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let row = tile
                .and_then(|t| t.get(1))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let title = w
                .get("title")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| w.get("app_id").and_then(Value::as_str))
                .unwrap_or("Window")
                .to_owned();
            let sort_key = (
                *output_x.get(&output).unwrap_or(&i64::MAX),
                workspace_idx,
                column,
                row,
                id,
            );
            Some((
                sort_key,
                Hint {
                    id,
                    output,
                    title: format!("WS {workspace_idx} · {title}"),
                    label: String::new(),
                    is_focused: focused_id == Some(id),
                },
            ))
        })
        .collect();
    entries.sort_by_key(|(key, _)| *key);
    entries
        .into_iter()
        .enumerate()
        .map(|(i, (_, mut hint))| {
            hint.label = (i + 1).to_string();
            hint
        })
        .collect()
}

fn focus_hint(input: &str, hints: &[Hint]) -> bool {
    let Some(hint) = input
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| hints.get(i))
    else {
        return false;
    };
    Command::new("niri")
        .args([
            "msg",
            "action",
            "focus-window",
            "--id",
            &hint.id.to_string(),
        ])
        .status()
        .is_ok_and(|status| status.success())
}

fn main() {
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
    let hints = Rc::new(RefCell::new(read_hints()));
    let opened = Command::new("niri")
        .args(["msg", "action", "open-overview"])
        .status()
        .is_ok_and(|status| status.success());
    if !opened {
        eprintln!("niri-hints: could not open the overview");
        return;
    }
    let app = gtk::Application::builder()
        .application_id("de.pixeledi.niri-hints")
        .flags(gtk::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.connect_activate(move |app| {
        let rows = Rc::new(RefCell::new(Vec::<(u64, gtk::Label)>::new()));
        let live_rows = rows.clone();
        let app_weak = app.downgrade();
        glib::timeout_add_local(Duration::from_millis(200), move || {
            let is_open = ipc(&["msg", "--json", "overview-state"])
                .and_then(|state| state.get("is_open")?.as_bool())
                .unwrap_or(false);
            if is_open {
                // Layer-shell owns keyboard focus, so FocusedWindow may be null.
                // The focused workspace still reports the selected native window.
                let current = ipc(&["msg", "--json", "workspaces"])
                    .and_then(|workspaces| {
                        workspaces.as_array()?.iter()
                            .find(|ws| ws.get("is_focused").and_then(Value::as_bool) == Some(true))?
                            .get("active_window_id")?.as_u64()
                    });
                for (id, row) in live_rows.borrow().iter() {
                    if Some(*id) == current {
                        row.add_css_class("hint-current");
                    } else {
                        row.remove_css_class("hint-current");
                    }
                }
                glib::ControlFlow::Continue
            } else {
                if let Some(app) = app_weak.upgrade() {
                    app.quit();
                }
                glib::ControlFlow::Break
            }
        });
        let Some(display) = gdk::Display::default() else { app.quit(); return; };
        let monitors = display.monitors();
        let selected = Rc::new(RefCell::new(String::new()));
        let pending = Rc::new(RefCell::new(None::<glib::SourceId>));
        let help_labels = Rc::new(RefCell::new(Vec::<gtk::Label>::new()));
        let mut overlays = Vec::new();
        for i in 0..monitors.n_items() {
            let Some(monitor) = monitors.item(i).and_downcast::<gdk::Monitor>() else { continue; };
            let connector = monitor.connector().unwrap_or_default();
            let window = gtk::Window::builder().application(app).decorated(false).build();
            window.add_css_class("transparent-window");
            window.init_layer_shell();
            window.set_namespace(Some("niri-hints"));
            window.set_layer(Layer::Overlay);
            window.set_monitor(Some(&monitor));
            window.set_keyboard_mode(KeyboardMode::Exclusive);
            for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] { window.set_anchor(edge, true); }
            window.set_exclusive_zone(-1);
            window.set_can_focus(true);
            // Keep native Overview pointer navigation available beneath the overlay.
            window.connect_realize(|window| {
                if let Some(surface) = window.surface() {
                    surface.set_input_region(&gtk::cairo::Region::create());
                }
            });

            let fixed = gtk::Fixed::new();
            fixed.set_hexpand(true); fixed.set_vexpand(true);
            let help = gtk::Label::new(Some("Type a number · Esc to cancel"));
            help.add_css_class("hint-help");
            fixed.put(&help, 24.0, 24.0);
            help_labels.borrow_mut().push(help);
            let max_rows = ((monitor.geometry().height() - 90) / 44).max(1) as usize;
            for (list_index, hint) in hints.borrow().iter().filter(|h| h.output == connector).enumerate() {
                let title: String = hint.title.chars().take(32).collect();
                let row = gtk::Label::new(Some(&format!("{}  {}", hint.label, title)));
                row.add_css_class("hint-row");
                if hint.is_focused {
                    row.add_css_class("hint-current");
                }
                row.set_xalign(0.0);
                let x = 24.0 + (list_index / max_rows) as f64 * 370.0;
                let y = 68.0 + (list_index % max_rows) as f64 * 44.0;
                fixed.put(&row, x, y);
                rows.borrow_mut().push((hint.id, row));
            }
            window.set_child(Some(&fixed));
            let key = gtk::EventControllerKey::new();
            let app_weak = app.downgrade();
            let chosen = selected.clone();
            let win_list = hints.clone();
            let timer = pending.clone();
            let labels = help_labels.clone();
            key.connect_key_pressed(move |_, keyval, _, _| {
                if let Some(source) = timer.borrow_mut().take() { source.remove(); }
                match keyval {
                    gdk::Key::Escape => { if let Some(app) = app_weak.upgrade() { app.quit(); } }
                    gdk::Key::Return | gdk::Key::KP_Enter => {
                        if chosen.borrow().is_empty() || focus_hint(&chosen.borrow(), &win_list.borrow()) {
                            if let Some(app) = app_weak.upgrade() { app.quit(); }
                        }
                    }
                    gdk::Key::BackSpace => { chosen.borrow_mut().pop(); }
                    _ => if let Some(c) = keyval.to_unicode() {
                        if c.is_ascii_digit() {
                            chosen.borrow_mut().push(c);
                            let input = chosen.borrow().clone();
                            let list = win_list.borrow();
                            let exact = list.iter().any(|h| h.label == input);
                            let longer = list.iter().any(|h| h.label.starts_with(&input) && h.label.len() > input.len());
                            if exact && !longer {
                                if focus_hint(&input, &list) {
                                    if let Some(app) = app_weak.upgrade() { app.quit(); }
                                }
                            } else if exact {
                                let app_later = app_weak.clone();
                                let hints_later = win_list.clone();
                                let timer_later = timer.clone();
                                let source = glib::timeout_add_local_once(Duration::from_millis(900), move || {
                                    timer_later.borrow_mut().take();
                                    if focus_hint(&input, &hints_later.borrow()) {
                                        if let Some(app) = app_later.upgrade() { app.quit(); }
                                    }
                                });
                                *timer.borrow_mut() = Some(source);
                            } else if !longer {
                                chosen.borrow_mut().clear();
                            }
                        }
                    }
                }
                let display_text = if chosen.borrow().is_empty() {
                    "Type a number · Esc to cancel".to_owned()
                } else {
                    format!("{} · Enter to confirm", chosen.borrow())
                };
                for label in labels.borrow().iter() { label.set_text(&display_text); }
                glib::Propagation::Stop
            });
            window.add_controller(key);
            overlays.push(window);
        }
        let css = gtk::CssProvider::new();
        css.load_from_data(".transparent-window { background-color: transparent; background-image: none; box-shadow: none; } .hint-row { color: #eef2f8; background-color: rgba(16, 42, 86, 0.88); border-radius: 8px; padding: 5px 10px; font-size: 14px; font-weight: normal; } .hint-help { color: #aab4c4; background-color: transparent; font-size: 11px; font-weight: normal; } .hint-current { border: 2px solid #ff4545; padding: 3px 8px; }");
        gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        for window in &overlays { window.present(); }
        if let Some(first) = overlays.first() { first.grab_focus(); }
    });
    app.run();
    let _ = Command::new("niri")
        .args(["msg", "action", "close-overview"])
        .status();
}
