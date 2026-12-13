use crate::{
    ipc::EventStream,
    niri::{Hint, OverviewState, focus_hint},
};
use gtk::{gdk, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::{cell::RefCell, rc::Rc, time::Duration};

const HELP_TEXT: &str = "Type a number · Esc to cancel";
const SELECTION_DELAY: Duration = Duration::from_millis(900);

pub fn activate(app: &gtk::Application, hints: Rc<Vec<Hint>>) {
    let rows = Rc::new(RefCell::new(Vec::<(u64, gtk::Label)>::new()));
    let Some(display) = gdk::Display::default() else {
        app.quit();
        return;
    };
    let monitors = display.monitors();
    let selected = Rc::new(RefCell::new(String::new()));
    let pending = Rc::new(RefCell::new(None::<glib::SourceId>));
    let help_labels = Rc::new(RefCell::new(Vec::<gtk::Label>::new()));
    let mut overlays = Vec::new();
    for i in 0..monitors.n_items() {
        let Some(monitor) = monitors.item(i).and_downcast::<gdk::Monitor>() else {
            continue;
        };
        let connector = monitor.connector().unwrap_or_default();
        let window = gtk::Window::builder()
            .application(app)
            .decorated(false)
            .build();
        window.add_css_class("transparent-window");
        window.init_layer_shell();
        window.set_namespace(Some("niri-hints"));
        window.set_layer(Layer::Overlay);
        window.set_monitor(Some(&monitor));
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            window.set_anchor(edge, true);
        }
        window.set_exclusive_zone(-1);
        window.set_can_focus(true);
        // Keep native Overview pointer navigation available beneath the overlay.
        window.connect_realize(|window| {
            if let Some(surface) = window.surface() {
                surface.set_input_region(&gtk::cairo::Region::create());
            }
        });

        let fixed = gtk::Fixed::new();
        fixed.set_hexpand(true);
        fixed.set_vexpand(true);
        let help = gtk::Label::new(Some(HELP_TEXT));
        help.add_css_class("hint-help");
        fixed.put(&help, 24.0, 24.0);
        help_labels.borrow_mut().push(help);
        let max_rows = ((monitor.geometry().height() - 90) / 44).max(1) as usize;
        for (list_index, hint) in hints.iter().filter(|h| h.output == connector).enumerate() {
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
            if let Some(source) = timer.borrow_mut().take() {
                source.remove();
            }
            match keyval {
                gdk::Key::Escape => {
                    if let Some(app) = app_weak.upgrade() {
                        app.quit();
                    }
                }
                gdk::Key::Return | gdk::Key::KP_Enter => {
                    if chosen.borrow().is_empty() || focus_hint(&chosen.borrow(), &win_list) {
                        if let Some(app) = app_weak.upgrade() {
                            app.quit();
                        }
                    }
                }
                gdk::Key::BackSpace => {
                    chosen.borrow_mut().pop();
                }
                _ => {
                    if let Some(c) = keyval.to_unicode() {
                        if c.is_ascii_digit() {
                            chosen.borrow_mut().push(c);
                            let input = chosen.borrow().clone();
                            let list = &win_list;
                            let exact = list.iter().any(|h| h.label == input);
                            let longer = list.iter().any(|h| {
                                h.label.starts_with(&input) && h.label.len() > input.len()
                            });
                            if exact && !longer {
                                if focus_hint(&input, list) {
                                    if let Some(app) = app_weak.upgrade() {
                                        app.quit();
                                    }
                                }
                            } else if exact {
                                let app_later = app_weak.clone();
                                let hints_later = win_list.clone();
                                let timer_later = timer.clone();
                                let source =
                                    glib::timeout_add_local_once(SELECTION_DELAY, move || {
                                        timer_later.borrow_mut().take();
                                        if focus_hint(&input, &hints_later) {
                                            if let Some(app) = app_later.upgrade() {
                                                app.quit();
                                            }
                                        }
                                    });
                                *timer.borrow_mut() = Some(source);
                            } else if !longer {
                                chosen.borrow_mut().clear();
                            }
                        }
                    }
                }
            }
            let display_text = if chosen.borrow().is_empty() {
                HELP_TEXT.to_owned()
            } else {
                format!("{} · Enter to confirm", chosen.borrow())
            };
            for label in labels.borrow().iter() {
                label.set_text(&display_text);
            }
            glib::Propagation::Stop
        });
        window.add_controller(key);
        overlays.push(window);
    }
    if let Err(error) = watch_overview(app, rows) {
        eprintln!("niri-hints: could not watch overview: {error}");
        app.quit();
        return;
    }
    let css = gtk::CssProvider::new();
    css.load_from_data(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(
        &display,
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    for window in &overlays {
        window.present();
    }
    if let Some(first) = overlays.first() {
        first.grab_focus();
    }
}

fn watch_overview(
    app: &gtk::Application,
    rows: Rc<RefCell<Vec<(u64, gtk::Label)>>>,
) -> std::io::Result<()> {
    let mut stream = EventStream::connect()?;
    let mut state = OverviewState::default();
    let app_weak = app.downgrade();
    let source = Rc::new(RefCell::new(None::<glib::SourceId>));
    let live_source = source.clone();
    let id = glib::source::unix_fd_add_local(
        stream.fd(),
        glib::IOCondition::IN | glib::IOCondition::HUP | glib::IOCondition::ERR,
        move |_, _| {
            loop {
                match stream.next_event() {
                    Ok(Some(event)) => {
                        state.update(&event);
                        if state.is_open == Some(false) {
                            break;
                        }
                    }
                    Ok(None) => {
                        let current = state.current_window();
                        for (id, row) in rows.borrow().iter() {
                            if Some(*id) == current {
                                row.add_css_class("hint-current");
                            } else {
                                row.remove_css_class("hint-current");
                            }
                        }
                        return glib::ControlFlow::Continue;
                    }
                    Err(error) => {
                        eprintln!("niri-hints: {error}");
                        break;
                    }
                }
            }
            // The callback removes itself; shutdown must not remove it again.
            live_source.borrow_mut().take();
            if let Some(app) = app_weak.upgrade() {
                app.quit();
            }
            glib::ControlFlow::Break
        },
    );
    *source.borrow_mut() = Some(id);
    app.connect_shutdown(move |_| {
        if let Some(source) = source.borrow_mut().take() {
            source.remove();
        }
    });
    Ok(())
}
