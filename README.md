# Game Optimizer — Project Documentation

**Documentation version:** 0.1.0  
**Status:** M0 done; M1 implemented (UI, tray, service, IPC, session state); M2 implemented: sessions follow a game from the user's game list (the one in the foreground when several run) and restore 30 s after it closes. M3 done, with accepted limits: a recovery journal records every change before it is made and restores unfinished changes after a crash or restart (network rules need no record: they end with the service). A session can lower the priority of and set EcoQoS on every program the classifier does not protect, except the one in use ("Throttle idle apps", on by default, ADR-032), hold Windows and app updates (on by default, ADR-041; Microsoft Store app updates are not held, and Edge and Microsoft 365 updates that Delivery Optimization downloads are not promised to be stopped), and switch to the High performance power plan while plugged in (off by default). Stop restores these. It also restores programs that inherited the lower priority, within the limits in ADR-033 (shown live on build d6e5b47). M4 step 1 implemented, with open checks: "Game-only internet isolation" (off by default) cuts the internet of the program files that the allowlist does not keep online (ADR-031). A rule of another firewall that overrides the block is reported in source (ADR-048); not yet run against one. M5 implemented, with open checks: CPU, GPU and RAM tiles; the "CPU temp" figure is not proven to be the CPU's own sensor. The Nagle, Wi-Fi power, GPU preference and hard disk switches were re-enabled at the owner's request on 27 December 2026; each was applied and put back live on build 7d18d17 with a stand-in game; no effect on a real game is measured. The throttle, the update hold and the internet block ran live on 25 December with Fortnite in the lobby, on the installed build of commit dcfac37; on 26 December the block ran through a full Fortnite match on build 3e32e2e and about an hour of Apex Legends on build a7c69d6, with no lag or disconnects reported. Later on 25 December build d6e5b47 was installed and run live with no game: after Stop, and after the service was killed with the block on, no network rule of the product was left, and a blocked program got no UDP reply over IPv4. The fixes made after that build were installed at the end of that day (build 3e32e2e) and have not been run live. Current source: 425 tests pass, none fail and 4 hand-run read-only ones are ignored; without administrator rights the elevated network tests and one service test return early. M6 and M7 work is tracked in [`TASK_BACKLOG.md`](TASK_BACKLOG.md).  
**Last updated:** 25 December 2026  
**Working product name:** Game Optimizer (name may change)

This documentation pack is the working source of truth for the Game Optimizer project. It records the product goals, interface requirements, selected technical direction, optimisation policies, safety rules, development workflow, task backlog, and release expectations discussed so far.

## Start here

1. Read [`PROJECT_GUIDELINE.md`](PROJECT_GUIDELINE.md) for the overall product and engineering specification.
2. Read [`docs/UI_SPEC.md`](docs/UI_SPEC.md) for the home page, category navigation, tray behaviour, and settings.
3. Read [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) before creating the Rust workspace or Windows service.
4. Read [`docs/OPTIMIZATION_SAFETY.md`](docs/OPTIMIZATION_SAFETY.md) before implementing any system changes.
5. Use [`TASK_BACKLOG.md`](TASK_BACKLOG.md) as the ordered implementation plan.
6. Use [`docs/TESTING_RELEASE.md`](docs/TESTING_RELEASE.md) for verification and packaging requirements.
7. Check [`docs/DECISIONS.md`](docs/DECISIONS.md) before treating an open design question as settled.
8. Read [`CONTRIBUTING.md`](CONTRIBUTING.md) before writing code, and [`docs/SUPPORT_MATRIX.md`](docs/SUPPORT_MATRIX.md) for supported Windows versions.
9. For users: [`docs/USER_GUIDE.md`](docs/USER_GUIDE.md) and [`docs/INSTALL.md`](docs/INSTALL.md). Before a release: [`docs/RELEASE_SECURITY_REVIEW.md`](docs/RELEASE_SECURITY_REVIEW.md).

## Product in one paragraph

Game Optimizer is a lightweight Windows utility intended to prepare a PC for gaming by reducing avoidable background activity, limiting unnecessary network use during a gaming session, and applying carefully selected power and resource policies. It provides a simple home page with a main optimisation action, category controls, and live CPU/GPU/RAM indicators. Closing the main window hides it in the Windows notification area; only an explicit tray **Exit** command or process termination ends the UI host. A privileged Windows service performs system-level operations and owns the recovery process.

## Current technical direction

- **Core language:** Rust 2024 edition.
- **Windows integration:** `windows` crate / Windows APIs.
- **Interface:** Slint UI (software renderer, no WebView) with a notification-area icon via `tray-icon` (ADR-009).
- **Background engine:** Windows Service.
- **UI-to-service communication:** secured Windows Named Pipes.
- **Game/process awareness:** ETW-based process events with process enumeration and foreground-window context as supporting signals.
- **Network controls:** Windows Filtering Platform (WFP). The network mode is an opt-in allowlist (ADR-031): step 1 blocks, per program file, what nothing keeps online. Strict default-deny (step 2) comes only after more testing.
- **Background scheduling:** selective QoS / EcoQoS and carefully scoped priority changes.
- **Performance measurement:** PresentMon and repeatable before/after benchmarks.
- **No kernel driver, game DLL injection, or Electron-based UI is planned.**

This is the selected engineering direction from the prior design discussion. Individual Windows APIs and crate choices still need prototype validation before they are considered implementation-locked.

## Confirmed versus pending

### Confirmed product requirements

- A home page with a prominent **Start Optimisation** action.
- Side navigation/buttons for individual optimisation categories.
- CPU and GPU temperature/performance indicators and RAM performance/usage indicators.
- The window's **X** action hides the app to the notification area; it does not exit the program.
- The app can be restored from its notification-area icon.
- The app can be fully exited from the notification-area menu or by ending its process in Task Manager.
- Settings contain a theme selector and a checkbox for opening the app on Windows startup.
- The app should remain lightweight and avoid consuming the resources it is meant to free.

### Selected architecture direction

- Rust 2024, Slint interface, Windows Service, Named Pipes, ETW, WFP, QoS/EcoQoS, and PresentMon-based measurement.
- Reversible system changes, a durable recovery journal, and WFP dynamic sessions.
- Conservative defaults; never use Realtime process priority or broad undocumented Windows tweaks.

### Decided on 8 December 2026

- Windows 11 24H2 or later, x64 only (ADR-012, docs/SUPPORT_MATRIX.md).
- Manual start only. Blocklist network mode by default. RAM temperature only from a reliable sensor. Vendor GPU APIs decided by evaluation (ADR-013).
- All nine draft toggles stay. Six of them are reopened for safety review and stay inactive until approved (ADR-011). A tenth, "High Performance power plan (plugged in)", was added on 9 December 2026 (ADR-025).

Note, 25 December 2026: ADR-031 replaced the blocklist mode with an allowlist, off by default. Three of the ten toggles have since been removed and seven remain on screen (ADR-026, ADR-042). That is in the current source, which is not yet installed or seen on screen. Later on 25 December build d6e5b47, which has these changes, was installed and the switches were seen on screen.

### Still open

Updated 25 December 2026. The licence (ADR-014), the service memory and CPU budgets (ADR-044) and the unsigned private beta (ADR-047) are decided.

- Final iconography.
- Whether Store app updates stay a limit of the update hold, or the Delivery Optimization cap, which could at most slow their automatic downloads, is built (GO-039).
- Checks that need the owner or other hardware: shutting down during a session, blocking IPv6 to a remote host (needs a network with IPv6), a real High performance plan switch, the "CPU temp" figure against OMEN Gaming Hub, whether switching to a throttled program feels immediate, and third-party firewalls.
- The app's working set with its window open: 39.9 MB on build d6e5b47, above the 30 MB budget (GO-056, ADR-044).

Do not silently resolve these questions in code. Record an agreed answer in `docs/DECISIONS.md` first.

## Building

Requirements: Windows 10/11 x64, Visual Studio Build Tools (MSVC + Windows SDK) and rustup. The toolchain is pinned in `rust-toolchain.toml`.

```powershell
cargo build --release      # target\release\game-optimizer.exe
cargo test
cargo clippy --all-targets
cargo fmt --all --check
```

This folder syncs with OneDrive. To keep the large `target` folder out of sync, build with `CARGO_TARGET_DIR` set to a folder outside OneDrive, for example `$env:CARGO_TARGET_DIR = "$env:LOCALAPPDATA\cargo-target\booster"`.

Run `game-optimizer.exe --minimized` to start in the tray only, as the startup entry does.

The service:

```powershell
# Development: run in a console as your own user (no admin needed). Debug UI builds connect to it.
target\debug\game-optimizer-service.exe run

# Install as a real Windows service (administrator terminal). Copies the binary to Program Files.
target\release\game-optimizer-service.exe install
target\release\game-optimizer-service.exe uninstall   # refused while the recovery journal lists unrestored changes; --force overrides

# Development: print process starts/stops and running profiled games (administrator terminal).
target\debug\game-optimizer-service.exe watch [profiles.json]
```

Release UI builds only connect to the installed service, not to a console instance (ADR-015).

The installed service keeps the game list (`profiles.json`) and its log in `%ProgramData%\GameOptimizer`. Only SYSTEM and Administrators can write there (ADR-017). The recovery journal lives in its `journal` subfolder, which standard users cannot read (ADR-019). The console instance uses `%LOCALAPPDATA%\GameOptimizer\service-dev` instead. A console instance needs an administrator terminal for game detection; without one, sessions still run, just without game context.

## Repository layout

```text
crates/game-detection/     Process tracking (ETW + snapshot), PID-reuse-safe identity, game profiles
crates/network-engine/     Windows Filtering Platform wrapper that changes and removes only the product's own rules, and reads others' to report a conflict (used by the service for the network block)
crates/optimizer-core/     Shared logic: IPC protocol, framing, session state machine
crates/process-engine/     Protected-process classification: which processes may never be touched, and why
crates/optimizer-service/  Windows Service: pipe server, session owner, recovery journal, the
                           priority, EcoQoS, background, power plan, update pause and network
                           modules, install/uninstall
crates/optimizer-ui/       UI and tray host (Slint)
  ui/app.slint             Main window layout from the approved draft
  src/main.rs              Wiring: settings, telemetry, service client, tray
  src/service_client.rs    Pipe client; shows only service-reported state
  src/file_dialog.rs       Windows file picker for Settings → Add game
  src/foreground.rs        Foreground-window reports to the service during a session
  src/telemetry.rs         The CPU, GPU and RAM tiles
  src/thermal.rs           CPU temperature from a Windows thermal zone
  src/gpu.rs               GPU usage and temperature
  src/tray.rs              Notification-area icon and Open/Exit menu
  src/startup.rs           Per-user Run key (--minimized)
  src/settings.rs          %APPDATA%\GameOptimizer\ui-settings.json (theme, keep-online list)
docs/                      Specification, architecture, safety, decisions
```

## Project workflow

Work in small milestones. For each feature: agree on the behaviour, implement the smallest vertical slice, add tests, verify system restoration, measure idle overhead, and update the relevant documentation. System-changing features must not be merged until failure and rollback paths have been tested.
