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

Selecting a category card expands its toggles inline below that card, and only one card is expanded at a time. The draft toggles are listed in ADR-011. The six that the service does not apply are shown off, locked and marked "Under review, not available" until their reviews are decided (ADR-042).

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

## 3. Optimisation categories

### 3.1 Network Optimisation

Initial purpose: reduce network use by nonessential apps while preserving the game's required connectivity.

The page should eventually show:

- Current network mode (e.g. Blocklist; Strict mode only if implemented and approved).
- Selected apps/rules being restricted.
- Exceptions/allowed dependencies.
- Clear warning when a restrictive mode may disrupt connectivity.
- Status and any WFP conflict/error.

Do not expose low-level firewall terminology as the primary user experience. Provide an Advanced/details view only if justified.

### 3.2 Background Processes

Initial purpose: reduce avoidable background resource use.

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

Only two settings are confirmed:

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

Reached from **About** in the header. It shows the version, what the product does, that nothing leaves the PC, where the third-party notices are, and Slint's `AboutSlint` widget. The widget is the attribution the Slint Royalty-free licence requires (ADR-014): it must stay on this page, reachable from the header, while that licence is used.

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
- Final toggle list per category (ADR-011).
