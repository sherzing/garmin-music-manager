//! The menu bar on macOS. Without an Edit menu the system's keys for cut,
//! copy, paste and select-all do nothing in the page's fields (spec WA7).
//! "Quit" is the app's own item, not the system's, so the app can ask first
//! while a job runs (spec WA5).

use std::sync::{Arc, Mutex};

use muda::accelerator::{Accelerator, CMD_OR_CTRL, Code};
use muda::{
    AboutMetadata, Menu, MenuEvent, MenuEventHandler, MenuItem, PredefinedMenuItem, Submenu,
};
use tao::event_loop::EventLoopProxy;

use crate::{NAME, Outside};

/// Puts the app's menu into the menu bar, for as long as the program runs.
pub(crate) fn install(proxy: &EventLoopProxy<Outside>) {
    let quit = MenuItem::new(
        format!("Quit {NAME}"),
        true,
        Some(Accelerator::new(CMD_OR_CTRL, Code::KeyQ)),
    );
    let about = AboutMetadata {
        name: Some(NAME.to_string()),
        version: Some(crate::version()),
        ..Default::default()
    };

    let app = Submenu::new(NAME, true);
    let edit = Submenu::new("Edit", true);
    let window = Submenu::new("Window", true);
    let menu = Menu::new();
    let built = app
        .append_items(&[
            &PredefinedMenuItem::about(None, Some(about)),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::hide(None),
            &PredefinedMenuItem::hide_others(None),
            &PredefinedMenuItem::show_all(None),
            &PredefinedMenuItem::separator(),
            &quit,
        ])
        .and_then(|()| {
            edit.append_items(&[
                &PredefinedMenuItem::undo(None),
                &PredefinedMenuItem::redo(None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::cut(None),
                &PredefinedMenuItem::copy(None),
                &PredefinedMenuItem::paste(None),
                &PredefinedMenuItem::select_all(None),
            ])
        })
        .and_then(|()| {
            window.append_items(&[
                &PredefinedMenuItem::minimize(None),
                &PredefinedMenuItem::zoom(None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::close_window(None),
            ])
        })
        .and_then(|()| menu.append_items(&[&app, &edit, &window]));
    if let Err(error) = built {
        garmin_music_manager::stderr_line(&format!("wristband: cannot build the menu: {error}"));
        return;
    }
    menu.init_for_nsapp();
    window.set_as_windows_menu_for_nsapp();

    let quit = quit.id().clone();
    let proxy = Mutex::new(proxy.clone());
    let on_pick: MenuEventHandler = Arc::new(move |event: MenuEvent| {
        if event.id == quit {
            let _ = proxy.lock().unwrap().send_event(Outside::QuitAsked);
        }
    });
    MenuEvent::set_event_handler(Some(on_pick));

    // The menu bar shows these for the rest of the program's life.
    std::mem::forget((menu, app, edit, window));
}
