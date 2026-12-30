# Game Optimizer user guide

Version 0.1.0. For Windows 11 version 24H2 or later (build 26100 or later), x64 only.

Game Optimizer makes temporary changes to Windows while you play, then puts everything back. It is built to leave your games and their anti-cheat alone (see [Known issues](#known-issues) for games it does not recognise). It never closes, suspends or kills a program, and it never gives anything Realtime priority.

- [Install](#install)
- [Your first session](#your-first-session)
- [What each switch does](#what-each-switch-does)
- [The figures on the home page](#the-figures-on-the-home-page)
- [The tray icon](#the-tray-icon)
- [How your settings are put back](#how-your-settings-are-put-back)
- [If something was not put back](#if-something-was-not-put-back)
- [Privacy](#privacy)
- [Known issues](#known-issues)
- [Getting help](#getting-help)

## Install

See [INSTALL.md](INSTALL.md). In short: run `GameOptimizer-0.1.0-Setup.exe` and accept the administrator prompt. Or unzip the package, right-click `Install.ps1` and choose **Run with PowerShell**. Install puts a Windows service called Game Optimizer Service in `C:\Program Files\GameOptimizer`, and adds the app to the Start menu.

This is a beta and it is not code-signed. SmartScreen may say "Windows protected your PC": choose **More info**, then **Run anyway**. If Smart App Control is on, Windows may block it entirely. Before installing, you can check the file against the SHA-256 in the [README](../README.md): `Get-FileHash .\GameOptimizer-0.1.0-Setup.exe`.

Game Optimizer is proprietary software, all rights reserved.

## Your first session

1. **Add your games.** Open Settings, then **Games**, then **Add game…**, and pick the game's `.exe` file. The list starts empty. A session follows a game from this list.
2. **Pick your switches.** On the home page, open a category and turn switches on or off. They are locked while a session runs. The app does not remember them after it is closed.
3. **Select START OPTIMISATION.** If **Game-only internet isolation** is on, your other programs lose the internet as the session starts. To let an app keep it, add it first under Settings, [Ignore network isolation](#apps-that-keep-their-internet).
4. **Play.** The card at the top says **Console Mode Active**. It lists nothing more unless something failed. The service log records each change.
5. **Stop.** Select **STOP OPTIMISATION**, or just close the game. Your settings are put back 30 seconds after the game closes.

The card says **Console Mode Partly Active** when some changes could not be made, and says which. The details are in the service log; see [Getting help](#getting-help).

## What each switch does

Every change is written to a recovery journal before it is made, so it can be undone.

| Switch | What it does during a session |
|---|---|
| **Game-only internet isolation** | Cuts the internet of your other programs, your browser among them, and of app updaters. These keep it: your games, their launchers and what those start (but not a browser or Wallpaper Engine that a launcher starts), Discord, TeamSpeak and Mumble, anti-cheat, security software, the VPN clients and driver tools the app knows, installers, crash reporters and Windows. A known app updater's file name is cut even if it belongs to one of these, unless you add that name under Settings, **Ignore network isolation**. During a session, **Show** lists the programs that are offline, each with **Keep online**, and **Restore network** gives every program its internet back. |
| **Hold Windows & app updates** | Pauses Windows Update the way the Settings app does, and cuts known app updaters off the internet, such as the Edge, Google, Brave, Office and Adobe updaters. Security updates wait too, until Stop. Updates of Microsoft Store apps are not held. Edge and Microsoft 365 updates can also be downloaded by Windows' Delivery Optimization service, which the app does not block, so it does not promise to stop those. This comes from research and has not been observed. |
| **Throttle idle apps (EcoQoS)** | Puts background programs into Windows' efficiency mode and lowers their priority. Not throttled: your game, the program in front, programs with a sound session open, playing or not (such as a voice call), launchers, anti-cheat, security software, the VPN clients and driver tools the app knows, programs started by a game or launcher (but not a browser or Wallpaper Engine that a launcher starts), and Windows itself. |
| **Improve input delay** | Off by default. Frees memory for your game: each background program the app may throttle has its memory handed back to Windows once, and gets it back when it next needs it. It reaches the same programs as **Throttle idle apps**, and never your game or the program in front. A program you return to may be slow for a moment. Nothing is changed that needs putting back. Whether it lowers input delay is not measured yet. |
| **High Performance power plan** | Switches to the High Performance plan. Where Windows has no such plan, sets the processor's energy preference to full performance instead, unless your Windows power mode already decides it. Only while plugged in: on battery, or if Windows cannot tell, nothing is changed. |

## Apps that keep their internet

Open Settings, then **Add apps…** under **Ignore network isolation**. Tick the apps and select **Add selected**. The list comes from your Start menu, so Microsoft Store apps are not in it. **Other…** takes any `.exe` file.

An app is matched by its file name, such as `brave.exe`. If it downloads or syncs through a second program with another name, that one is still cut until you add it too. **Remove** takes an app off the list, from the next Start.

Four more switches are off until you turn them on. Each change is recorded first and put back at Stop:

| Switch | What it does during a session |
|---|---|
| **Disable Nagle packet delay** | Sets `TcpAckFrequency` and `TCPNoDelay` to 1 on each network adapter with a default gateway. Windows may only read these when the adapter restarts, which the app never does, so the effect during a session is not proven. |
| **Wi-Fi max performance while plugged in** | Sets Wi-Fi power saving to Maximum Performance in your active power plan, only while plugged in. It also stops Windows looking for other Wi-Fi networks and turns on streaming mode while the session runs. That is meant to remove short ping spikes. In one test on one PC it stopped the searches, but the spikes stayed. |
| **Force High-Performance GPU** | Sets Windows' graphics preference for your game to High performance, as Settings, System, Display, Graphics does. A game reads it when it starts, so press Start before opening the game. For a game you have played with this switch on, it is set the moment you press Start. |
| **Keep hard disks spinning during play** | Sets "Turn off hard disk after" to Never in your active power plan. Only while plugged in. |

**If the block ends on its own.** Windows can drop the block's rules during a session, for example when its filtering service restarts. While the session can follow programs, the app checks for this about every 30 seconds. It then turns the card amber and says **The network block ended: Windows no longer holds its rules.** It does not block again by itself. Select **STOP OPTIMISATION**, then start again. The rest of the session goes on, including the Windows Update pause. The app updaters that had been cut off are back online. The app shows the same message if only **Hold Windows & app updates** was on and the rules that cut the updaters off are dropped.

**The app does not explain these limits on screen.** They are in the table above.

**If game detection is unavailable.** A session that cannot follow programs does not block ones that start later, and does not check whether Windows has dropped the block's rules. With **Game-only internet isolation** or **Hold Windows & app updates** on, the card's text also says that no further programs will be cut off, once some have been. The card cuts off text that is too long, so the note may not show; this has not been seen on screen.

## The figures on the home page

- **CPU:** how busy the processor is, and a temperature labelled **CPU temp**. The temperature comes from a thermal zone that Windows reports. It is not proven to be the processor's own sensor, so it may differ from what your PC maker's app shows. A PC without that zone shows **N/A** and **No sensor**.
- **GPU:** usage and temperature. On a laptop with two GPUs, it is the one with the most memory of its own. While that GPU is idle the tile says **Idle** instead of a temperature, so as not to wake it.
- **RAM:** memory in use.

The app stops reading these figures while its window is hidden in the notification area. It stops while the window is minimised too. When you bring the window back, usage may say **Measuring…** for a moment.

## The tray icon

- **Closing the window** hides it to the notification area. A running session keeps running. The app gives most of its memory back when hidden.
- **Open** in the tray menu shows the window again. So does starting Game Optimizer a second time.
- **Exit** in the tray menu stops a running session, waits for the settings to be put back, then closes the app.
- **Launch on startup**, under Settings, starts the app in the tray when you sign in.
- **About**, in the header, shows the version, a short summary of what the app does and its engine, and the Slint toolkit the app is built with. The open-source licences are in `THIRD_PARTY_NOTICES.txt` in the install folder.

The session belongs to the service, not the app. If the app is closed in Task Manager, the session goes on and is still put back when it ends.

## How your settings are put back

Your settings are put back when any of these happens:

- You select **STOP OPTIMISATION** or tray **Exit**.
- The game has been closed for 30 seconds.
- Windows restarts or shuts down. Shut down during a session has not been tested, especially with Windows Fast Startup on, so select **STOP OPTIMISATION** before you shut down.
- The service crashes. Windows restarts it after 5 seconds, and it puts back everything in its journal before doing anything else. Windows does this for two crashes. After a third within a day the service stays stopped until the PC restarts or someone starts it. Network rules end at once, because they live only as long as the service process.

When it is done, the card shows **Ready to game?** again. It adds a line only if something could not be put back.

One limit concerns lower priority. A program started by a throttled program takes on its lower priority. Stop looks for these and puts them back, but it can miss one, for example when a program in between has already closed, or after a crash of the service. Such a program keeps the lower priority until you close it.

## If something was not put back

If the card says "N changes could not be put back yet", select **RESTORE SETTINGS** to try again.

If that does not work:

1. **Restart the PC.** The service puts back what is in its journal when it starts, and network rules never survive a restart.
2. **Fix it by hand.** These are the only things a session changes:
   - **Power plan:** Settings, System, Power & battery, or Control Panel, Power Options. Pick the plan you use.
   - **Windows Update pause:** Settings, Windows Update, **Resume updates**.
   - **Program priority and efficiency mode:** they end when the program is closed and started again.
   - **Internet for a program:** rules end when the service stops. In an administrator PowerShell window, run `Restart-Service GameOptimizerSvc`.
   - **Nagle packet delay:** in Registry Editor, under `HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces`, each network adapter's key may hold `TcpAckFrequency` and `TCPNoDelay`. If you did not add them yourself, delete both. This needs an administrator account.
   - **Wi-Fi power and hard disk sleep:** Control Panel, Power Options, **Change plan settings** for your plan, **Change advanced power settings**. Under **Wireless Adapter Settings, Power Saving Mode** and **Hard disk, Turn off hard disk after**, set **Plugged in** back to what you use. The Windows default for the hard disk is 20 minutes.
   - **High-performance GPU:** Settings, System, Display, **Graphics**. Select the game, **Options**, and choose **Let Windows decide**, or the choice you had.
3. Collect diagnostics and ask for help, below.

Uninstalling also stops the service, which ends its network rules. See [INSTALL.md](INSTALL.md).

## Privacy

- **Nothing leaves your PC.** Game Optimizer makes no network connections: no telemetry, no crash reports, no update check, no account.
- **What it keeps, and where:**

| What | Where | Who can read it |
|---|---|---|
| Service log: sessions, what was changed, program file names (not their folders), errors. Capped at 1 MB, with one older copy. | `C:\ProgramData\GameOptimizer\logs` | Any user on the PC |
| Game list | `C:\ProgramData\GameOptimizer\profiles.json` | Any user on the PC |
| Recovery journal: settings as they were before a session | `C:\ProgramData\GameOptimizer\journal` | SYSTEM and administrators only |
| App settings: theme, startup, programs kept online | `%APPDATA%\GameOptimizer\ui-settings.json` | You |

- The app reads CPU, GPU, memory and temperature figures for the home page. They are shown, not stored.
- With the internet block on, the service reads other programs' network rules, such as a firewall's or a VPN's, to warn you when one lets blocked programs online. It changes none of them and keeps none.
- Uninstall keeps your data unless you ask it to remove it; see [INSTALL.md](INSTALL.md).

## Known issues

- **Add your games to the game list.** A game started by a known launcher, such as Steam, Epic or EA, is protected automatically. A game started some other way, for example from a shortcut straight to its file, is protected only while it is in front or has a sound session open. With **Game-only internet isolation** on, such a game also loses the internet, even while in front. **Show** on the card lists it during the session, and **Keep online** gives it its internet back.
- **Anti-cheat coverage.** Sessions have been run with Apex Legends (EA Anticheat) and Fortnite (Easy Anti-Cheat and BattlEye). Riot Vanguard, FACEIT, ESEA and other kernel anti-cheats are protected by name, but no session has been run with them. See [COMPATIBILITY.md](COMPATIBILITY.md).
- **Games run as administrator or in another Windows session** are left alone.
- **Other firewalls, VPNs and security software.** If another program has a rule that lets programs online over the internet block, the card says "Another firewall may let blocked programs online." The other program's rule is left alone. A rule that decides only while it runs, as many VPNs and traffic tools use, is not shown; it is written to the service log.
- **The internet block** has been run through one full Fortnite match and about an hour of Apex Legends. Other games have not been tried with it.
- **Xbox Game Bar** is cut off by the internet block, and **Add apps…** does not list it.
- **A program that starts during a session** can connect for a few seconds, until the app notices it. One that runs only briefly may not be blocked at all. This applies to the internet block and to the updaters the update hold cuts off.
- **Keyboard.** While the list of offline programs or the list of apps to add is open, Tab can still reach the controls behind it.
- **Microsoft Store updates** are not held by **Hold Windows & app updates**, and it does not promise to stop Edge and Microsoft 365 updates that Delivery Optimization downloads.
- **Measured gains.** In Fortnite on one PC, no significant gain in frame rate, input delay or ping was measured (30 December 2026). No speed-up is claimed.
- **Not yet tested:** shutting down during a session (a restart was tested), a restart of the Windows filtering service during a session, blocking connections to the internet over IPv6, a clean install on a second PC, a desktop PC, and a laptop on battery.
- **Newest changes.** The latest fixes of 25 December 2026 have not been tried live: a greyed-out button now ignores the keyboard and screen readers, a program started through a short (8.3) file path is matched by its full name, and the app no longer misses one of its checks for newly started programs. An app added under **Ignore network isolation** has not yet been checked live for keeping its internet.
- **Several users on one PC.** Any signed-in user can start or stop a session.

## Getting help

1. Collect diagnostics. In PowerShell, run:

   ```powershell
   & "$env:ProgramFiles\GameOptimizer\Collect-Diagnostics.ps1"
   ```

   It saves `GameOptimizer-diagnostics-<date>.zip` on your desktop. It needs no administrator rights and sends nothing anywhere. It holds the service log, your game list, your app settings, the installed version and a short system report. Read it before you share it: it names programs you run.
2. Note what you did, what you expected and what happened, and the time.
3. Open an issue on the project's GitHub page and describe it. The page is public: attach the zip only if you are happy for anyone to read it.

To read the log yourself, open `C:\ProgramData\GameOptimizer\logs\service.log` in Notepad. Each line starts with a Unix time stamp. A session starts with a line such as `session 24: preparing`. The changes it made follow, then `session 24: restoring` with the reason, and what was put back.
