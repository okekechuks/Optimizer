//! Notification-area icon: left-click restores the window; right-click menu
//! has Open and Exit. Exit is the only deliberate way to end the UI host.

use slint::Weak;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::{MainWindow, window};

const ICON_SIZE: u32 = 32;

/// Placeholder icon (green disc) until final artwork is supplied.
fn placeholder_icon() -> Result<Icon, tray_icon::BadIcon> {
    let size = ICON_SIZE as i32;
    let centre = (size as f32 - 1.0) / 2.0;
    let radius = size as f32 / 2.0 - 1.0;
    let mut rgba = Vec::with_capacity((ICON_SIZE * ICON_SIZE * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - centre;
            let dy = y as f32 - centre;
            // Soft 1px edge for anti-aliasing.
            let coverage = (radius - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
            rgba.extend_from_slice(&[16, 185, 129, (coverage * 255.0) as u8]);
        }
    }
    Icon::from_rgba(rgba, ICON_SIZE, ICON_SIZE)
}

/// Create the tray icon and route its events to the UI thread.
/// Keep the returned handle alive for as long as the icon should exist.
pub fn install(ui: Weak<MainWindow>) -> Result<TrayIcon, Box<dyn std::error::Error>> {
    let menu = Menu::new();
    let open_item = MenuItem::new("Open", true, None);
    let exit_item = MenuItem::new("Exit", true, None);
    menu.append_items(&[&open_item, &exit_item])?;

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Game Optimizer")
        .with_icon(placeholder_icon()?)
        .build()?;

    // Left click -> restore window
    let click_ui = ui.clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            let _ = click_ui.upgrade_in_event_loop(|ui| {
                let _ = window::show(&ui);
            });
        }
    }));

    // Menu: Open / Exit
    let open_id = open_item.id().clone();
    let exit_id = exit_item.id().clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
        if event.id == open_id {
            let _ = ui.upgrade_in_event_loop(|ui| {
                let _ = window::show(&ui);
            });
        } else if event.id == exit_id {
            // Restores an active session first (see PreviewSession::exit).
            let _ = ui.upgrade_in_event_loop(|ui| ui.invoke_exit_requested());
        }
    })));

    Ok(tray)
}
