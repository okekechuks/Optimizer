# Installing, upgrading and removing Game Optimizer

The package is built by `tools/installer/Build-Package.ps1` (GO-075). It is a folder and a zip, `GameOptimizer-<version>`, holding:

| File | Purpose |
|---|---|
| `game-optimizer.exe` | The app. |
| `game-optimizer-service.exe` | The service. |
| `Install.ps1` | Installs or upgrades. |
| `Uninstall.ps1` | Removes the product. |
| `Collect-Diagnostics.ps1` | Zips the logs and settings for a support request, without administrator rights (USER_GUIDE.md). Install copies it next to the app. |
| `VERSION.txt` | The version and the commit it was built from. |
| `THIRD_PARTY_NOTICES.txt` | Licences and copyright notices of the open-source crates built into the binaries. Install copies it next to the app. |
| `SHA256SUMS.txt` | Hashes of the other files. Install checks them first. |

The binaries are not code-signed (ADR-047, ADR-053). Check the SHA-256 of what you downloaded against the one in the [README](../README.md): `Get-FileHash .\GameOptimizer-<version>-Setup.exe`.

## Setup wizard

`tools/installer/Build-Setup.ps1` builds `GameOptimizer-<version>-Setup.exe` with Inno Setup 6. The wizard unpacks the package into `%ProgramFiles%\GameOptimizer\.setup`, which only administrators can change, runs the package's `Install.ps1`, and removes the unpacked files. So the checks and steps below are the same either way. If `Install.ps1` stops, the wizard shows its message and exits with code 1. After a successful install it opens the author's portfolio page as the signed-in user; a silent install does not.

## Install or upgrade

Unpack the zip, then run `Install.ps1`. Right-click it and choose "Run with PowerShell", or run it from a terminal. It asks for administrator rights.

- **It checks the package:** it copies the files into `%ProgramFiles%\GameOptimizer\.staging`, which only administrators can change, and checks each copy against `SHA256SUMS.txt`. A file that does not match stops the install before anything changes. Everything after runs from the checked copies, and the staging folder is removed at the end.
- **It refuses while a session is active or a game is running:** any game in your game list, plus known games and anti-cheats. An upgrade stops the service, and stopping the service restores an active session. `-Force` overrides this.
- **It installs the service with the service's own installer:**
  - It copies the service to `%ProgramFiles%\GameOptimizer`, a folder standard users cannot write to.
  - It registers the service as LocalSystem with delayed automatic start, restart after a crash, and 30 seconds to restore a session at shutdown (ADR-015).
  - On an upgrade it stops the old service first, so any session is restored. Any change the journal still lists is restored by the new service when it starts.
- **It installs the app:** it copies the app to the same folder and adds a Start menu entry for all users and an entry in Settings, Installed apps.
- **It starts the app** in the notification area as the signed-in user, without administrator rights. Use `-NoLaunch` to skip this.
- **It changes no setting of yours.** It never turns on launch at startup, never starts an optimisation and never changes a setting.

## Remove

Use Settings, Installed apps, Game Optimizer, Uninstall, or run `Uninstall.ps1` from `%ProgramFiles%\GameOptimizer`. It asks for administrator rights.

- **It closes the app.**
- **It removes the service.** Stopping the service restores any active session first.
  - If the recovery journal still lists changes the service could not restore, the service is not removed: it is started again so it retries, and nothing else is changed.
  - `-Force` removes the service anyway. The journal is then kept, because it holds the original values of those changes.
- **It checks for leftover network rules:** Windows must hold no network filter of Game Optimizer. They are dynamic and end with the service; the check proves it. If one is listed, restarting the PC removes it.
- **It removes the rest:** the app, the Start menu entry, the Installed apps entry, and your launch-at-startup entry if it points to the install folder.

## What is kept: the settings policy

| Data | Where | On upgrade | On uninstall |
|---|---|---|---|
| App settings: theme, launch at startup, keep-online list | `%APPDATA%\GameOptimizer\ui-settings.json`, per user | Kept | Kept. `-RemoveUserData` deletes the current user's copy. |
| Game list | `%ProgramData%\GameOptimizer\profiles.json` | Kept | Kept. `-RemoveServiceData` deletes it. |
| Logs | `%ProgramData%\GameOptimizer\logs` | Kept | Kept. `-RemoveServiceData` deletes them. |
| Recovery journal | `%ProgramData%\GameOptimizer\journal` | Kept, and recovered by the new service | Kept. `-RemoveServiceData` deletes it, but not together with `-Force`. |

- **Why keep by default:** a reinstall picks up the game list and settings, and the journal is never lost while it may hold the original state of a change.
- **The settings file has a schema version.** Today there is one version. An app that finds another version, or a damaged file, starts with defaults; a future schema change needs a migration so that an upgrade keeps the settings. An unreadable game list is never overwritten (ADR-017).
- **Other users' settings are not touched.** The uninstaller removes only the current user's launch-at-startup entry and settings, because it cannot know other users' choices. Their startup entry then points to a missing file, which Windows skips.

## Not done yet

- Code signing of the binaries, the package and the wizard. The owner releases without it (ADR-053). Until then SmartScreen may say "Windows protected your PC" when the app first starts: choose "More info", then "Run anyway". Where Smart App Control is on, Windows may block the app with no way past it.
- An MSI or MSIX package. The PowerShell installer is enough for testing and for the owner's PC, but a signed MSI is the usual form for distribution.
