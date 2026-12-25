# Review: Tactical Console HUD UI specification

**Date:** 9 December 2026
**For:** the engineer implementing `game_optimizer_tactical_console_hud_ui_specification.md` on the `ui-updates` branch.
**Update, 25 December 2026, later:** build d6e5b47 was installed and read on screen. It shows the locked and removed switches that are marked below as "not yet seen on screen". The "No sensor" state has still not been seen on a real screen. Headless tests now cover "No sensor" and no sampling while minimised.

**Checked against:** the current `crates/optimizer-ui` (Slint 1.19.1 from Cargo.lock), docs/UI_SPEC.md, and ADR-006, ADR-007, ADR-009, ADR-010, ADR-011, ADR-017 and ADR-018 in docs/DECISIONS.md. The spec was compiled and rendered headless with the software renderer. Nothing in the repo was changed by the review.

## 1. Short answer

- **Do not replace `ui/app.slint` with the spec's file.** After one compile fix it builds on its own, but the crate then fails with 46 errors. The spec drops the session states, telemetry, games list and callbacks that `main.rs`, `service_client.rs`, `telemetry.rs` and `window.rs` use.
- **Port the visuals onto the existing components.** The palette, icons, header layout, cards, accent bar and settings wrapping can be adopted (section 5). The behaviour has to stay as it is.
- **Five blockers** are in section 2. They are about accessibility, state that the service does not report, and defaults that the recorded decisions set.

## 2. Blockers

1. **Keyboard and screen-reader access.** Every control in the spec is a bare `TouchArea`, so only the settings checkbox can take focus. ADR-009 requires the shared `Pressable` component (Tab, Space and Enter, a focus ring, a role and a label). With `no-frame` there is no native minimise, close or system menu either. **Fix:** build every control on `Pressable`. Keep `CategoryCard` and `OptionToggle` and restyle them. Give toggles the checkbox role with a checked state, category headers an expanded state, and the header buttons the labels "Settings", "Back to home", "Minimise" and "Hide to tray".
2. **Start and Stop must follow the service.** The spec flips a local `is-boosted` flag on click, so the UI says ACTIVE even when the service is offline or refuses. ADR-011 and the `service_client.rs` header say the UI never decides on its own that an optimisation worked. **Fix:** keep the `SessionState` driver: `session-state`, `status-detail`, `service-connected`, `os-supported`, `restore-blocked`, `exit-pending`, and the derived `is-active`, `is-busy`, `needs-attention`, `can-act` and `primary-label`. The button calls `start-requested()` or `stop-requested()` and is enabled only by `can-act`. The pill shows the five states plus OFFLINE.
3. **Toggle defaults.** The spec turns on `net-max-adapter`, the High Performance plan and Ultimate Performance, and turns off EcoQoS. ADR-011, ADR-025 and ADR-026 require the current defaults. A fresh install would send `high_performance_power=true`. **Fix:** keep the defaults in the current `app.slint` exactly. Keep the names `hw-high-perf-power` and `bg-ecoqos-apps`, which `main.rs` reads. Only these two of the ten toggles reach the service. The other eight are display-only until their modules are built or, for the toggles ADR-011 reopened, until their reviews pass. *Update, 25 December 2026:* four toggles reach the service: `net-isolate-game`, `bg-pause-updates`, `bg-ecoqos-apps` and `hw-high-perf-power`. Seven toggles are on screen, and the other three are locked off (in the current source, not yet seen on screen).
4. **"X / 10 ARMED", "PROFILE // LOCKED" and "Console Mode Active".** These claim effects the service never reports. ADR-011 forbids that. **Fix:** derive the text from the service's status: "NO SESSION" when idle; when active, the followed game or the number of changes applied (from `ModuleReport.changed`). If count pills stay, label them "on", never "armed", and do not hard-code 10. ADR-026 may remove toggles.
5. **Made-up telemetry.** The spec's defaults show 26% CPU, 12.8 GB and 84% RAM, and nothing refreshes them, because the spec deletes the `Timer`. UI_SPEC §2.3 forbids invented values. **Fix:** keep `MetricView` (with `usage = -1` for unavailable and `usage-text`), `SystemStats { cpu, gpu, ram }`, the `Timer`, `sample-telemetry` and `window-shown`. Add one `badge` string if the top-right chip is wanted. GPU and temperatures stay "not available" until GO-052 to GO-055 (RAM temperature is GO-055). *Update, 25 December 2026:* GPU usage, GPU temperature and a CPU temperature are built (ADR-040). RAM temperature is not shown. The CPU figure is a thermal zone reading labelled "CPU temp", not proven to be the CPU's own sensor. A PC without the zone shows "No sensor" (unit tested, not yet seen on screen).

## 3. Should fix

- **Window size and chrome.** 780 × 500 frameless, with a 42 px header, changes ADR-010 (760 × 480, 48 px bar). Ask the product owner to confirm, then record it in a new ADR and update UI_SPEC §1, §2.1 and §2.2. Keep the window non-resizable.
- **Hide to tray.** The spec's handler calls `hide()` directly, which skips `mark_hidden()`, so telemetry keeps sampling while the window is in the tray. Use `clicked => { root.close(); }`. That runs the existing close handler, and X still hides (ADR-006). Make the `Timer` run only while `window-shown && !minimized`. Keep `set_minimized(true)` for Minimise. *Update, 25 December 2026:* in source (not in the installed build), the app's `Timer` now runs only while `window-shown && !minimized`, and samples at once when that becomes true again. No test covers this, and it has not been tried on screen.
- **Dragging.** Use `WindowMoveArea { }` as the first child of the header instead of the hand-written drag callback. It is available in 1.19.1. Live behaviour on Windows 11 is not yet checked.
- **Settings.** Keep `settings-error`, `games-note`, `games-available` and `game-exit-grace`, and `GameRow { id, name, executable }` with `remove-game-requested(id)`. Do not use `GameEntry.path` or a list index: no path crosses the pipe (ADR-017). Keep the `ListView` with elided names. Disable Add and Remove while the service is not connected.
- **Network card.** Leave its three toggles display-only. The network mode changed to an allowlist (ADR-031), and its controls will need a warning and a confirmation. Keep the card as its own component so its contents can be replaced later. Do not add a `StartSession` field. *Update, 25 December 2026:* superseded. "Game-only internet isolation" is now sent with Start (ADR-031, ADR-039), with a warning and the list of programs before Start. The card has two toggles: "Disable Nagle packet delay" is removed, and "Adapter peak power mode" is renamed "Wi-Fi max performance while plugged in" and locked off. The owner has not yet confirmed those two outcomes (ADR-042). This card is as in the current source, not yet seen on screen.
- **Toggle labels (owner decision D5, ADR-031).** Rename "Pause Windows & app updates" to "Limit Windows & app updates". It stays display-only until the Delivery Optimization cap is built. "Throttle idle apps (EcoQoS)" now throttles every unprotected program, not a list (ADR-032). Keep the label. The status line that reports what was changed works as it is. *Update, 25 December 2026:* the first rename is superseded by ADR-041. The toggle is "Hold Windows & app updates", on by default and sent with Start. It pauses Windows Update and cuts app updaters off the internet. Microsoft Store app updates are not held, and the Delivery Optimization cap is not built.

## 4. Slint and layout fixes

| Where in the spec | Problem | Fix |
| --- | --- | --- |
| Close button text colour | Compile error: `parent.has-hover` on a `Rectangle`. | Name the `TouchArea` and read its `has-hover`, or use `Pressable`. |
| Status box `height: 44px` | Clips long service messages, which run to about 330 characters. | `min-height: 44px` with a centred, wrapping `Text`. |
| Right rail | A gap of about 60 px opens above the first card. | `alignment: start;` |
| `TacticalToggle` | The switch sits about 5 px above its label. In the light theme the off thumb is white on white. | Centre it in a `VerticalLayout`. Off thumb colour `root.text-muted`. |
| `y: 7px`, `y: 10px`, `y: 15.5px` on layout children | Hand-computed centring that breaks at other sizes and DPI. | `VerticalLayout { alignment: center; }` around the child. |
| Status pill `width: 78px` | "ATTENTION" clips. | `min-width: 78px` with side padding. |
| Games `ScrollView` | Long names push the remove button out of view. | Keep the current `ListView` with `overflow: elide`. |
| `✕` glyph (U+2715) | Renders blank in the software renderer, so the button cannot be seen. | Draw it as a `VectorIcon` (path `M18 6L6 18M6 6l12 12`) and give it a label. |
| Missing `Palette.color-scheme` sync | With the Dark app theme and a light Windows theme, the checkbox label is dark grey on a dark card. | Keep the current sync in `init` and on theme change. |
| Outer 1 px frame | The header covers the top edge. | Draw the frame as the last child, or inset the content by 1 px. |

Accessibility also asks for no meaning-bearing text below 11 px, and accent text that meets 4.5:1 contrast in the light theme. `#3b82f6` on white is about 3.7:1.

## 5. Safe to adopt as it is

- The tonal palette tokens (`bg-window`, `bg-header`, `bg-card`, `bg-well`, borders, text colours). Secondary text contrast passes in both themes.
- `VectorIcon` and its five path icons. They render in the software renderer.
- The 3 px accent bar, the hero gradient, the recessed toggle well, the card hairline, the badge chip, and the width and switch animations.
- The settings left column at 320 px with `wrap: word-wrap`. This fixes the clipped "Launch on startup" text in the current app.
- The merged header layout, once its controls are built on `Pressable` and use `WindowMoveArea` and `root.close()`.

## 6. Interface to keep

`main.rs`, `service_client.rs`, `window.rs` and `tray.rs` use most of the public surface of `MainWindow`, and `telemetry.rs` and `settings.rs` use its exported types. The rest (`show-settings`, `selected-category` and the eight display-only toggles) is used only inside `app.slint` today. Keep all of it exactly as it is, because the toggles will be wired as their modules and reviews land:

- **Properties:**
  - session: `session-state`, `status-detail`, `service-connected`, `os-supported`, `restore-blocked`, `exit-pending`;
  - view: `show-settings`, `selected-category`, `theme-mode`, `launch-on-startup`, `os-dark-mode`, `settings-error`, `window-shown`;
  - games: `games`, `games-available`, `games-note`, `game-exit-grace`;
  - telemetry: `stats`.
- **Toggles:** `net-isolate-game`, `bg-pause-updates`, `bg-ecoqos-apps`, `hw-high-perf-power`. *Update, 19 December 2026:* the six display-only toggle properties (`net-disable-nagle`, `net-max-adapter`, `bg-purge-standby`, `hw-ultimate-power`, `hw-high-perf-gpu`, `hw-prevent-disk-sleep`) were removed. Their switches are now fixed off and marked "Under review, not available" (ADR-042). A switch gets a property again when its module is wired. *Update, 25 December 2026:* three fixed-off switches remain, marked "Not available in this version": "Wi-Fi max performance while plugged in", "Force High-Performance GPU" and "Keep hard disks spinning during play". The Nagle, standby purge and Ultimate Performance switches are removed. These are in the current source, not yet seen on screen.
- **Callbacks:** `start-requested`, `stop-requested`, `exit-requested`, `sample-telemetry`, `startup-setting-changed`, `theme-setting-changed`, `add-game-requested`, `remove-game-requested(string)`.
- **Exported types:** `ThemeMode`, `SessionState`, `MetricView`, `SystemStats`, `GameRow`.

## 7. Before merging

Run `cargo fmt --all`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked`. Then check by hand:

- keyboard-only use of every control;
- X hides the window and the tray Exit restores first;
- Windows shutdown is not blocked;
- both themes, with Windows set to light and to dark;
- 125% and 150% scaling.

Measure private memory and idle CPU while the window is hidden and while it is shown, and compare them with ADR-009 (about 5 MB private, zero CPU while hidden). The spec's figure of 10 to 15 MB is not measured.
