//! Game Optimizer Windows Service.
//!
//! Usage:
//!   game-optimizer-service install    Copy to Program Files, register and start (administrator)
//!   game-optimizer-service uninstall [--force]
//!                                     Stop and remove the service (administrator); refused while
//!                                     unrestored changes remain, unless --force
//!   game-optimizer-service run        Run in this console until Ctrl+C (development)
//!   game-optimizer-service watch [profiles.json]
//!                                     Print process and game detection (development, administrator)
//!   (no arguments)                    Started by the Service Control Manager

mod background;
mod data_dir;
mod ecoqos;
mod games;
mod gpu_pref;
mod install;
mod journal;
mod log;
mod memory;
mod nagle;
mod network;
mod operation;
mod os_check;
mod plan_setting;
mod power;
mod priority;
mod process_target;
mod security;
mod server;
mod service_host;
#[cfg(test)]
mod source_scan;
mod updates;
mod watch;
mod wifi_scan;

use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "\
Game Optimizer service

Usage:
  game-optimizer-service install    Install to Program Files, register and start (run as administrator)
  game-optimizer-service uninstall [--force]
                                    Stop and remove the service (run as administrator). Refused while
                                    changes remain in the recovery journal, unless --force.
  game-optimizer-service run        Run in this console until Ctrl+C (development)
  game-optimizer-service watch [profiles.json]
                                    Print process starts/stops and running games until Ctrl+C
                                    (development; run as administrator)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("install") => install::install(),
        Some("uninstall") => install::uninstall(args.get(1).map(String::as_str) == Some("--force")),
        Some("run") => run_console(),
        Some("watch") => watch::run(args.get(1).map(Path::new)),
        Some("--help" | "-h" | "help") => {
            println!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(format!("unknown command '{other}'\n\n{USAGE}").into()),
        None => service_host::run_dispatcher().map_err(|err| {
            // Started by a person rather than by the SCM.
            format!("{err}\n\nThis program runs as a Windows service.\n\n{USAGE}").into()
        }),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run_console() -> Result<(), Box<dyn std::error::Error>> {
    log::init_console();
    // A separate data folder, so development never touches the installed
    // service's game list.
    let data_dir = data_dir::prepare(&data_dir::console_dir())
        .inspect(|dir| println!("Data folder: {}", dir.display()))
        .inspect_err(|err| eprintln!("No data folder: {err}"))
        .ok();
    let config = server::Config {
        data_dir,
        trace_session: "GameOptimizer-ProcessTrace-Dev",
    };
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    println!(
        "Serving on {} (Ctrl+C to stop)",
        optimizer_core::protocol::PIPE_NAME
    );
    server::run(config, shutdown_rx, async move {
        let _ = tokio::signal::ctrl_c().await;
        let _ = shutdown_tx.send(true);
    })?;
    Ok(())
}
