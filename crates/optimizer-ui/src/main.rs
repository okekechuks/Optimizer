//! Game Optimizer UI / tray host.
//!
//! Standard-user process. Owns presentation, user preferences and the
//! notification-area icon only. Privileged work belongs to the Windows
//! Service (not yet implemented); until then a preview session backend
//! drives the state machine without changing the system.

#![windows_subsystem = "windows"]

mod session;
mod settings;
mod single_instance;
mod startup;
mod telemetry;
mod theme;
mod tray;
mod window;

use std::cell::RefCell;
use std::error::Error;
use std::rc::Rc;

use slint::{CloseRequestResponse, ComponentHandle};

slint::include_modules!();

fn main() -> Result<(), Box<dyn Error>> {
    // A second launch (e.g. from the Start menu while running in the tray)
    // shows this instance's window and exits instead of creating a
    // duplicate tray icon.
    let Some(mut instance) = single_instance::acquire() else {
        return Ok(());
    };

    let start_minimized = std::env::args()
        .skip(1)
        .any(|arg| arg == startup::MINIMIZED_ARG);

    let ui = MainWindow::new()?;

    // Persisted preferences
    let settings = Rc::new(RefCell::new(settings::load()));
    ui.set_theme_mode(settings.borrow().theme.into());
    ui.set_os_dark_mode(theme::os_prefers_dark());
    ui.set_launch_on_startup(startup::is_enabled());

    // Telemetry: one sample now so the strip is populated on first show.
    let sampler = Rc::new(RefCell::new(telemetry::Sampler::new()));
    ui.set_stats(sampler.borrow_mut().sample());
    ui.on_sample_telemetry({
        let ui = ui.as_weak();
        let sampler = sampler.clone();
        move || {
            if let Some(ui) = ui.upgrade() {
                ui.set_stats(sampler.borrow_mut().sample());
            }
        }
    });

    // Session control
    let session = Rc::new(session::PreviewSession::new(ui.as_weak()));
    ui.on_start_requested({
        let session = session.clone();
        move || session.start()
    });
    ui.on_stop_requested({
        let session = session.clone();
        move || session.stop(None)
    });
    ui.on_exit_requested({
        let session = session.clone();
        move || session.exit()
    });

    // Settings
    ui.on_theme_setting_changed({
        let settings = settings.clone();
        let ui = ui.as_weak();
        move |mode| {
            let mut settings = settings.borrow_mut();
            settings.theme = mode.into();
            // The theme still applies for this run if saving fails, but the
            // user is told it will not persist.
            let message = match settings::save(&settings) {
                Ok(()) => String::new(),
                Err(err) => format!("Could not save the theme, it will reset on restart: {err}"),
            };
            if let Some(ui) = ui.upgrade() {
                ui.set_settings_error(message.into());
            }
        }
    });
    ui.on_startup_setting_changed({
        let ui = ui.as_weak();
        move |enabled| {
            let Some(ui) = ui.upgrade() else { return };
            match startup::set_enabled(enabled) {
                Ok(()) => ui.set_settings_error("".into()),
                Err(err) => {
                    // Reflect the real registration state, not the click.
                    ui.set_launch_on_startup(startup::is_enabled());
                    ui.set_settings_error(
                        format!("Could not update the Windows startup entry: {err}").into(),
                    );
                }
            }
        }
    });

    // Clicking X hides the window; the tray host keeps running because the
    // event loop only ends on slint::quit_event_loop() (tray Exit).
    ui.window().on_close_requested({
        let ui = ui.as_weak();
        move || {
            if let Some(ui) = ui.upgrade() {
                window::mark_hidden(&ui);
            }
            CloseRequestResponse::HideWindow
        }
    });

    let _tray = tray::install(ui.as_weak())?;

    instance.listen_for_show_requests({
        let ui = ui.as_weak();
        move || {
            let _ = ui.upgrade_in_event_loop(|ui| {
                let _ = window::show(&ui);
            });
        }
    });

    if !start_minimized {
        window::show(&ui)?;
    }

    slint::run_event_loop_until_quit()?;
    Ok(())
}
