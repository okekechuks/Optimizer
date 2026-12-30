# Game Optimizer

I built Game Optimizer, a small Windows app that gets your PC ready for a game and then puts everything back.

Press **Start** and it quiets background programs, holds updates and applies the switches you chose. Press **Stop**, or close your game, and your settings go back to how you had them.

**Version 0.1.0, beta.** For Windows 11 24H2 or later, x64. It isn't code-signed yet, and I've tested it on one PC.

## Download

Get my setup wizard:

[![Click here to download the setup wizard](docs/images/download-button.svg)](https://drive.google.com/file/d/1zd76Q0eMQN8ud4RgZodLYKjUVavAmyd3/view?usp=drive_link)

If you want to check the file, compare its hash with mine:

```powershell
Get-FileHash .\GameOptimizer-0.1.0-Setup.exe
```

SHA-256 of my current wizard: `2c16a31966a76e31b830c0d1b691cd98214b92327f64569d313794c7017a450a`

## Using the app

**Not active**

![The home screen before a session, with the Start button](docs/images/home-idle.png)

**Active**

![The home screen while a session is running, with the Stop button](docs/images/home-active.png)

### The home screen

- **Top left card:** tells you whether a session is on. Its button is **START OPTIMISATION**, then **STOP OPTIMISATION**. If something couldn't be put back, it becomes **RESTORE SETTINGS**.
- **System performance:** live CPU, GPU and RAM readings.
- **Optimisation controls:** three groups of switches. Select a group to open it. The switches are locked while a session runs, and they go back to their defaults when you close the app with **Exit** or restart your PC.

| Group | Switches |
|---|---|
| **Network Optimisation** | Game-only internet isolation, Disable Nagle packet delay, Wi-Fi max performance while plugged in |
| **Background Processes** | Hold Windows & app updates, Throttle idle apps (EcoQoS), Improve input delay |
| **Hardware Optimisation** | High Performance power plan, Force High-Performance GPU, Keep hard disks spinning during play |

While programs are offline, the Network group also shows **Show**, which lists them so you can keep one online, and **Restore network**.

### Other places

- **Settings** (top right): theme, launch on startup, apps that keep their internet, and your games. **Back** takes you home.
- **About** (top right): the version and a short summary.
- **Tray:** closing the window hides the app next to the clock, and your session keeps running. The tray menu has **Open** and **Exit**. Exit stops a running session first.

### Your first session

1. Open **Settings**, then **Games**, then **Add game…**, and pick your game's `.exe`.
2. Go back, open each group and set the switches you want.
3. Select **START OPTIMISATION**, then play.
4. Select **STOP OPTIMISATION**, or just close the game. Your settings return 30 seconds after it closes.

## Features

My rule for this app is that every change can be undone. The service writes each one to a recovery journal before making it, so it can put things back even after a crash or a restart. Network rules need no record, because Windows removes them when the service stops.

| Feature | What it does during a session | How I did it |
|---|---|---|
| **Follows your game** | Ends the session 30 seconds after the game closes. | Windows process events (ETW), process snapshots and the foreground window. |
| **Throttle idle apps** (on by default) | Slows background programs so your game gets the processor first. | Efficiency mode (EcoQoS) and Below Normal priority. |
| **Hold Windows & app updates** (on by default) | Holds Windows and app updates while you play. Microsoft Store updates are not held. | Pauses Windows Update and blocks known app updaters from the internet. |
| **Game-only internet isolation** | Keeps your game, voice chat and security software online and cuts the rest. | Windows Filtering Platform rules for each program file, in a session that ends with the service. |
| **Ignore network isolation** | Lets the apps you pick keep their internet. | A list from your Start menu, or any `.exe`. |
| **Improve input delay** | Frees memory held by background programs. I haven't measured any lower delay. | Asks Windows to trim each program's working set, once. |
| **High Performance power plan** | Asks the processor for full performance while plugged in. | Switches the power plan, or sets the processor's energy preference where there is no such plan. |
| **Disable Nagle packet delay** | Sends small TCP packets without waiting. I haven't proven its effect during a session. | Two registry values on your network adapter. |
| **Wi-Fi max performance** | Turns off Wi-Fi power saving and background network searches. | The power plan's Wi-Fi setting and the Windows Wi-Fi API. |
| **Force High-Performance GPU** | Asks Windows to run your game on the faster graphics chip. | Windows' own graphics preference for that program. |
| **Keep hard disks spinning** | Stops disks sleeping mid-game. | The power plan's disk timeout. |
| **Live readings** | Shows CPU, GPU and RAM use, and temperatures where your PC reports them. | Windows performance counters and sensor interfaces. |

It never closes, suspends or kills your programs, never uses Realtime priority, installs no driver and injects nothing into games. You'll find more detail in my [user guide](docs/USER_GUIDE.md).

## How it compares

### Resource use

| Tool | Memory | Processor |
|---|---|---|
| **Game Optimizer**, app and service | about 13 MB | 0.05 to 0.1% |
| OMEN Gaming Hub, background process only | 75 to 79 MB | 0.75 to 1% |
| OMEN Gaming Hub, window open | 215 MB | 2.9% |
| Alienware Command Center | 270 MB | 0.2% |

- These are private memory and share of the whole processor, as Task Manager shows them.
- I took two one-minute readings for the first two rows on my laptop, an HP Victus 15 with a Ryzen 5 7535HS, with a session running and no game, on 30 December 2026.
- The last two rows are single Task Manager readings. The Alienware one is from a different PC.
- It isn't like for like: OMEN and Alienware also control fans, lighting and performance modes, which my app doesn't.

### Game performance

**I haven't measured any real gain.** I played Fortnite on my laptop, one run with the app off and one with it on:

| Measure | Off | On |
|---|---|---|
| Frames a second | 116.5 | 118.1 |
| 1% low, frames a second | 59.9 | 64.2 |
| PC latency (ms) | 19.0 | 19.5 |
| Ping to the router (ms) | 2 | 2 |

The differences in frames and latency are within normal variation. I haven't compared frame rate or delay with other boosters, so I make no speed claim.

## Install

### With the setup wizard

1. Download `GameOptimizer-0.1.0-Setup.exe` with the button above. Google Drive says it can't scan the file for viruses: choose **Download anyway**.
2. Close your games and run it. Windows may say "Windows protected your PC" because my beta isn't code-signed: choose **More info**, then **Run anyway**. Where Smart App Control is on, Windows may block it completely.
3. Accept the administrator prompt and follow the pages. When it finishes, [my portfolio](https://mycmsportfolio.vercel.app/) opens in your browser.

### From GitHub

If you'd rather build it yourself, you need [Git](https://git-scm.com/), [Rust](https://rustup.rs/) and Visual Studio Build Tools with the C++ workload and a Windows SDK.

```powershell
git clone https://github.com/okekechuks/OverDrive.git
cd OverDrive
powershell -ExecutionPolicy Bypass -File .\tools\installer\Build-Package.ps1
powershell -ExecutionPolicy Bypass -File .\dist\GameOptimizer-0.1.0\Install.ps1
```

The first command builds the programs, and the second installs them after an administrator prompt. To build the setup wizard too, install [Inno Setup 6](https://jrsoftware.org/isinfo.php) and run `tools\installer\Build-Setup.ps1`.

### Remove

In Windows Settings, go to **Apps**, **Installed apps**, **Game Optimizer**, then **Uninstall**. See [INSTALL.md](docs/INSTALL.md).

## What I built it with

| Part | Built with |
|---|---|
| Language | Rust, 2024 edition |
| App window and tray | Slint with its software renderer, and `tray-icon`. No web view. |
| Background work | A Windows service, using `windows-service` |
| App and service talk | A secured named pipe carrying JSON, with Tokio |
| Windows features | The `windows` crate: Filtering Platform, event tracing, power, Wi-Fi, registry |
| Install | PowerShell scripts and an Inno Setup 6 wizard |
| Measurement | PresentMon |
| Checks | `cargo test`, Clippy and GitHub Actions on Windows |

## How it fits together

```mermaid
flowchart LR
    App["App: window and tray<br/>runs as you"] -- named pipe --> Service["Service<br/>runs with system rights"]
    Service --> Journal[("Recovery journal")]
    Service --> Windows["Windows: network rules, priorities,<br/>power, registry, Wi-Fi"]
    Game["Your game"] -. watched by .-> Service
```

The app only asks. The service makes every change and undoes it, so closing the app doesn't end your session.

## Project structure

```text
crates/
  optimizer-ui/        the app: window, tray and live readings
  optimizer-service/   the service: sessions, changes and the recovery journal
  optimizer-core/      the messages and session states both share
  game-detection/      follows games: process events and the game list
  process-engine/      decides which programs must never be touched
  network-engine/      the Windows Filtering Platform wrapper
tools/
  installer/           package, setup wizard, install and uninstall
  benchmark/           before and after game measurements
  release/             licences and bill of materials
  support/             diagnostics collector
docs/                  design, safety rules, decisions and user guide
```

## Developing

```powershell
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --all --check
```

A debug build of the app connects to a service run in a console with `game-optimizer-service.exe run`. A release build connects only to the installed service. If your clone is in a synced folder, set `CARGO_TARGET_DIR` to a folder outside it. Please read [CONTRIBUTING.md](CONTRIBUTING.md) before changing code.

## My notes

[User guide](docs/USER_GUIDE.md) · [Install and remove](docs/INSTALL.md) · [Architecture](docs/ARCHITECTURE.md) · [Safety rules](docs/OPTIMIZATION_SAFETY.md) · [Decisions](docs/DECISIONS.md) · [Supported Windows](docs/SUPPORT_MATRIX.md) · [Compatibility](docs/COMPATIBILITY.md) · [Benchmarking](docs/BENCHMARK.md) · [Backlog](TASK_BACKLOG.md)

## Licence

This is my own project: proprietary, all rights reserved. I built the app with [Slint](https://slint.dev/), used under its Royalty-free licence. Third-party notices are installed with the app.
