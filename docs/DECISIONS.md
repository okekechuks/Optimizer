# Product and Architecture Decision Log

Record decisions here before implementation hardens them into code. Each entry should include date, status, context, decision, alternatives, and consequences.

## ADR-001 — Rust 2024 as the primary implementation language

- **Status:** Selected direction
- **Date:** 7 December 2026
- **Context:** The project needs a small Windows-native service and tray utility with direct Windows API integration and low runtime overhead.
- **Decision:** Use Rust 2024 as the primary language, with the `windows` crate for Win32/Windows API integration.
- **Alternatives considered:** C#/.NET 10 with WinUI; C#/.NET Native AOT; C++ core; Rust with Tauri UI.
- **Consequences:** Rust learning and Windows interop complexity are accepted. C#/.NET Native AOT remains a fallback if Rust blocks delivery. C++ is reserved for specific interop requirements. Re-evaluate dependency and compiler compatibility when starting implementation.

## ADR-002 — Native Win32 UI instead of Electron/Tauri for the initial UI

- **Status:** Superseded by ADR-009 (Slint)
- **Date:** 7 December 2026
- **Context:** The app is intended to stay lightweight and the main UI hides while gaming, but a tray host remains alive.
- **Decision:** Use a native Win32 window and notification-area icon for the initial UI.
- **Consequences:** More native UI work is required, but no Chromium/WebView runtime is needed. Revisit only if UI complexity or accessibility requirements justify another toolkit.

## ADR-003 — Separate Windows Service and UI/tray host

- **Status:** Selected direction
- **Date:** 7 December 2026
- **Context:** System-level operations need elevation and must continue independently of the visible UI.
- **Decision:** Run a standard-user UI/tray host and a separate Windows Service; communicate through secured Named Pipes.
- **Consequences:** Service privilege, IPC security, installer, and recovery design are first-class requirements. Hiding the UI does not stop optimisation.

## ADR-004 — WFP for application-aware network enforcement

- **Status:** Selected direction; exact policies require validation
- **Date:** 7 December 2026
- **Context:** The product should reduce nonessential network use during gameplay.
- **Decision:** Use Windows Filtering Platform, with ALE application identity filters where appropriate and dynamic sessions for temporary rules.
- **Consequences:** WFP interactions and dependency exceptions require extensive testing. Start with conservative blocklist behaviour. Strict allowlisting is a separate opt-in feature subject to a safety gate.

## ADR-005 — Conservative resource management

- **Status:** Selected policy
- **Date:** 7 December 2026
- **Context:** Broad Windows tweaks may reduce stability or cause regressions.
- **Decision:** Use selective QoS/priority/app-supported pause mechanisms and reversible power policy changes. Avoid blanket service disabling, process termination, Realtime priority, standby-list purge, global timer/Nagle tweaks, forced 100% CPU state, and generic storage hacks.
- **Consequences:** The optimiser may show smaller gains on clean systems, but should be safer and more predictable.

## ADR-006 — Main window X hides to the notification area

- **Status:** Confirmed product requirement
- **Date:** 27 November 2026
- **Context:** A simple exit/close should not terminate the app.
- **Decision:** X hides the main window; tray Open restores it; tray Exit is the deliberate full-exit path. Task Manager can terminate the process.
- **Consequences:** The UI/tray host remains alive while hidden. This supersedes the earlier thought that the UI process would exit during gameplay.

## ADR-007 — Minimal settings page

- **Status:** Confirmed product requirement; exact theme options pending
- **Date:** 27 November 2026
- **Context:** User asked for two settings only.
- **Decision:** Settings initially contain theme selection and an open-on-startup checkbox.
- **Consequences:** Do not add extra settings without product approval. The startup checkbox controls app/tray launch, not automatic optimisation.

## ADR-008 — Open decisions

- **Status:** Pending
- **Date:** 7 December 2026
- **Questions:**
  1. Minimum supported Windows version and architecture.
  2. ~~Exact final UI layout after visual draft review.~~ Resolved by ADR-010.
  3. Whether game detection can automatically start optimisation or only supplies context for the manual button.
  4. ~~Whether app startup should open the main window or start silently in the tray.~~ Resolved by ADR-010: start silently in the tray.
  5. Exact optimisation toggles and per-category granularity. Draft toggles supplied; see ADR-011 for the ones that conflict with the safety policy.
  6. Whether v1 ships only Blocklist Mode or also includes Strict Allowlist / Console Mode.
  7. Whether RAM temperature is displayed when exposed by hardware sensors, or omitted from the initial UI.
  8. Whether NVIDIA/AMD optional telemetry or graphics preference control ships in v1.
  9. ~~What the tray Exit action does if a game session is active.~~ Resolved by ADR-010: Exit restores active changes, then ends the UI host.
  10. Exact idle/active memory and CPU budgets after a representative prototype is measured. UI host: about 30 MB working set accepted (ADR-009); service budget still open.

## ADR-009 — Slint for the desktop UI

- **Status:** Selected direction (from the approved UI draft)
- **Date:** 7 December 2026
- **Context:** The product owner's UI draft ("Game Optimizer — UI Context & Template") specifies Slint + Rust for a compact UI targeting roughly 10–15 MB of RAM. Hand-written Win32 controls would make the themed card layout considerably more work.
- **Decision:** Build the UI/tray host with Slint (`backend-winit` with the software renderer, no OpenGL context) and the `tray-icon` crate for the notification area. Supersedes ADR-002.
- **Alternatives considered:** Native Win32 controls (ADR-002); Slint with the FemtoVG/OpenGL renderer (larger memory footprint from the GPU driver).
- **Consequences:** Still no Chromium/WebView runtime. First measurement of the release build: about 5 MB private memory, about 30 MB working set (mostly shared system DLLs), zero CPU while hidden. On 8 December 2026 the product owner accepted the 30 MB working set. Custom controls use a shared focusable `Pressable` component (Tab/Shift+Tab, Space/Enter, focus ring, screen-reader role and label).

## ADR-010 — UI draft approved (GO-002)

- **Status:** Confirmed product requirement
- **Date:** 7 December 2026
- **Source:** "Game Optimizer — UI Context & Template" (PDF supplied by the product owner)
- **Decision:**
  - Fixed 760 × 480 window: 48 px top bar (title, status badge, Settings toggle), left stage of 430 px (hero Start/Stop card above a CPU/GPU/RAM telemetry strip), right rail (three category cards; selecting one expands its toggles inline).
  - Settings replaces the main stage: theme picker (Light, Dark, System; default Dark) and a Launch on startup checkbox.
  - Launch on startup registers the UI host in the per-user Run key with `--minimized`, so it starts silently in the tray. It never starts an optimisation session.
  - X hides the window. Left-click on the tray icon restores it. The right-click menu has Open and Exit.
  - Exit is the only deliberate way to end the UI host. If a session is active, Exit asks the service to restore changes first.
  - Windows shutdown and sign-out must not be blocked by the hide-on-X behaviour.
- **Consequences:** The status badge also shows the Preparing, Restoring and Attention Required states from UI_SPEC §4. The draft only showed IDLE and ACTIVE.

## ADR-011 — Draft toggles that conflict with the safety policy

- **Status:** Pending product decision
- **Date:** 7 December 2026
- **Context:** The UI draft includes nine optimisation toggles, all on by default. Several describe changes that PROJECT_GUIDELINE §3.2/§7 and OPTIMIZATION_SAFETY.md prohibit or gate. The toggles are currently shown in the UI only and do nothing. The six that conflict default to off until this is decided; the three allowed ones default to on.
- **Conflicts:**

  | Toggle | Conflict |
  |---|---|
  | Game-only internet isolation | This is Strict Allowlist mode, which is opt-in only and needs a go/no-go review (GO-048). It should not be on by default. |
  | Disable Nagle packet delay | Global Nagle changes are out of scope (§3.2). |
  | Adapter peak power mode | Global adapter power changes are out of scope (§3.2). |
  | Purge standby RAM on start | Standby-list purging is out of scope (§3.2). |
  | Ultimate Performance CPU plan | Switching to an existing scheme is allowed. The Ultimate Performance scheme is hidden on most systems and would have to be created, and it disables some power saving, so battery and thermal context must apply. |
  | Disable SSD/HDD sleep states | Generic storage power changes are out of scope (§3.2/§7.3). |
  | Pause Windows & app updates | Allowed only through supported pause mechanisms that can be restored. |
  | Throttle idle apps (EcoQoS) | Allowed for narrowly classified targets (GO-034/035). |
  | Force High-Performance GPU | Allowed as a per-game, user-approved graphics preference. |

- **Decision needed:** For each conflicting toggle, choose one: remove it, replace it with a safe equivalent, or reopen the policy through a documented review. The hero text in the active state ("Network isolated, background tasks throttled, hardware locked to peak") is also pending, because the UI must reflect what the service actually applied.
