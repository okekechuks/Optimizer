//! Game Optimizer UI / tray host.
//!
//! Standard-user process. Owns presentation, user preferences and the
//! notification-area icon only. Session state and the game list come from
//! the Windows Service over the named pipe; the UI only sends requests.

#![windows_subsystem = "windows"]

mod file_dialog;
mod foreground;
mod gpu;
mod service_client;
mod settings;
mod single_instance;
mod startup;
mod telemetry;
mod theme;
mod thermal;
mod tray;
mod window;

use std::cell::RefCell;
use std::error::Error;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use optimizer_core::protocol::{Command, GAME_EXIT_GRACE_SECS};
use slint::{CloseRequestResponse, ComponentHandle, ModelRc, SharedString, VecModel};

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

    // Telemetry: one sample now so the strip is populated on first show. It is
    // the baseline of the first rates, which come with the timer's first tick.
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

    // Session control: requests go to the service; state comes back from it.
    let client = Rc::new(service_client::ServiceClient::spawn(ui.as_weak())?);
    foreground::init(client.downgrade());
    show_keep_online(&ui, &settings.borrow().keep_online);
    ui.on_start_requested({
        let client = client.clone();
        let settings = settings.clone();
        let ui = ui.as_weak();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            if ui.get_net_isolate_game() {
                // The user sees what loses the internet before Start (D3).
                ui.set_net_preview(ModelRc::default());
                ui.set_net_preview_more(0);
                ui.set_net_note("".into());
                ui.set_net_preview_loading(true);
                ui.set_net_panel(1);
                client.send(Command::PreviewNetwork {
                    keep_online: settings.borrow().keep_online.clone(),
                });
            } else {
                client.send(start_command(&ui, &settings.borrow()));
            }
        }
    });
    ui.on_start_confirmed({
        let client = client.clone();
        let settings = settings.clone();
        let ui = ui.as_weak();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            client.send(start_command(&ui, &settings.borrow()));
        }
    });
    ui.on_keep_online_requested({
        let client = client.clone();
        let settings = settings.clone();
        let ui = ui.as_weak();
        move |name| {
            let Some(ui) = ui.upgrade() else { return };
            let mut settings = settings.borrow_mut();
            settings.keep(&name);
            ui.set_net_note(save_note(&settings).into());
            show_keep_online(&ui, &settings.keep_online);
            if ui.get_net_panel() == 1 {
                ui.set_net_preview_loading(true);
                client.send(Command::PreviewNetwork {
                    keep_online: settings.keep_online.clone(),
                });
            } else if ui.get_net_blocking() {
                client.send(Command::KeepOnline {
                    executable: name.into(),
                });
            }
        }
    });
    ui.on_remove_keep_online({
        let settings = settings.clone();
        let ui = ui.as_weak();
        move |name| {
            let Some(ui) = ui.upgrade() else { return };
            let mut settings = settings.borrow_mut();
            settings.forget(&name);
            ui.set_settings_error(save_note(&settings).into());
            show_keep_online(&ui, &settings.keep_online);
        }
    });
    ui.on_release_network_requested({
        let client = client.clone();
        move || client.send(Command::ReleaseNetwork)
    });
    ui.on_stop_requested({
        let client = client.clone();
        move || client.send(Command::StopSession)
    });
    ui.on_exit_requested({
        let client = client.clone();
        let ui = ui.as_weak();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            request_exit(&ui, &client);
        }
    });

    ui.set_app_version(env!("CARGO_PKG_VERSION").into());

    // Game list: kept by the service. The UI picks the program and sends
    // only its file name and a display name; the service validates both.
    ui.set_game_exit_grace(GAME_EXIT_GRACE_SECS as i32);
    ui.on_add_game_requested({
        let client = client.clone();
        let ui = ui.as_weak();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            match file_dialog::pick_executable(window::hwnd(&ui)) {
                Ok(Some(path)) => match add_game_command(&path) {
                    Some(command) => {
                        ui.set_games_note("".into());
                        client.send(command);
                    }
                    None => ui.set_games_note("That file cannot be added as a game.".into()),
                },
                Ok(None) => {}
                Err(err) => {
                    ui.set_games_note(format!("Could not open the file picker: {err}").into())
                }
            }
        }
    });
    ui.on_remove_game_requested({
        let client = client.clone();
        move |id| client.send(Command::RemoveGame { id: id.into() })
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

/// Start with the options as they are now: the session runs with them.
fn start_command(ui: &MainWindow, settings: &settings::UiSettings) -> Command {
    let block_network = ui.get_net_isolate_game();
    let hold_updates = ui.get_bg_pause_updates();
    Command::StartSession {
        throttle_background: ui.get_bg_ecoqos_apps(),
        high_performance_power: ui.get_hw_high_perf_power(),
        block_network,
        // The user's list also keeps an updater online (ADR-041).
        keep_online: if block_network || hold_updates {
            settings.keep_online.clone()
        } else {
            Vec::new()
        },
        hold_updates,
    }
}

/// Saves the settings; the text to show if that failed, else nothing.
fn save_note(settings: &settings::UiSettings) -> String {
    match settings::save(settings) {
        Ok(()) => String::new(),
        Err(err) => format!(
            "The keep-online list applies now but could not be saved, so it resets on restart: {err}"
        ),
    }
}

fn show_keep_online(ui: &MainWindow, names: &[String]) {
    let rows: Vec<SharedString> = names.iter().map(|n| n.as_str().into()).collect();
    ui.set_keep_online(ModelRc::new(VecModel::from(rows)));
}

/// The request for a chosen program: its file name, and its file stem as the
/// display name (renaming can come later).
fn add_game_command(path: &Path) -> Option<Command> {
    let executable = path.file_name()?.to_str()?.to_owned();
    let display_name = path.file_stem()?.to_str()?.to_owned();
    Some(Command::AddGame {
        display_name,
        executable,
    })
}

/// Tray Exit: if a session is active, ask the service to restore it and quit
/// once it reports Idle. The service restores on its own even if the UI is
/// gone, so a timeout only ends the UI host; it does not skip restoration.
fn request_exit(ui: &MainWindow, client: &service_client::ServiceClient) {
    let state = ui.get_session_state();
    if !ui.get_service_connected() || state == SessionState::Idle {
        let _ = slint::quit_event_loop();
        return;
    }
    ui.set_exit_pending(true);
    if matches!(state, SessionState::Active | SessionState::Attention) {
        client.send(Command::StopSession);
    }
    slint::Timer::single_shot(Duration::from_secs(8), || {
        let _ = slint::quit_event_loop();
    });
}
