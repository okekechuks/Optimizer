# Game Optimizer — Project Documentation

**Documentation version:** 0.1.0  
**Status:** M1 in progress: UI/tray host preview built; no Windows Service yet  
**Last updated:** 7 December 2026  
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

## Product in one paragraph

Game Optimizer is a lightweight Windows utility intended to prepare a PC for gaming by reducing avoidable background activity, limiting unnecessary network use during a gaming session, and applying carefully selected power and resource policies. It provides a simple home page with a main optimisation action, category controls, and live CPU/GPU/RAM indicators. Closing the main window hides it in the Windows notification area; only an explicit tray **Exit** command or process termination ends the UI host. A privileged Windows service performs system-level operations and owns the recovery process.

## Current technical direction

- **Core language:** Rust 2024 edition.
- **Windows integration:** `windows` crate / Windows APIs.
- **Interface:** Slint UI (software renderer, no WebView) with a notification-area icon via `tray-icon` (ADR-009).
- **Background engine:** Windows Service.
- **UI-to-service communication:** secured Windows Named Pipes.
- **Game/process awareness:** ETW-based process events with process enumeration and foreground-window context as supporting signals.
- **Network controls:** Windows Filtering Platform (WFP), beginning with conservative application-specific blocking and adding an explicitly opt-in strict mode only after robust testing.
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

### Still open for explicit product approval

- Minimum supported Windows version (Windows 11-first is a proposal, not a confirmed support promise).
- Which draft optimisation toggles survive the safety policy (ADR-011), plus final iconography.
- Whether game detection only identifies games or can automatically start optimisation. The main button remains the confirmed manual entry point.
- Exact optimisation sub-options exposed to users.
- Whether the first release includes strict allowlist/Console Mode or ships with blocklist mode only.
- Whether optional NVIDIA/AMD vendor telemetry or controls are included in the first release.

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

## Repository layout

```text
crates/optimizer-ui/       UI and tray host (Slint)
  ui/app.slint             Main window layout from the approved draft
  src/main.rs              Wiring: settings, telemetry, session, tray
  src/session.rs           Preview session state machine (no system changes)
  src/telemetry.rs         CPU usage and RAM (real); temperatures and GPU pending
  src/tray.rs              Notification-area icon and Open/Exit menu
  src/startup.rs           Per-user Run key (--minimized)
  src/settings.rs          %APPDATA%\GameOptimizer\ui-settings.json (theme)
docs/                      Specification, architecture, safety, decisions
```

## Project workflow

Work in small milestones. For each feature: agree on the behaviour, implement the smallest vertical slice, add tests, verify system restoration, measure idle overhead, and update the relevant documentation. System-changing features must not be merged until failure and rollback paths have been tested.
