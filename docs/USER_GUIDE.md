# Game Optimizer user guide

Version 0.1.0. For Windows 11 version 24H2 or later (build 26100 or later), x64 only.

Game Optimizer makes temporary changes to Windows while you play, then puts everything back. It never touches the game or its anti-cheat. It never closes, suspends or kills a program, and it never gives anything Realtime priority.

- [Install](#install)
- [Your first session](#your-first-session)
- [What each switch does](#what-each-switch-does)
- [The tray icon](#the-tray-icon)
- [How your settings are put back](#how-your-settings-are-put-back)
- [If something was not put back](#if-something-was-not-put-back)
- [Privacy](#privacy)
- [Known issues](#known-issues)
- [Getting help](#getting-help)

## Install

See [INSTALL.md](INSTALL.md). In short: unzip the package, right-click `Install.ps1`, choose **Run with PowerShell**, and accept the administrator prompt. Install puts a Windows service called Game Optimizer Service in `C:\Program Files\GameOptimizer`, and adds the app to the Start menu.

This is a private beta and the app is not code-signed. When it first starts, SmartScreen may say "Windows protected your PC": choose **More info**, then **Run anyway**. If Smart App Control is on, Windows may block the app entirely; tell the person who sent it to you. Before installing, you can check the zip against the SHA-256 they sent you separately: `Get-FileHash .\GameOptimizer-0.1.0.zip`.

Game Optimizer is proprietary software. Please do not pass the package on.

## Your first session

1. **Add your games.** Open Settings, then **Games**, then **Add game…**, and pick the game's `.exe` file. The list starts empty. A session follows a game from this list.
2. **Pick your switches.** On the home page, open a category and turn switches on or off. They are locked while a session runs.
3. **Select START OPTIMISATION.** If **Game-only internet isolation** is on, you see first which programs will lose the internet. Select **Keep online** next to any you need, then **Start optimisation**.
4. **Play.** The card at the top says **Console Mode Active** and lists what was changed, for example "EcoQoS on 12 background apps".
5. **Stop.** Select **STOP OPTIMISATION**, or just close the game. Your settings are put back 30 seconds after the game closes.

The card says **Console Mode Partly Active** when some changes could not be made. The reason is in the service log; see [Getting help](#getting-help).

## What each switch does

Every change is written to a recovery journal before it is made, so it can be undone.

| Switch | What it does during a session |
|---|---|
| **Game-only internet isolation** | Cuts the internet of every program except your games, their launchers, voice chat, anti-cheat and Windows. Your browser goes offline too. You see the list before Start, and **Restore network** gives every program its internet back at any time during the session. The programs you keep online are remembered under Settings, **Programs kept online**. |
| **Hold Windows & app updates** | Pauses Windows Update the way the Settings app does, and cuts known app updaters off the internet, such as the Edge, Google, Brave, Office and Adobe updaters. Security updates wait too, until Stop. |
| **Throttle idle apps (EcoQoS)** | Puts background programs into Windows' efficiency mode and lowers their priority. Not throttled: your game, the program in front, programs playing sound, launchers, anti-cheat, voice chat, programs started by a game or launcher, and Windows itself. |
| **High Performance power plan** | Switches to the High Performance plan. Only while plugged in: on battery, or if Windows cannot tell, the plan is left as it is. |

Switches marked **Under review, not available** do nothing in this version.

## The tray icon

- **Closing the window** hides it to the notification area. A running session keeps running. The app gives most of its memory back when hidden.
- **Open** in the tray menu shows the window again. So does starting Game Optimizer a second time.
- **Exit** in the tray menu stops a running session, waits for the settings to be put back, then closes the app.
- **Launch on startup**, under Settings, starts the app in the tray when you sign in.
- **About**, in the header, shows the version and the open-source notices, including the Slint toolkit the app is built with.

The session belongs to the service, not the app. If the app is closed in Task Manager, the session goes on and is still put back when it ends.

## How your settings are put back

Your settings are put back when any of these happens:

- You select **STOP OPTIMISATION** or tray **Exit**.
- The game has been closed for 30 seconds.
- Windows shuts down or restarts.
- The service crashes. Windows restarts it after 5 seconds, and it puts back everything in its journal before doing anything else. Network rules end at once, because they live only as long as the service process.

When it is done, the card says, for example, "Settings restored: 23 changes put back."

## If something was not put back

If the card says "N changes could not be put back yet", select **RESTORE SETTINGS** to try again.

If that does not work:

1. **Restart the PC.** The service puts back what is in its journal when it starts, and network rules never survive a restart.
2. **Fix it by hand.** These are the only things a session changes:
   - **Power plan:** Settings, System, Power & battery, or Control Panel, Power Options. Pick the plan you use.
   - **Windows Update pause:** Settings, Windows Update, **Resume updates**.
   - **Program priority and efficiency mode:** they end when the program is closed and started again.
   - **Internet for a program:** rules end when the service stops. In an administrator PowerShell window, run `Restart-Service GameOptimizerSvc`.
3. Collect diagnostics and ask for help, below.

Uninstalling also stops the service, which ends its network rules. See [INSTALL.md](INSTALL.md).

## Privacy

- **Nothing leaves your PC.** Game Optimizer makes no network connections: no telemetry, no crash reports, no update check, no account.
- **What it keeps, and where:**

| What | Where | Who can read it |
|---|---|---|
| Service log: sessions, what was changed, program names, errors. Capped at 1 MB, with one older copy. | `C:\ProgramData\GameOptimizer\logs` | Any user on the PC |
| Game list | `C:\ProgramData\GameOptimizer\profiles.json` | Any user on the PC |
| Recovery journal: settings as they were before a session | `C:\ProgramData\GameOptimizer\journal` | SYSTEM and administrators only |
| App settings: theme, startup, programs kept online | `%APPDATA%\GameOptimizer\ui-settings.json` | You |

- The app reads CPU, GPU, memory and temperature figures for the home page. They are shown, not stored.
- Uninstall keeps your data unless you ask it to remove it; see [INSTALL.md](INSTALL.md).

## Known issues

- **Add your games to the game list.** A game started by a known launcher, such as Steam, Epic or EA, is protected automatically. A game started some other way, for example from a shortcut straight to its file, is protected only while it is in front or playing sound. With **Game-only internet isolation** on, such a game also loses the internet; the list shown before Start names it, and one click keeps it online.
- **Anti-cheat coverage.** Sessions have been run with Apex Legends (Easy Anti-Cheat) and Fortnite (Easy Anti-Cheat and BattlEye). Riot Vanguard, FACEIT, ESEA and other kernel anti-cheats are protected by name, but no session has been run with them. See [COMPATIBILITY.md](COMPATIBILITY.md).
- **Games run as administrator or in another Windows session** are left alone.
- **Measured gains.** The benchmark tools exist (see [BENCHMARK.md](BENCHMARK.md)), but there are no measured game results yet. No speed-up is claimed.
- **Not yet tested:** a restart or shutdown during a session on real hardware, a clean install on a second PC, a desktop PC, and a laptop on battery.
- **Several users on one PC.** Any signed-in user can start or stop a session.

## Getting help

1. Collect diagnostics. In PowerShell, run:

   ```powershell
   & "$env:ProgramFiles\GameOptimizer\Collect-Diagnostics.ps1"
   ```

   It saves `GameOptimizer-diagnostics-<date>.zip` on your desktop. It needs no administrator rights and sends nothing anywhere. It holds the service log, your game list, your app settings, the installed version and a short system report. Read it before you share it: it names programs you run.
2. Note what you did, what you expected and what happened, and the time.
3. Send both through the support channel you got the package from.

To read the log yourself, open `C:\ProgramData\GameOptimizer\logs\service.log` in Notepad. Each line starts with a Unix time stamp. A session starts with a line such as `session 24: preparing`. The changes it made follow, then `session 24: restoring` with the reason, and what was put back.
