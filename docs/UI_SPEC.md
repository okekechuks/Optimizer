# UI and Interaction Specification

**Status:** Functional baseline; visual draft approved 7 December 2026 (ADR-010)  
**Source:** Requirements described in the project discussion on 27 November 2026

## 1. UI goals

- Make starting optimisation obvious.
- Keep individual optimisation categories accessible from the side of the home page.
- Show useful CPU, GPU, and RAM status without turning the app into a heavy monitoring suite.
- Keep the interface compact and responsive.
- Allow the main window to disappear without stopping the optimiser.
- Keep settings limited to the two agreed options until more are requested.

The approved visual draft is implemented in `crates/optimizer-ui/ui/app.slint`. It uses a fixed 760 × 480 window: a 48 px top bar (title, status badge, Settings toggle), a 430 px left stage (hero Start/Stop card above a CPU/GPU/RAM strip), and a right rail of three category cards whose toggles expand inline. Settings replaces the main stage. Light and dark palettes are defined in that file.

## 2. Main window structure

### 2.1 Header/title bar

- Application name/logo.
- **About** and **Settings** buttons on the right. On the About or Settings page they become one **Back** button.
- Standard window controls.
- The **X** control is special: it hides the main window to the Windows notification area instead of terminating the UI host.
- Standard resize/minimise behaviour can follow the final visual design. Unless changed, the normal minimise control should behave like a normal Windows minimise action.

### 2.2 Home page

Required content:

1. A clear readiness/session-status area.
2. A prominent **Start Optimisation** button.
3. Side navigation/buttons for the optimisation categories.
4. CPU, GPU, and RAM live indicators.

Suggested categories:

- Network Optimisation.
- Background Processes.
- Hardware Optimisation.

Selecting a category card expands its toggles inline below that card, and only one card is expanded at a time. The draft toggles are listed in ADR-011.

Toggles on screen (updated 25 December 2026):

| Card | Toggle | State |
|---|---|---|
| Network Optimisation | Game-only internet isolation | Applied by the service, off by default |
| Network Optimisation | Disable Nagle packet delay | Applied by the service, off by default |
| Network Optimisation | Wi-Fi max performance while plugged in | Applied by the service, off by default |
| Background Processes | Hold Windows & app updates | Applied by the service, on by default |
| Background Processes | Throttle idle apps (EcoQoS) | Applied by the service, on by default |
| Hardware Optimisation | High Performance power plan ("Only while plugged in") | Applied by the service, off by default |
| Hardware Optimisation | Force High-Performance GPU | Applied by the service, off by default |
| Hardware Optimisation | Keep hard disks spinning during play | Applied by the service, off by default |

"Purge standby RAM on start" and "Ultimate Performance CPU plan" are not on the screen (ADR-026). *27 December 2026:* the owner re-enabled the Nagle, Wi-Fi, GPU and disk switches, overruling the review recommendations below (ADR-026, ADR-040, ADR-042). A title too long for one line wraps. The table and this paragraph describe the current source. No test covers these switches, and they have not been seen on screen. *Later on 25 December:* headless UI tests now cover them, and the installed build d6e5b47 shows them as in the table.

The owner's "yes for m3" (25 December 2026) was read as accepting the review recommendations for the standby purge, the Ultimate Performance plan and disk sleep. The disk sleep go is conditional, and its condition is not met. The Nagle no-go, the Wi-Fi setting's conditional go and the deferral of the GPU preference follow the reviewer's recommendations. The owner has not yet confirmed them.

### 2.3 Hardware cards/indicators

| Component | Required information | Conditional information |
|---|---|---|
| CPU | Utilisation/performance indicator | Temperature, clock, power if reliably available |
| GPU | Utilisation/performance indicator | Temperature, adapter name, clock, power if reliably available |
| RAM | Used memory, available memory or usage percentage | DIMM temperature only when a supported sensor exists |

Rules:

- Never display fabricated, estimated-as-real, or stale sensor values without clearly marking them.
- Handle desktops with multiple GPU adapters and laptops with integrated/discrete graphics.
- A missing sensor should not make the whole monitoring panel fail.
- Monitoring must not run at a frequency that creates measurable gameplay overhead. Sampling intervals are to be selected after profiling.
- Distinguish utilisation from temperature and memory capacity; do not present them as interchangeable “performance” percentages.

As built (25 December 2026):

- The tiles are sampled every 2 s, and not while the window is hidden. They are not sampled while it is minimised either, and are refreshed when it comes back. No automated test covers the minimised case, and it has not been tried on screen. *Later:* a headless UI test covers the hidden and minimised cases. It has not been tried on a real screen.
- The CPU temperature is the Windows thermal zone `_TZ.THRM`, labelled "CPU temp" by owner decision (ADR-040). It is not proven to be the CPU's own sensor.
- A PC without that zone shows "N/A" with "No sensor", not "Could not read". This is unit tested and not yet seen on screen. *Later:* a headless UI test shows the card so.

## 3. Optimisation categories

### 3.1 Network Optimisation

Initial purpose: reduce network use by nonessential apps while preserving the game's required connectivity.

The page should eventually show:

- Current network mode. The v1 mode is an allowlist (ADR-031); strict default-deny only if implemented and approved.
- Selected apps/rules being restricted.
- Exceptions/allowed dependencies.
- Clear warning when a restrictive mode may disrupt connectivity.
- Status and any WFP conflict/error.

Do not expose low-level firewall terminology as the primary user experience. Provide an Advanced/details view only if justified.

As built (25 December 2026):

- "Game-only internet isolation" is step 1 of the allowlist: the service works out which program files nothing keeps online, and blocks those (ADR-038, ADR-039). Strict default-deny (step 2) is not built.
- No explanation shows under the switch, and no list is confirmed before Start: it is sent at once (owner, 26 December 2026).
- During a session the card shows how many programs are offline, with **Show** and **Restore network**. **Show** lists them, each with **Keep online**.
- Settings has **Ignore network isolation**: the apps that keep their internet, each with **Remove**, and **Add apps…**. That opens the installed desktop apps, read from the Start menu's shortcuts, with icons and tick boxes, **Add selected**, **Cancel**, and **Other…** for any `.exe`. Only the file name is saved and sent. Microsoft Store apps are not listed.
- Known limit, found by reading: with one of these two panels open, Tab can still reach the controls behind it.
- A session that follows programs checks about every 30 s that Windows still lists the block's rules. If it no longer does, the home card says "The network block ended: Windows no longer holds its rules." and turns amber. If a rule may be left behind, it says "The network block ended." and that restarting the PC removes it. Nothing is blocked again until Stop and Start. It says the same in a session that only holds updates and lost the rules on the updaters. The texts are unit tested, and the check itself with fake rules; the 30 s timer is not tested. Nothing here has been seen on screen or run live: the filtering engine was not restarted. *Later:* the timer is now tested with fake rules at a shorter interval. The message has still not been seen.
- Conflicts with third-party firewalls are not detected or reported.
- The warning that stood under the switch, naming the browser and app updaters as cut off, was removed at the owner's request on 26 December 2026.
- Without game detection, programs that start later are not blocked, and dropped rules are not checked for. In a session that has cut programs off, the home card also says that no further programs will be cut off. The card cuts off text that is too long, and whether this note shows has not been seen on screen.

### 3.2 Background Processes

Initial purpose: reduce avoidable background resource use.

**26 December 2026:** at the owner's request no explanation shows under this switch. The limits are in the user guide. The paragraph below describes earlier builds.

As built (25 December 2026): the line under "Hold Windows & app updates" says that Microsoft Store app updates are not held. It shows while the switch is on and no session runs. It is not yet seen on screen. *Later:* seen on the installed build d6e5b47. In the current source the line also says "Edge and Microsoft 365 updates may still download." (installed at the end of that day as build 3e32e2e, not yet seen on screen).

Potential controls:

- Enable/disable the background-management category.
- View the applications or tasks the optimiser intends to manage.
- Show what was paused, deprioritised, or skipped, with a reason.
- Preserve protected system/game/anti-cheat dependencies.

Do not offer a generic “kill all background processes” switch.

### 3.3 Hardware Optimisation

Initial purpose: apply safe Windows/hardware policies.

Potential controls:

- Select an appropriate power policy.
- View the active power scheme and restoration status.
- Show GPU preference where supported.
- Show hardware/sensor availability.

No overclocking, voltage controls, or undocumented registry tweak list is part of the current design.

## 4. Session state and primary action

The primary button changes according to session state:

| State | Primary action / display |
|---|---|
| Idle | Start Optimisation |
| Preparing | Preparing… with progress/status; prevent duplicate starts |
| Active | Show Optimisation Active and a clear Stop/Restore action |
| Restoring | Restoring…; prevent another start until safe |
| Attention Required | Show the issue and a recovery/retry path |

A Stop/Restore control is required for user control and reversibility. Its final visual placement is not yet confirmed, but it must not be hidden in an inaccessible settings screen.

As built (25 December 2026): a button that is greyed out, as during Preparing and Restoring, ignores a click, the keyboard and a screen reader. The keyboard and screen reader part is a fix installed at the end of that day as build 3e32e2e, not yet tried on screen.

## 5. Window and notification-area behaviour

### 5.1 Clicking X

1. Hide the main window.
2. Keep the UI/tray process running.
3. Keep the Windows Service running independently.
4. Keep the tray icon available.
5. Do not restore system settings merely because the window was hidden.

### 5.2 Tray icon

The notification-area context menu must provide:

- **Open** — restore and activate the main window.
- **Exit** — deliberately close the UI/tray host.

Optional: clicking the icon or double-clicking it can restore the main window. Exact click behaviour can be finalised during implementation.

### 5.3 Exit while optimisation is active

Recommended safety behaviour: ask the user to stop optimisation and restore temporary changes before fully exiting. If the user cancels, the application remains available in the tray. The service must never rely on the UI host to perform restoration.

The exact prompt wording and whether the user can explicitly leave optimisation running after UI exit are open decisions. For the first release, prefer the safer and simpler rule: Exit requests restoration, then closes the UI host.

### 5.4 Task Manager termination

If the UI host is ended in Task Manager:

- The UI/tray icon disappears.
- The service continues to own the active session and its recovery journal.
- The service should continue monitoring the game/session and restore changes at the appropriate session end or service shutdown.
- Unexpected UI termination must not orphan privileged state.

If the service is terminated unexpectedly, WFP dynamic session objects should be released with the session handle, while other temporary settings are recovered from the durable journal on the next service start.

## 6. Settings page

Only two settings are confirmed (note, 25 December 2026: the built page also holds the game list, ADR-017, and the programs kept online):

### 6.1 Theme

A theme selector. Proposed options:

- Light.
- Dark.
- Follow Windows.

Persist the selection in the user configuration. Changing theme should not require restarting the service.

### 6.2 Open on startup

A checkbox that adds/removes the UI/tray host from the current user's Windows sign-in startup configuration.

Requirements:

- The setting must be persisted and reflected accurately.
- Registration/removal errors must be reported to the user.
- Disabling the option must not uninstall or stop the Windows Service.
- Startup must not automatically initiate optimisation unless a separate explicit feature is later approved.
- Recommended default: start quietly in the tray. This is pending confirmation.

### 6.3 About page

Reached from **About** in the header. It shows the version, a short summary of what the product does, an **Engine** note on what does the work, and Slint's `AboutSlint` widget (owner, 26 December 2026). The third-party notices ship as a file in the install folder and are not mentioned on the page. The widget is the attribution the Slint Royalty-free licence requires (ADR-014): it must stay on this page, reachable from the header, while that licence is used.

## 7. Accessibility and interaction standards

- Keyboard navigation for all primary controls.
- Clear focus indication.
- Text labels in addition to icons.
- Tooltips for unfamiliar controls.
- Do not communicate critical states through colour alone.
- Status text must distinguish “not supported” from “failed to read”.
- Confirmation is required before enabling a restrictive network mode or leaving an active session in an unusual state.

## 8. Visual design follow-ups

Locked by the draft: dimensions, navigation, palettes and theme options. Still open:

- Application and tray icon artwork. A green-disc placeholder is used for now.
- Attention Required presentation: how the specific failure and recovery action are shown in the hero card.
- Final toggle list per category (ADR-011). The list in §2.2 is the current one; some of its outcomes still await the owner's confirmation (25 December 2026).
