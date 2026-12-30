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

- **Status:** Mostly resolved (8 December 2026); item 10 partly open
- **Date:** 7 December 2026
- **Questions:**
  1. ~~Minimum supported Windows version and architecture.~~ Resolved by ADR-012.
  2. ~~Exact final UI layout after visual draft review.~~ Resolved by ADR-010.
  3. ~~Whether game detection can automatically start optimisation.~~ Resolved by ADR-013: manual start only in v1.
  4. ~~Whether app startup should open the main window or start silently in the tray.~~ Resolved by ADR-010: start silently in the tray.
  5. ~~Exact optimisation toggles and per-category granularity.~~ Resolved by ADR-010 (nine toggles) and ADR-011 (policy reopened for six of them, each gated by a review).
  6. ~~Whether v1 ships only Blocklist Mode or also Strict Allowlist.~~ Resolved by ADR-013: Blocklist by default; strict mode only if GO-048 passes. Superseded by ADR-031 (9 December 2026): the v1 network mode is an allowlist, opt-in and under the GO-048 conditions.
  7. ~~Whether RAM temperature is displayed.~~ Resolved by ADR-013: only when a reliable sensor exists.
  8. ~~Whether NVIDIA/AMD optional telemetry ships in v1.~~ Resolved by ADR-013: decided by the GO-057 evaluation; not assumed for v1.
  9. ~~What the tray Exit action does if a game session is active.~~ Resolved by ADR-010: Exit restores active changes, then ends the UI host.
  10. ~~Exact idle/active memory and CPU budgets after a representative prototype is measured.~~ Resolved by ADR-044 (24 December 2026): the owner accepted the measured budgets and the trim on hide. UI host: about 30 MB working set accepted (ADR-009); service budget still open. Measured on 24 December 2026, with proposed budgets for the owner (ADR-044).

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

- **Status:** Decided: policy reopened for review (8 December 2026)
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

- **Decision (8 December 2026, product owner):** Reopen the policy. All nine toggles stay in the product.
- **Conditions:** PROJECT_GUIDELINE §3.2 says a prohibited item can only be reconsidered through a documented technical review with evidence, a safety analysis and an explicit decision. So, for each of the six reopened toggles:
  - It stays in the UI, defaults to off, and is not wired to the service until its review is approved.
  - The review must record: what exactly changes in Windows, measured benefit on test hardware, risks (stability, battery and thermals, connectivity, anti-cheat), the saved original state and how it is restored, and a recovery test.
  - If a review fails, the toggle is removed or replaced with a safe equivalent.
- **Review tasks:** GO-048 (Game-only internet isolation), GO-049 (Nagle and adapter power), GO-038 (standby purge, Ultimate Performance plan, disk sleep).
- **Still open:** The hero text in the active state ("Network isolated, background tasks throttled, hardware locked to peak") must describe what the service actually applied, so it will be generated from service results rather than fixed.

## ADR-012 — Supported platform for v1 (GO-001)

- **Status:** Decided
- **Date:** 8 December 2026
- **Decision:** Windows 11 version 24H2 or later (build 26100+, which includes 25H2), x64 only. Windows 10, earlier Windows 11 versions, ARM64 and Windows Server are not supported in v1.
- **Rationale:** Windows 10 has left mainstream support. EcoQoS and current power-throttling behaviour are Windows 11 features. One OS family keeps the test matrix small. The development machine runs 25H2.
- **Consequences:** The service checks the OS build before starting a session and refuses on unsupported builds with a clear message. CI compiles on the `windows-2025` runner, which uses the same 26100 platform. See docs/SUPPORT_MATRIX.md. Revisit ARM64 after v1.

## ADR-013 — Remaining product defaults (GO-003)

- **Status:** Decided (8 December 2026); these follow the recommendations already in the specification and can be revisited
- **Decisions:**
  - **Game auto-activation:** No. In v1, game detection only supplies context (which game, its dependencies). Optimisation starts only from the Start button.
  - **v1 network mode:** Blocklist mode is the default. Game-only internet isolation (strict mode) ships only if its GO-048 review passes. It is then opt-in, with a warning and a fast restore. *Superseded on 9 December 2026 by ADR-031: the v1 network mode is an allowlist, under the same GO-048 conditions.*
  - **RAM temperature:** Shown only when a reliable supported sensor exists; otherwise the RAM tile shows used memory and usage only.
  - **NVIDIA/AMD vendor APIs:** Not assumed for v1. GO-057 decides after licensing and compatibility review.
  - **Startup presentation and Exit during a session:** Already decided in ADR-010 (start in tray; Exit restores first).

## ADR-014 — Licence

- **Status:** Decided by the product owner, 25 December 2026. The product is proprietary, all rights reserved. Slint is used under Royalty-free 2.0.
- **Date:** 8 December 2026
- **Context:** GO-004 needs a licence decision placeholder.
- **Decision:** Until a licence is chosen, the code is proprietary with all rights reserved, and no LICENSE file is added. Choose a licence before publishing the repository or distributing any binary. That choice must also fit the licences of dependencies. Slint is available under GPLv3, a royalty-free licence for desktop applications, or a paid commercial licence, so the Slint licence terms must be checked against the chosen distribution model.
- **Update, 25 December 2026 (GO-076):** The dependency inventory found 12 Slint crates in the release binaries; every other shipped crate has a permissive option. The choice between GPL-3.0, Slint Royalty-free 2.0 and the commercial licence is still open and blocks distribution. The package also needs a third-party notices file. See docs/RELEASE_SECURITY_REVIEW.md.
- **Slint decision, 25 December 2026:** the owner chose the Slint Royalty-free Desktop, Mobile, and Web Applications License 2.0 for the Slint crates (10 in the Windows binaries; the inventory first counted 12, including two that are not built). Its condition is attribution, met by option (a) of its section 2: the `AboutSlint` widget on an About page reached from the header, beside Settings. Option (b), a badge on a public download page, is not used because there is no such page. Its limits do not apply: the product is a desktop application, does not ship Slint on its own, does not expose Slint's APIs, and keeps Slint's licence notices. The licence text is in `tools/release/licenses` and goes into `THIRD_PARTY_NOTICES.txt`. The About page must stay while the product uses this licence.
- **Product licence decision, 25 December 2026:** the owner chose to keep the product proprietary, all rights reserved. No LICENSE file is added and the repository stays private. Binaries go only to the testers of the private beta (ADR-047), who receive them to test and have no right to pass them on or publish them; no written beta terms exist yet. This fits every dependency: the permissive crates need only their notices, which ship in `THIRD_PARTY_NOTICES.txt`, and Slint's Royalty-free 2.0 licence allows proprietary desktop applications. Publishing the source, or a public release, needs this ADR revisited.

## ADR-015 — Service identity, start type and IPC trust

- **Status:** Selected direction (GO-015/GO-016); revisit when M3/M4 features add privilege needs
- **Date:** 8 December 2026
- **Context:** PROJECT_GUIDELINE §6.3 says not to default to LocalSystem without proving it is needed. The planned features need administrator-level access: WFP filter management, the kernel-process ETW provider, changing other users' process QoS and priority, and switching the system power scheme. LocalService and NetworkService cannot do these.
- **Decision:**
  - Run as LocalSystem, but strip every privilege except those listed in `REQUIRED_PRIVILEGES` (`crates/optimizer-service/src/install.rs`). Today that is only `SeChangeNotifyPrivilege`. Each feature that needs another privilege adds it with a reason.
  - Give the service its own unrestricted service SID (`NT SERVICE\GameOptimizerSvc`) for use in ACLs.
  - Start type: automatic (delayed start). The service is idle until a UI connects.
  - Restart after a crash (5 s, twice, then stop; the count resets after 24 h).
  - Accept Stop and Pre-shutdown, with a 30 s pre-shutdown timeout. Both restore the active session before exiting.
  - Install the binary to `%ProgramFiles%\GameOptimizer`. A SYSTEM service must not run from a user-writable folder.
  - Pipe `\\.\pipe\GameOptimizer.Service.v1`: SYSTEM, Administrators and the owner get full access. Interactive users get read/write only, without the right to create pipe instances. Remote clients are rejected. The service creates the first instance with `FILE_FLAG_FIRST_PIPE_INSTANCE`, so startup fails if another process already holds the name.
  - Release builds of the UI only accept a pipe whose server process is the registered service (`GetNamedPipeServerProcessId` checked against the SCM). Debug builds skip this check so `game-optimizer-service run` works in a console.
  - Messages: length-prefixed JSON, at most 64 KiB, with unknown fields and commands rejected. A malformed or oversized frame drops that client only.
- **Consequences:** Any interactive user on the PC can start or stop a session. That is acceptable for a single-user gaming PC and should be reviewed if multi-user support matters. Identifying the calling user (pipe impersonation) can be added when per-user state exists. The service memory budget is still to be measured on the installed service.

## ADR-016 — Process identity, detection sources and game profile matching

- **Status:** Selected direction (GO-020 to GO-023); profile storage and editing decided in ADR-017
- **Date:** 8 December 2026
- **Context:** Game detection supplies session context (ADR-013). It must not mistake a reused PID for an earlier process, must recover when ETW loses events, and must not trust processes as game dependencies just because of their name or parentage (ARCHITECTURE §3.3, OPTIMIZATION_SAFETY §2.2).
- **Decision:**
  - A process is identified by PID and kernel creation time. A stop event or a held key only matches the process with the same creation time, so a reused PID never inherits earlier state. If the creation time cannot be read, the executable name must also match. As the service (LocalSystem) every creation time was readable in testing.
  - Sources:
    - Process starts and stops come from a real-time ETW consumer of Microsoft-Windows-Kernel-Process (keyword 0x10), with fields decoded by TDH.
    - A full snapshot (Toolhelp, plus `GetProcessTimes` and `QueryFullProcessImageNameW`) is taken after tracing starts and again whenever events are lost. Loss is detected both from RT_LostEvent records and by polling the session's lost-event counters.
    - Each consumer uses its own session name. A session left behind by a killed run is stopped and replaced.
  - Profiles are a versioned JSON file (`schema_version: 1`). Each one lists the game's executables, plus dependencies with a role (launcher, anti-cheat, voice, other). It is validated before use: id format, bare `.exe` file names, size limits, unique ids, and no game executable shared between profiles.
  - Matching is by executable file name, case-insensitively. Shared Windows hosts (`svchost.exe`, `explorer.exe`, script hosts and similar) and this product's own executables cannot be listed.
  - Only listed executables count as dependencies. A child process of the game is not trusted as one.
- **Measured:** Events arrive 1.0 to 2.7 s after a process starts or exits (1 s flush timer). That is acceptable for session context. A millisecond flush timer could reduce it at the cost of more wake-ups.
- **Resolved later:** Where the service reads profiles from, who may write that file, and how users add a game were open here. ADR-017 decides them.

## ADR-017 — Game list storage, editing and session game-following

- **Status:** Decided (8 December 2026)
- **Date:** 8 December 2026
- **Context:** ADR-016 left open where the service reads profiles from and how users add games. The SYSTEM service trusts that file, so a standard user must not be able to write it. ADR-013 keeps starting manual. This ADR decides what a running session does with game context.
- **Decision:**
  - **Data folder.** `%ProgramData%\GameOptimizer` holds `profiles.json` and `logs\service.log`.
    - The installer secures the folder, and the service secures it again at every start. It gets a protected DACL: SYSTEM, Administrators and OWNER RIGHTS have full control, Users have read and execute, and nothing is inherited.
    - The folder is refused if it is a reparse point, is not a directory, or is owned by anyone other than SYSTEM, Administrators, TrustedInstaller or the service's own account. This stops a standard user from creating the folder or a junction before install to redirect the service's writes. When the folder is refused, the service runs without a game list or log file and reports the problem in its status.
  - **Writing the game list.** Only the service writes `profiles.json`.
    - The UI adds a game by letting the user pick its `.exe`. It sends only the file name and a display name (the file stem) through the pipe (`add_game`, `remove_game`).
    - The service checks the new list with the same rules as a loaded file (ADR-016), then saves it atomically: it writes a temporary file and renames it.
    - A rejection comes back with a reason, which the UI shows under the list.
  - **Unreadable game list.** An unreadable or invalid `profiles.json` is left as it is, never overwritten. The game list stays unavailable until the file is fixed, and the status reports it.
  - **Tracing.** Process tracing runs only during a session, not while idle. If tracing cannot start, the session still runs without game context, and the status says so.
  - **Following a game.** A session follows one game: the newest running game from the list when the session starts, or else the first one that starts afterwards. (Refined by ADR-018: with several running, the one in the foreground.) It never switches to another game. The status reports the game's name and whether it is running.
  - **Restore on exit.** When the followed game has been gone for 30 seconds (`GAME_EXIT_GRACE_SECS`), the service restores the session as if Stop had been pressed. If the game starts again within that time, the countdown is cancelled. Starting a session is still manual (ADR-013).
  - **Console mode.** The console instance (`run`) uses `%LOCALAPPDATA%\GameOptimizer\service-dev` and its own trace session name, so it never touches the installed service's files or trace.
  - **Protocol.** Protocol version 2 adds these commands, a `games` message, and the status fields `game` and `issues`. A UI that receives a message with another protocol version says that the app and the service are different versions, instead of showing the service as stopped.
  - **Slow work outside the lock.** Requests run on blocking threads, not on the thread that serves every client. Starting or stopping tracing (and, later, applying or restoring modules) happens without the session lock; meanwhile the state machine answers Busy to other starts and stops. A stopping service refuses new sessions and waits up to 20 s for a change in progress, then restores it.
  - **Install order.** `install` checks the data folder before it copies or registers anything, so a refused folder leaves an existing install untouched.
- **Measured in the installed service** (privileges stripped to SeChangeNotifyPrivilege):
  - A listed game was seen about 2.9 s after it started, and its exit about 1.8 s after it ended.
  - The session was restored 30 s after the exit was seen, while another listed game kept running (no switching).
  - A game that started again 12 s after closing cancelled the restore. Stop during the 30 s wait restored at once and nothing fired later.
  - A session started with no game running picked the game up when it started.
  - 20 start/stop cycles with a game running: 43 ms average round trip, no false detection warnings. A second client received every state change.
  - Upgrading a running install restored its active session before the binary was replaced.
  - `install` refused a data folder owned by Users and a junction, and left the running service and its binary unchanged.
  - A standard user could not create files or folders in the data folder, or write `profiles.json`, but could read the log.
- **Consequences:**
  - Adding a game needs no admin prompt, but any interactive user can change the game list. This is the same trust level as Start and Stop (ADR-015).
  - Editing dependencies and renaming games are later work. The foreground-window signal is decided in ADR-018.
  - The 30 s grace period is a constant. It can become a setting if users ask.

## ADR-018 — Foreground-window context

- **Status:** Selected direction (GO-024); refines how ADR-017 chooses between several running games
- **Date:** 8 December 2026
- **Context:** ARCHITECTURE §3.3 lists the foreground window as a supporting detection signal. The service runs as SYSTEM in session 0 and cannot see any user's desktop, so it cannot read the foreground window itself. ADR-017 followed the newest running game when several were running, which is often not the one being played.
- **Decision:**
  - **Source.** The UI host reports the process that owns the foreground window (`report_foreground`: PID and creation time; 0 when unknown). It uses an event hook (`EVENT_SYSTEM_FOREGROUND`), not polling, and installs it only while a session is active. Protocol version 3.
  - **Checks.** The service treats a report as a hint. It counts only if the PID is a process the service already tracks from ETW or a snapshot, in the same Windows session as the reporting UI (read from the pipe with `GetNamedPipeClientSessionId`, not from the message), with the same creation time when both sides know it. A report is checked again on every update, so one that arrives before ETW sees the process starts counting once it does. A client's report is forgotten when it disconnects.
  - **Use.** One running listed game is followed at once, as before. If several are running, the session waits until one of them is in the foreground and follows that one; Home asks the user to switch to the game they are playing. Once chosen, the session never switches. The status marks whether the followed game is in the foreground (`foreground`), for later modules; Home does not show it, because the optimizer window is in the foreground whenever the user looks at Home.
  - **Never a lifecycle source.** Losing the foreground never ends a session or starts the restore countdown. Only ETW and the snapshot decide whether a game is running (acceptance of GO-024).
  - **Failures.** No foreground window, a process the UI cannot query, a failed hook, a missing UI or an unreadable client session all mean only that there is no foreground context.
- **Measured** (installed service, release UI, real desktop):
  - The followed game was marked foreground exactly when its window was in front, including after 35 s in the background, which did not end the session.
  - With two listed games running and neither in front, the session waited; bringing the older one to front made the session follow it, and bringing the newer one to front afterwards did not switch.
  - Reports with a wrong creation time or an untracked PID were refused; a report with creation time 0 was accepted by PID and session. A disconnected client's report was cleared; another client's disconnect left it in place.
  - UI cost: 47 ms of CPU for 20 foreground switches during a session (including redraws); none with no session, because the hook is removed.
- **Consequences:**
  - Any interactive user's UI can report the foreground, but only for processes in their own Windows session. This is the same trust level as Start and Stop (ADR-015).
  - Without a running UI there is no foreground context, so a session with several running games waits until all but one have exited.
  - A console game's window belongs to the console host, so it is never reported as the game. Games are GUI programs in practice.

## ADR-019 — Recovery journal

- **Status:** Decided (8 December 2026); GO-030. Amended by ADR-034: the mark to Applied is saved with the next save, and a restore saves once.
- **Date:** 8 December 2026
- **Context:** OPTIMIZATION_SAFETY §6 requires that the original state is durably recorded before any temporary change, and recovered after a crash or restart. No module changes the system yet, so this ADR fixes the journal and the recovery rules before the first module (GO-031) relies on them.
- **Decision:**
  - **Where.** `%ProgramData%\GameOptimizer\journal\journal.json`, in a private subfolder. Its DACL is protected and allows only SYSTEM, Administrators and the owner. Standard users cannot list or read it, unlike the rest of the data folder, because it records what the service changed. It is secured and checked like the data folder (ADR-017). The file itself is also checked when it is loaded: a link, or a file owned by anyone but SYSTEM, Administrators or the service's own account, is refused like a damaged one, because securing the folder does not change who owns a file that was already in it.
  - **Records.** Each record has an ID, the session ID, the module (category) and operation kind, the target identity and validation data, the original and desired state, a status, apply and finish times, and an error (Windows code and detail). The module defines the shape of the three states as JSON; each is limited to 4 KiB of compact JSON. The module is stored as a name, so a record of a module this version does not know (after a downgrade) is kept and reported, not treated as a damaged file.
  - **Lifecycle.** `Recorded` (original saved, change may or may not have happened), `Applied`, `Restored`, `NotApplied` (apply failed, nothing changed), `RestoreFailed` (retried) and `NotRestorable` (target changed or gone; recorded, not guessed). Transitions are validated and finished records cannot change. Recovery treats `Recorded` like `Applied`, so restorers must be idempotent and check the target first.
  - **Durability.** Every change rewrites the whole file: write a temporary file, flush it, rename it over the old one with write-through, then flush the renamed file so the rename itself is committed (write-through alone is only documented for a move done as copy and delete). A new record is in memory only after it is on disk, so a failed save means the change is not made. The disk may lag behind a later status held in memory (ADR-034): recovery treats `Recorded` like `Applied`, so a mark that was not saved costs nothing. A leftover or planted temporary file is removed before a new one is created exclusively. If the rename fails because another program (antivirus, backup) has the journal open, it is tried again for about a second. The file is written compactly, one line, so it is read with a JSON viewer rather than by eye.
  - **Bounds and versioning.** Schema version 1, at most 1024 records waiting to be restored (256 until ADR-032), and the newest 64 finished records kept. The limits fit together: each state and error text is limited when recorded and again when a file is loaded, and the file limit (about 19 MiB at 1024 records, 5.6 MiB at 256) is derived from them, so a journal that loads can always be saved again, including the change that marks a restore as done. Session and record numbers beyond 2^53 are refused, so counting up cannot wrap. A byte order mark added by an editor is accepted.
  - **Unusable journal.** A journal that exists but cannot be read (damaged, newer schema, too large, no folder) is never overwritten. The service reports `JournalUnavailable` and refuses to start sessions, because it may hold the only record of a change. An administrator fixes or deletes the file and restarts the service; the journal is only read again at startup. The UI says where the file is, that earlier changes may not have been restored, and that a restart is needed. A missing journal is an empty one.
  - **Recovery at start.** Before the pipe is served, every incomplete record is restored, newest first, by the restorer that knows its module and operation. Each module registers one restorer, so recovery works without the module being active. If any record remains (a failure, or a record this version has no restorer for, as after a downgrade), the service starts in AttentionRequired for that session, refuses new sessions, and Restore retries. If the cause is a record no restorer here knows, retrying cannot help, so the service also reports `UnrestorableChanges` and the UI says so instead of offering a retry. Stop and the service shutdown also restore everything the journal lists, not only the current session.
  - **Session numbers.** The journal keeps the highest session ID, and a restarted service continues above it, so IDs are not reused while records of earlier sessions exist.
  - **Uninstall.** After stopping the service, uninstall reads the journal and refuses to remove the service while changes remain or the journal cannot be read, and starts the service again so it keeps retrying. `uninstall --force` overrides this and warns that the journal folder must be kept. The service stops normally even when a restore failed, so the installer cannot learn that from the exit code.
  - **Protocol.** Version 4 adds the `JournalUnavailable` issue and rejection. Version 5 adds `UnrestorableChanges`.
- **Tested:**
  - A review of the first version (six lenses, each finding checked by two verifiers) led to: the compact file and the derived limit, tested with a journal at every limit using worst-case escaped text; checked number arithmetic; unknown modules kept; a retry for a held file, with a test that fails when retries are off; file owner and link checks; a Start that does not wait for a restore; the uninstall guard; and the `UnrestorableChanges` issue. Re-tested on the installed service (protocol 5): numbering continued after a finished record; an applied record nobody can restore gave AttentionRequired with `unrestorable_changes`, refused Start and kept the file unchanged through Restore; uninstall was refused for it, left the service running and installed, and named the journal folder; an unknown module was kept the same way; out-of-range numbers and a file owned by an ordinary account were refused as `journal_unavailable` with the file untouched; deleting the file and restarting restored normal operation. `uninstall --force` was not run on the installed service.
  - A second review of those fixes found nothing serious and led to: records of an unknown module are never handed to any restorer, even one with an operation of the same name; `UnrestorableChanges` only when every remaining record is one nobody here can undo, with the Restore button disabled then; a read-only journal is not retried; a session number at the limit is refused on load; owner refusals say how to reset the owner (`icacls … /setowner *S-1-5-32-544`) instead of telling an administrator to delete the folder; the data-folder message warns that earlier changes may remain and not to delete the folder; uninstall only restarts the service if it was running and has records it could retry; an upgrade install notes any records left.
  - Unit: lifecycle rules, durability across a reopen, a failed save not advancing memory, damaged and newer files left untouched, bounds and pruning, restore order, retry and unknown records.
  - Crash tests: a child process is killed at six points (after the record, after the change, after the lazy mark, after the flush, after an immediate mark, during the restore), and inside the second record of a batch restore (ADR-034). A restarted journal finds the record, restores the system and marks it `Restored`.
  - Installed service: an applied record from session 41 gave AttentionRequired for session 41, refused Start, kept the record through Restore and a service stop, and left the file unchanged. A finished record continued numbering at 42. Damaged and newer-schema files were left untouched and blocked sessions. Deleting the file and restarting the service restored normal operation. A standard user could not list, read, write or create files in the journal folder.
- **Consequences:**
  - A broken journal blocks Start entirely. That is stricter than needed while no module exists, and intended: modules must not run without it.
  - Power loss between the rename and the disk is covered by write-through and the flush after the rename, but has not been tested on hardware.
  - GO-031 builds the module interface on `Journal::begin` and the restorer trait, so a module cannot apply without a durable record.
- **Update, 25 December 2026, later (tests):** atomic writes now have tests. One holds the journal open so that it cannot be renamed over and sees that a save fails and leaves it byte for byte, so it is not written in place. Another kills a saving process 40 times, some inside a save: the journal was never missing and no record was cut off. That is a killed process, not lost power.

## ADR-020 — Reversible-operation interface

- **Status:** Decided (8 December 2026); GO-031. Amended by ADR-034 (the mark is saved with the next save) and ADR-035 (a target that ends during its change is Skipped).
- **Date:** 8 December 2026
- **Context:** OPTIMIZATION_SAFETY §6.1 fixes the lifecycle of every change: read, record durably, apply, verify, mark, and on restore put back and verify. ADR-019 gave the journal. Modules (GO-033 onwards) must not be able to skip a step, and each must not reimplement the lifecycle.
- **Decision:**
  - **What a module writes.** One `Operation` per kind of change, with a target type (identity and validation data, for example PID and creation time), a state type (compared for verification), and two functions: `read` (check the target is still the same one and read its state, changing nothing) and `write` (set a state).
  - **Who drives the lifecycle.** `operation::apply` does, always in order: read; skip if the target is gone or already in the desired state, recording nothing; record the original and make it durable; write; read back; mark applied (saved with the next save, ADR-034). Restoring goes through `OperationRestorer`, the journal's restorer for that operation, used by Stop, shutdown and recovery alike.
  - **No write without a record.** `write` takes a `Recorded`, a proof whose field is private to the operation module. Only `apply` and the restorer create one, and only for a record already on disk. A module cannot call its own `write` without it. A test checks, inside every write, that a separate reader of the journal file already finds the record.
  - **Failed apply.** If the write fails or verification does not see the desired state, the original is put back at once and verified. Nothing changed: `NotApplied`. Put back: `Restored`. Target gone when the roll back reads it: `NotRestorable`, and the result is Skipped, not Failed (ADR-035). Putting back failed: `RestoreFailed`, reported as needing a restore. This roll back writes even over a value that is neither original nor desired, because this process wrote last.
  - **Restore.** Read first. Target gone: `NotRestorable`. Already the original (a crash before the write, or restored earlier): `Restored` without writing. Neither original nor desired: something else changed it, so nothing is written and the record says so (§6.4). Otherwise write the original and verify. A record this version cannot parse is `NotRestorable`.
  - **Results.** `apply` returns Applied, Skipped (with a reason), Failed, or NeedsRestore, which map to the module outcomes the UI shows.
- **Tested:** 17 unit tests with a fake target: record on disk before every write, no write without a usable journal, nothing recorded when nothing changes, refused and silently ignored writes, a partial write rolled back, a failed roll back left for Restore, recovery after a dropped journal, a record whose change never happened, the target changed or gone, a failed restore retried, an unreadable record, and restorer matching; and, from ADR-034 and ADR-035, a lost `Applied` mark, a restore whose marks were lost, one durable save per apply, and a target that vanishes during the change.
- **Consequences:**
  - If a write half-fails and the roll back also fails, the target holds a value that is neither original nor desired. A later restore cannot tell it from a user's change, so it does not write and the record is `NotRestorable`. For single-value settings such as a priority class or a power scheme this should not occur; modules with multi-part state must make `write` all-or-nothing or say why not.
  - `State` equality is the verification. A module whose read-back legitimately differs from what it wrote (rounding, normalisation) must define equality accordingly.
  - The proof is a type-level guarantee inside this interface. A module could still call a Windows API directly; code review of each module (GO-033 onwards) checks that every system change goes through an `Operation`.

## ADR-021 — Protected-process classification

- **Status:** Decided (8 December 2026); GO-032
- **Date:** 8 December 2026
- **Context:** OPTIMIZATION_SAFETY §3.3 says a protected process is skipped and the reason recorded, and that critical protected components get no user override. Every module that restricts background work (GO-033 onwards) needs one shared answer to "may this process be touched at all", so no module keeps its own list.
- **Decision:**
  - **Crate.** `process-engine` holds the rules, the Windows probes and the classifier. `classify(process, facts, context)` returns `Protected(category, detail)` or `Unprotected`. The detail is a sentence for the skip log, for example `protected (audio): audiodg.exe is on the protected list`.
  - **Fail closed.** A process is `Unprotected` only if everything needed was read and nothing protects it. A missing image path, creation time, session, account, critical flag or protected-process flag, or a failed audio listing, makes it `Protected` as `Unverified`, and the detail says what was missing. Missing context counts the same: if the caller does not know which Windows session is being optimised, or which program is in the foreground (`Foreground::Unknown`, as distinct from `Foreground::Nothing`), every process is unverified.
  - **Order.** First match wins, and every critical check comes before the user's game list, so listing a system component as a game or dependency never weakens its protection. (1) This product, by PID. (2) Protected file names, name prefixes, anti-cheat name endings and folders whose category is critical. (3) The Windows folder, and the kernel's pseudo-processes. (4) Windows says it is critical, or runs as a protected process. (5) Session 0 or a Windows account. (6) The user's game list: the game, its anti-cheat and its other listed dependencies, by file name, running or not. (7) Protected names whose category is not critical (launchers). (8) Started by a running game, at any depth up to 32 parents, checked against PID reuse. (9) Another Windows session. (10) The foreground program. (11) A program with an audio session, idle or active. (12) Anything unverified.
  - **Critical categories, no override.** Windows core, security, audio, display and graphics, input, networking, storage, driver, anti-cheat, this product, and service accounts. **Not critical:** game, game dependency, launcher, foreground, program using audio, other session, unverified. A later UI may let the user release a non-critical protection, never a critical one.
  - **Names and paths.** Matching is by file name or folder and is case-insensitive. Paths are read in NT, Win32, `\?\`, `\??\` and `\SystemRoot` forms, so the same file always gives the same answer. The Windows folder is the one Windows reports (`GetSystemWindowsDirectoryW`), whatever it is called; a top-level folder named `Windows` on any volume also counts, which can only protect more. Names on the list are exact; prefixes need five characters. A name ending in `_eac`, `_eac_eos`, `_be` or `_battleye` is a game client run under anti-cheat and is protected as anti-cheat, whether or not the game is listed.
  - **Audio.** One audio device that cannot be read fails the whole listing, and the error names the device. Skipping it would hide its sessions, and a voice chat on that device would look silent.
  - **Audio is read in the user's session.** The service, as SYSTEM in session 0, does not see the audio sessions of the programs the user runs (found live, 9 December 2026). The UI reads them while the service follows a game and sends them every 2 s (`report_audio`, protocol version 8). A background pass uses a report only if it is at most 6 s old and from the same Windows session as the foreground report; otherwise it waits and logs once that it does. A UI that stops reporting therefore stops new changes rather than letting a program that plays sound be throttled. A pass also stops early when the reported sessions change, as it does for the foreground. Like the foreground report (ADR-018), it is trusted only as far as its sender: any interactive user's process may connect to the pipe, so a program in the user's session could send an empty list in place of the UI's. That only reaches the user's own programs on the fixed list, which such a program could already slow down itself, and every change is still reversed at Stop. The service keeps one report, the latest, so two users reporting at once from different Windows sessions keep replacing each other and the policy mostly waits.
  - **Unprotected is not permission.** It only means nothing here forbids the change. Each module still acts only on targets its own policy names (GO-033 and GO-035).
- **Tested:** 27 unit tests of the rules, paths, facts, audio listing and every step of the order, and a live test that classifies this machine's real process list. The live run (260 processes, unelevated) showed the fail-closed path working: system processes that could not be read were protected as unverified. It also found input and game components missing from the lists (GameInput services, TabTip, Xbox and Epic overlay helpers), which were added.
- **Live check as the service (9 December 2026, M3 review):** a program playing a silent sound, under a listed helper name, was throttled by the installed service, while the same listing run as the user showed it as using audio. Fixed by the UI's audio report above. Live again on the installed service: with no report nothing was changed and the service said it was waiting; with the report, the playing program was skipped as `protected (program using audio)` and only the quiet one was changed; Stop restored both.
- **Review (8 December 2026):** the first version let the game list outrank critical rules, and left processes unprotected when the session or foreground was unknown. Both fixed, with tests. Also fixed: the Windows folder read from Windows instead of assumed, audio errors name the device. A later live run with a game running found its anti-cheat client unprotected when the game was not listed, which added the anti-cheat name endings. On 9 December a test was added that checks every entry of the product owner's protected-process list (ADR-031) at its real path, and checks on the development PC added the ACE anti-cheat folder (service check). HP OMEN utilities, found by the dry run, were added and then removed at the owner's direction (ADR-031).
- **Consequences:**
  - The lists are maintained by hand. A new anti-cheat, launcher or peripheral service that is not listed is still protected when it runs from a Windows or vendor folder, uses an audio session, or is started by a game, but not otherwise. Users can add games and their dependencies in the profile file.
  - Running as the service (SYSTEM) reads more facts than the unelevated live test did, so fewer processes are `Unverified` there. Run as the service in the GO-035 and M3 live tests.
  - Audio protection depends on a running UI. Without one nothing is applied at all, because the foreground is unknown too.
  - Facts are read per classification. A caller that classifies many processes should do so once per session start and again before each change, not cache across minutes.

## ADR-022 — Process priority prototype

- **Status:** Decided (8 December 2026); GO-033
- **Date:** 8 December 2026
- **Context:** The first module that changes another program's behaviour. OPTIMIZATION_SAFETY allows lowering the priority of a verified nonessential task, forbids Realtime, and requires the previous state to be recorded and restored. The backlog asks for narrowly scoped, explicitly approved targets only.
- **Decision:**
  - **One change, one direction.** The module sets Below Normal on a process that is at Normal. A process at any other class (Idle, Above Normal, High) had its priority set on purpose, by the user or the program, and is skipped. Idle is not used: it can starve a process completely. Raising a game to High is a separate decision, to be made after controlled tests (OPTIMIZATION_SAFETY §4).
  - **Realtime is impossible, at every layer.** `PriorityClass` has five values and no Realtime. A journal record that names it cannot be read, so it is never restored. A process found at Realtime is reported as not one this module manages: applying skips it, restoring leaves it. The Windows constant appears once, to refuse it.
  - **Three gates before anything is read or written.** The executable must be on an explicit approved list (by file name), its start time must be known, and `process-engine` must not protect it (ADR-021). Any failing gives a skip with the reason and nothing is recorded. Every skip is logged except "not approved", which applies to most processes and would fill the log on every session.
  - **Identity.** The target is the process ID and creation time. Every read and write opens the process and checks the creation time on that handle, so a reused ID is never touched, and checks it has not exited.
  - **Lifecycle.** `lower_priority` calls `operation::apply` (ADR-020): original recorded, then set, then read back. `ProcessPriority` is registered with recovery in `server::restorers()`, so Stop, shutdown and the start-up recovery undo it even when the module is not active.
  - **Restore does not guess.** If the process has ended, was changed by something else, or is now at Realtime, the record becomes `NotRestorable` with the reason and the process is left as it is.
- **Not decided here:** which processes are approved (GO-035), and when `lower_priority` is called (Start and Stop wiring, GO-035 and GO-037). I/O priority and memory priority are separate changes and are not part of this module.
- **Tested:** 8 tests on real child processes (copies of ping outside the Windows folder): lower, verify and restore; recovery after the service dies; a changed or ended process left alone; Above Normal, High and Idle left alone; unapproved, protected, this product and unidentified processes refused; a reused ID and a missing process never touched; Realtime unrepresentable, unparseable and refused.
- **Consequences:**
  - A program that sets its own priority later is not fought over: restore sees a class that is neither the original nor the one set, and leaves it. Restore cannot tell Below Normal set by someone else during the session from its own, and puts Normal back in that case (M3 review).
  - The module checks the starting class, then `apply` reads it again before recording. A program that changes its own class in the microseconds between has its new class recorded and lowered; it is still restored exactly (M3 review).
  - `ModuleId::ProcessPriority` is added without raising the protocol version, because nothing reports modules to the UI yet. The version must be raised when the service first sends module reports.
  - Not yet run as the service (SYSTEM) on another user's process. The tests use processes of the same user. *Since run as the service (ADR-024).*

## ADR-023 — EcoQoS prototype

- **Status:** Decided (9 December 2026); GO-034
- **Date:** 9 December 2026
- **Context:** OPTIMIZATION_SAFETY §4 allows EcoQoS for clearly non-foreground background work and says it is a scheduling signal, not a core placement. GO-034 asks for the state to be recorded and restored, with no claim of efficiency-core placement.
- **Decision:**
  - **What is changed.** Only the execution-speed part of the process's power-throttling policy, set through `SetProcessInformation(ProcessPowerThrottling)`. It has three states: decided by Windows (default), EcoQoS and HighQoS. The journal records the state by name (`default`, `eco`, `high`).
  - **One direction.** The module sets EcoQoS, and only on a process whose execution speed Windows decides. A process that chose its own, by asking for EcoQoS or HighQoS or through Efficiency mode in Task Manager, is skipped.
  - **Only our bit.** Each write reads the process's throttling masks and writes them back with only the execution-speed bit changed, on the same handle. Other policies, such as ignoring timer resolution, stay as the process set them.
  - **Shared gates.** The approved list, the start-time check and the classifier (ADR-021) now live in `process_target`, used by both the priority and EcoQoS modules, together with the safe process opening of ADR-022. A module states its change as a desired state and a rule for which current states it may start from.
  - **Restore.** Through `OperationRestorer`, registered with recovery: an ended process, or one whose execution speed was changed by something else, is left as it is and the record says why.
  - **No placement claims.** Nothing in the product may say that EcoQoS moves a process to efficiency cores. Windows decides scheduling; on a hybrid CPU it may prefer them, and on other CPUs EcoQoS mainly lowers clock speed for that work.
- **Not decided here:** which processes are approved and when the module runs (GO-035, GO-037).
- **Tested:** 7 tests, 6 of them on real child processes: mark, verify with Windows and restore; recovery after the service dies; a timer-resolution policy kept through apply and restore; EcoQoS and HighQoS chosen by the process left alone; a changed or ended process left alone; unapproved and reused-ID processes never touched. The 8 priority tests pass unchanged on the shared code.
- **Consequences:**
  - Windows may apply EcoQoS on its own to background windows while the state is "decided by Windows". That is not a change by this product, and restore returning to "decided by Windows" lets it continue.
  - Restore cannot tell EcoQoS set by someone else during the session from its own. If the user turns on Efficiency mode for a throttled process during a session, restore resets the execution speed to "decided by Windows" and leaves the Idle priority that Efficiency mode also set (M3 review).
  - Not yet run as the service (SYSTEM) on another user's process. *Since run as the service (ADR-024).*

## ADR-024 — Background-app policy

- **Status:** Decided (9 December 2026); GO-035. The fixed list and its consequences below are superseded by ADR-032, which throttles every unprotected program. The gates, the actions, the toggle, the timing rules and the apply gate stand.
- **Date:** 9 December 2026
- **Context:** GO-033 and GO-034 built two reversible per-process changes with no source of targets. OPTIMIZATION_SAFETY §3 asks for allowlisted actions on verified nonessential work, never killing or suspending, and a recorded reason for every skip. ADR-011 keeps the "Throttle idle apps (EcoQoS)" toggle on by default for narrowly classified targets.
- **Decision:**
  - **A fixed list.** `background::ENTRIES` names background helpers by file name: file sync clients (OneDrive, Dropbox, Google Drive, iCloud, MEGA, Adobe Creative Cloud sync), updaters (Adobe Acrobat, Java), and helpers (Office SDX helper, Creative Cloud helper, Acrobat sync, the widgets news feed). Each entry states what it is and which actions it allows. A test checks that no entry is on a protected list. Users cannot edit the list yet.
  - **Only reversible actions.** `Action` has two values, EcoQoS (ADR-023) and Below Normal priority (ADR-022). A test checks each has a restorer that recovery runs. Nothing ends, suspends or pauses a process; adding such an action needs a new variant, an operation with a restorer, and a review.
  - **The gates still apply.** Being listed only approves the process. It must also have a known start time, not be protected by the classifier (ADR-021), and be in the state the module starts from. Each skip is logged with its reason, and counted.
  - **The user's toggle decides.** `StartSession` carries `throttle_background` (protocol version 6); the UI sends the "Throttle idle apps (EcoQoS)" toggle as it is when Start is pressed. Off means no background change at all. The toggle covers both actions; the label keeps its approved wording.
  - **When it applies.** The session's follow task looks at listed processes as they are seen, already running at Start or started later (ETW), each process once per session. It waits until the UI has reported the foreground and the service has confirmed it, and until the UI has sent a recent audio report (ADR-021). A report that names no process (no window, or one the UI could not read) also waits. A pass checks for a new foreground report before each process and stops if there is one, so the rest are looked at with the new foreground. A process the user switches to is therefore not changed with the old answer; the gap left is the moment between that check and the change. Without a UI reporting the foreground nothing is applied. Journal writes run off the runtime thread.
  - **No change after restore.** A pass holds an apply gate while it changes anything. Stop closes the gate before restoring, which waits for a running pass, so every change a pass made is in the journal before the restore reads it. Lock order: gate, then journal; neither is taken while holding the session state.
  - **Reported as done, not as promised.** Module reports carry processes changed, skipped and failed. The UI says what was changed ("EcoQoS set on 2 background apps, priority lowered on 2 background apps."), or that nothing was turned on, or that nothing needed throttling yet. It does not claim effects the service did not report.
- **Failures:** a change that fails and cannot be put back moves the session to Attention Required, as after a failed start, so the UI asks for Restore instead of claiming the app was left as it was (M3 review).
- **Tested:** unit tests of the list, the actions' restorers, the counts, candidate selection and both changes on a real process under a listed name. Live on the installed service, as SYSTEM: a listed process and the real widgets feed process lowered and set to EcoQoS, reported as 2 changed per module, and restored by Stop; with the service killed mid-session, the restarted service restored all four changes before anything else.
- **Consequences:**
  - A listed process looked at once and skipped (for example, in the foreground at that moment) is not looked at again in that session.
  - A listed process that opens an audio session after it was changed keeps its change until the session ends, as for the foreground below. The listed helpers do not play sound in normal use.
  - A listed process that later comes to the foreground keeps its change until the session ends. The list holds background programs whose windows are rarely opened during play for that reason.
  - The list will need updating as programs are renamed. An entry that no longer matches only means nothing is changed.

## ADR-025 — Power scheme

- **Status:** Decided (9 December 2026); GO-036
- **Date:** 9 December 2026
- **Context:** OPTIMIZATION_SAFETY §5 allows switching to an existing power scheme if the active one is recorded first and AC or battery status is respected. ADR-011 keeps the "Ultimate Performance CPU plan" toggle unwired until its review (GO-038), because that plan must usually be created and turns off more power saving. Windows hides the built-in High performance plan on PCs with modern standby (S0 low power idle), which includes the development PC.
- **Decision:**
  - **One target.** The module only switches to Windows' built-in High performance plan (`8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c`), and only if the plan already exists. It never creates, copies, edits or deletes a plan. Ultimate Performance is refused by the policy check, not only by omission.
  - **Only on AC.** On battery, or when Windows cannot say and the PC has a battery, nothing is changed. A PC without a battery counts as on AC. The source is checked once, at Start.
  - **The user's choice wins.** If the active plan already favours performance, nothing is changed. Windows marks High performance, Ultimate Performance and any copy of them (as `powercfg -duplicatescheme` makes, with a new GUID) with the High performance personality, so the personality decides, not the GUID. If the personality cannot be read, nothing is changed. Restore only puts the recorded plan back while High performance is still active, so a plan the user picks during the session is kept. If the user deletes the recorded plan during the session, restore cannot put it back: the record becomes not restorable, with the reason, and is not retried forever.
  - **Through the journal.** `PowerScheme` ("set_active_scheme") is an ADR-020 operation. The user's plan GUID is recorded before the switch, verified after it, and restored by Stop, shutdown or recovery after a crash.
  - **Off by default and separate.** A new toggle, "High Performance power plan (plugged in)", in the Hardware card defaults to off, because the active plan is a machine-wide setting. `StartSession` carries `high_performance_power` (protocol version 7). The "Ultimate Performance CPU plan" toggle stays unwired.
  - **Reported.** The status shows "High Performance power plan on." only when the switch was made. When it was skipped, the status says the plan was left as it is, and the service log gives the reason.
- **Tested:** 8 tests. Policy: AC, battery and unknown sources; a missing plan; Ultimate refused. On the real machine, with temporary copies of the active plan: the switch records the user's plan and a fresh journal restores it, as after a crash; a plan the user picks meanwhile is kept; a performance plan already active, and a copy with the High performance personality, are left alone; a plan that does not exist is never written; a deleted original plan is reported not restorable. The temporary plans are deleted afterwards.
- **Consequences:**
  - On modern-standby PCs the toggle does nothing and says so. The development PC is one, so the real High performance switch has not been run as the service here.
  - Unplugging during a session does not switch back. The plan returns at Stop. Following AC changes during a session is a possible later change.
  - The active plan is shared with other power tools. A tool that changes it during a session wins, as the user's choice does.
- **Update, 25 December 2026 (an interpretation, not a decision the owner stated):** ADR-026 asked the owner to confirm that a built-in plan's own values do not count as forcing the CPU's minimum state, or else to limit this module to plans with a minimum below 100%. The review gave no recommendation on it, and the owner's yes to the M3 review did not answer it by name. It was read as leaving this ADR as it is: a built-in plan's own values are acceptable, and no check of the minimum state is added. The owner can overrule this.
- **Update, 25 December 2026:** the "Ultimate Performance CPU plan" toggle is removed from the screen in the source (not yet seen on screen), because creating that plan was decided as no-go (ADR-026). The module still refuses to select it.
- **Update, 25 December 2026, later:** the screen of the installed build d6e5b47 has no such toggle. Tests with temporary plans, switched as Start switches, now see the service's own restorers put the user's plan back at Stop and when a service starts with the change still recorded. A unit test shows that on battery or with an unknown source nothing is recorded or switched. The real High performance switch has still never run.

## ADR-026 — Safety review: standby purge, Ultimate Performance plan, disk sleep (GO-038)

- **Status:** Decided by the product owner (25 December 2026): "yes for m3", read as accepting the review's recommendations. Standby purge: no-go. Creating the Ultimate Performance plan: no-go. Disk sleep: conditional go, narrowed to hard disks; its condition is not met, so nothing is built. On the High performance point ADR-025 stands, which is an interpretation (decision below). Review written 9 December 2026.
- **Date:** 9 December 2026
- **Context:** ADR-011 reopened three toggles that PROJECT_GUIDELINE §3.2 and §7.3 and OPTIMIZATION_SAFETY §5 prohibit: "Purge standby RAM on start", "Ultimate Performance CPU plan" and "Disable SSD/HDD sleep states". Each review must record what changes in Windows, the measured benefit, the risks, the saved state and restore path, and a recovery test.
- **Measured benefit, all three:** none measured. The benchmark protocol (TESTING_RELEASE §5) has no harness yet, and the development PC is a laptop with modern standby and only NVMe and USB storage, so it cannot show the disk or plan cases. No item below should be approved on claimed benefit alone.

### 1. Purge standby RAM on start

- **What changes:** the service would call `NtSetSystemInformation` with `SystemMemoryListInformation` and the `MemoryPurgeStandbyList` command. This is an undocumented ntdll interface and needs `SeProfileSingleProcessPrivilege`. Windows drops every cached page on the standby lists: file data and what SysMain prefetched.
- **Benefit:** Windows already counts standby memory as available and gives it to a program that needs memory at no extra cost. Reports of smoother games after purging are anecdotal and mostly from older Windows 10 builds. Nothing here shows a benefit on Windows 11 24H2.
- **Risks:** files the game and Windows need are read from disk again. That means more hard page faults, longer loads, and possibly the stutter the toggle claims to fix. The interface is undocumented and can change in any release.
- **Saved state and restore:** none possible. The cache contents are gone and cannot be put back, and Windows only refills the cache as files are read again. That fails the governing rule (OPTIMIZATION_SAFETY §1) and ADR-011's condition that the original state is saved and restored.
- **Recommendation: no-go.** Remove the toggle. No safe equivalent is proposed, because Windows' own memory management already does this job.

### 2. Ultimate Performance CPU plan

- **What changes:** Windows hides the plan (`e9a42b02-d5df-448d-aa00-03f14749eb61`) on most editions. Using it means creating it, as `powercfg -duplicatescheme` does with `PowerDuplicateScheme`. That adds a new plan the user sees in Control Panel, and then makes it active. Microsoft describes it as removing the micro-latencies of fine-grained power management, for workstations. On the development PC the stored defaults set "Turn off hard disk after" to never on AC and battery, with the battery personality Balanced. Other settings come from the platform's defaults and need `powercfg /query` on test hardware to list.
- **Benefit:** no evidence of a gain for games over High performance, which GO-036 already offers where Windows provides it.
- **Risks:** higher idle power and heat. That can lower boost clocks on thin laptops, and on battery it drains faster. The plan may raise the minimum processor state, which §5 and §7.3 say not to force to 100%. The plan created stays behind after a crash until recovery deletes it.
- **Saved state and restore:** possible, as two journaled changes. "Create plan" is restored by deleting the plan, only if it is the one the service created and is not active. "Set active plan" is restored as in ADR-025. Restore must undo them in reverse order. A recovery test would kill the service after each step and check that the plan list and the active plan match the starting state.
- **Recommendation: no-go for creating the plan.** Replace the toggle with the GO-036 "High Performance power plan (plugged in)" toggle, which uses only a plan Windows already provides. A user who chose Ultimate Performance is already left on it (ADR-025).

### 3. Disable SSD/HDD sleep states

- **What changes:** the plain form is the power setting "Turn off hard disk after" (subgroup `0012ee47-9041-4b5d-9b77-535fba8b1442`, setting `6738e2c4-e8a5-4a42-b16a-e040e769756e`) set to 0, meaning never, in the active plan. On the development PC it is 20 minutes on AC and 15 on battery. Broader forms change AHCI link power management or NVMe power states (APST and idle timeouts). Those are the "generic NVMe/APST modifications" that §3.2 rules out, and they are not proposed.
- **Benefit:** only for rotating disks. A hard disk that has spun down takes seconds to spin up, which shows as a pause when a game on it loads data after the disk has been idle for the timeout. A game that is reading keeps the disk awake, so the case is narrow. For SSDs this setting does little: NVMe power states change in milliseconds and are governed by APST. The toggle's wording, "SSD/HDD", promises more than it can do.
- **Risks:** a little more power and heat while plugged in. No stability risk is known for the plain setting. The broader NVMe and AHCI changes carry the known risks of drives that misbehave in some power states, which is why they stay prohibited.
- **Saved state and restore:** reversible. Read the active plan's AC value with `PowerReadACValueIndex`, journal it, write 0 with `PowerWriteACValueIndex`, and apply it with `PowerSetActiveScheme`. Restore writes the recorded value back, only while the value is still 0. Unlike ADR-025, this edits a value inside the user's plan, so a failed restore leaves the change in that plan until recovery succeeds. A recovery test would kill the service mid-session and check that the value comes back after restart.
- **Recommendation: conditional go, narrowed.** Allowed only as the "Turn off hard disk after" value, on AC, for the session, when the PC has at least one rotating disk. A benchmark must first show a real pause that the change removes. Rename the toggle to describe hard disks only, for example "Keep hard disks spinning during play". Never AHCI or NVMe settings. Without that benchmark, no-go.

### Found during the review

- High performance (GO-036) may itself raise the minimum processor state on some PCs. ADR-011 and §5 allow switching to an existing plan, so ADR-025 stands. But the product owner should confirm that a built-in plan's own values are not "forcing" the setting, or GO-036 should be limited to PCs where the plan's minimum state is below 100%.
- **Decision needed from the product owner:** go or no-go for each of the three items above, and confirmation on the High performance point. Toggles that end as no-go are removed from the UI (ADR-011). *Answered on 25 December 2026, below.*

### Decision, 25 December 2026

The owner answered "yes for m3". It was read as accepting the recommendations above.

| Item | Verdict | What the product does |
|---|---|---|
| 1. Purge standby RAM on start | no-go, because a purge cannot be undone | The toggle is removed |
| 2. Ultimate Performance CPU plan | no-go for creating the plan | The "High Performance power plan (plugged in)" toggle (ADR-025) takes its place, and this toggle is removed |
| 3. Disable SSD/HDD sleep states | conditional go, narrowed as in §3; the condition is not met | Not built. The toggle is renamed "Keep hard disks spinning during play", off, locked and marked "Not available in this version" |

- **The screen changes** in the table are in the source. No test covers them, and they have not been seen on screen.
- **The disk condition** is a benchmark that shows a real pause which the change removes, on a PC with a rotating disk. No benchmark has shown one, and the development PC has only NVMe and USB storage.
- **The service** gains no code for any of the three, and the power module still refuses Ultimate Performance (ADR-025).
- **High performance:** the review made no recommendation on this point, so ADR-025 was left as it is. That is an interpretation of the owner's answer (ADR-025).
- **Update, 25 December 2026, later:** headless UI tests now cover the screen changes: the switches that are there, and the disk switch staying off and locked. The installed build d6e5b47 shows them so.
- **Update, 27 December 2026: re-enabled by the owner.** The owner asked for every disabled switch to be re-enabled and to work, overruling the recommendations above. Built as reversible, journaled session changes, off by default. Unit tests use temporary power plans and test registry keys; nothing has run live yet.
  - **Disk sleep:** "Turn off hard disk after" set to 0 in the active plan's plugged-in value, only on AC, restored only while still 0. The rotating-disk and benchmark conditions are dropped at the owner's request, so on an SSD-only PC it changes the value with no known benefit.

## ADR-027 — WFP engine wrapper and ownership (GO-040)

- **Status:** Decided (9 December 2026); GO-040. First step of M4.
- **Date:** 9 December 2026
- **Context:** Network rules are the riskiest change in the product. A filter that matches too much can cut off the PC, and a cleanup that removes the wrong filter can disable a firewall or a security product. OPTIMIZATION_SAFETY §2.3 asks for a unique provider and sublayer, dynamic sessions, transactions, and no change to unrelated filters. GO-040 asks that only product-owned objects can be enumerated or removed by the module.
- **Decision:**
  - **Crate.** `network-engine`, module `wfp`. The service does not use it yet; GO-041 adds the session manager that holds an engine for the length of a session.
  - **Dynamic session only.** `Engine::open` opens a session with `FWPM_SESSION_FLAG_DYNAMIC`. Windows removes everything the session added when its handle closes, and that includes a crash of the service. Nothing is persistent, so a filter of this product cannot survive a reboot or an uninstall. Beginning a transaction waits at most 5 s (Windows' default is 15 s) while another session holds one, then fails with an error, so a stuck transaction elsewhere cannot hang the service.
  - **Fixed provider and sublayer.** Two keys fixed in the code (`PROVIDER_KEY`, `SUBLAYER_KEY`). `open` registers both in one transaction, so a failure leaves neither. Only one session of this product can hold them. A second `open` while the first lives fails with `AlreadyRegistered` and leaves the first as it was.
  - **Ownership is enforced inside the wrapper.**
    - Every filter comes through `add_filter`, which always sets the provider key and the sublayer. There is no way to pass a provider.
    - Listing asks Windows for this provider's filters only, one layer at a time over the layers the product can add to (Windows refuses an empty layer key), and checks each answer's provider key again.
    - `delete_filter` reads the filter first, inside a transaction, and refuses one that is not this product's with `NotProductOwned`. A key that does not exist gives `NotFound`.
    - `remove_all_filters` removes this product's filters in one transaction, all or none. It leaves the provider and sublayer in place until the session closes.
    - No function takes a raw handle, and none lists or deletes by a caller's provider or key without these checks.
  - **A filter must say what it matches.** `add_filter` refuses a filter with no conditions, because it would match all traffic. Conditions so far: remote port. Application identity comes with GO-043. Actions are Permit and Block. Layers are outbound connect for IPv4 and IPv6.
  - **BFE not running.** `WfpError::is_unavailable` is true when the Base Filtering Engine service is down, so a caller never claims rules are active (ARCHITECTURE §6). `is_access_denied` is true for a caller that is not an administrator.
  - **Sublayer weight.** 0x2000, in the lower half of the range, so rules of security products that use higher weights are evaluated first. It is a starting value. GO-047 tests it against Windows Firewall and third-party products and may change it.
- **Not decided here:** transactions that group several adds (GO-042), application matching (GO-043), which apps are blocked (GO-044), and the emergency path in the UI (GO-046).
- **Tested:** 7 tests. The 5 that touch WFP need administrator rights. Run normally they skip and print why, which looks like a pass, so setting `NETWORK_ENGINE_REQUIRE_ELEVATED=1` makes them fail instead of skip. All 5 passed elevated on the development PC (Windows build 26200) with that variable set. They cover: registration of both objects; a second session refused while the first lives and accepted after it closes; a session's filters gone after it closes; a filter with no conditions refused; and a filter owned by no provider, added next to the product's own, which is not listed, not deleted by `delete_filter` (refused with `NotProductOwned`), not removed by `remove_all_filters`, and still present afterwards. All test filters are Permit filters on one remote port, and they live in a dynamic session, so a crashed test cannot leave a rule behind.
- **Review of its own first run:** the first elevated run found that Windows refuses to list filters with an empty layer key (error `FWP_E_LAYER_NOT_FOUND`). Listing was changed to go layer by layer. The unelevated run had passed, because the tests skip, which is why the environment variable exists.
- **Consequences:**
  - A layer added to `Layer` is listed and cleaned up automatically, because listing walks `Layer::ALL`. A filter this product creates at a layer outside that list would be invisible to it, so there is none.
  - Another WFP client that tags its own filters with this provider key could make them appear as the product's. The key is fixed and published in this repository. Windows does not stop a program from using any provider key, so this is not a security boundary. It protects against mistakes, not against a hostile administrator.
  - Tests that need administrator rights cannot run in a normal CI job. They need an elevated runner (GO-047, GO-073).
- **Update, 25 December 2026, later:** the CI runner is administrator, so these tests run there. The elevated tests also ran on the development PC on the source of build d6e5b47: 30 ran, 29 passed, and the one that failed expected a blocked UDP send to report an error (ADR-030). The remote IPv6 test skipped itself.

## ADR-028 — WFP session manager (GO-041)

- **Status:** Decided (9 December 2026); GO-041.
- **Date:** 9 December 2026
- **Context:** GO-040 made one dynamic WFP session safe to use. A session of the product needs it opened when network rules are first needed and given up when the session ends, and the service must be able to say whether anything of the product is still in WFP afterwards. A crash must leave nothing behind.
- **Decision:**
  - **`NetworkSession`** (`network-engine::session`) holds one `Engine` while a session needs network rules. `start` opens it and does nothing if it is already open. `engine` gives access to add rules. `stop` removes the product's filters, closes the engine and checks the result.
  - **Closing is what releases.** The engine is dynamic, so closing it makes Windows remove everything it added, whatever else failed. `stop` always closes. A failure of the one-by-one removal that comes first changes nothing and is not reported on its own.
  - **Stop checks, it does not assume.** After closing, `stop` reads WFP through `wfp::inventory()` and polls for up to 3 s until nothing of the product is left. The answer is `Released`, `Left(inventory)` (still there, safe to stop again) or `Unverified(problem)` (closed, but WFP could not be read). The service treats the last two as a session that needs Restore, as it does for other modules. `inventory()` opens its own session that adds nothing, so it works while another session holds the provider. This is also the diagnostic record of the product's filters that ARCHITECTURE §6 asks for.
  - **Failures are named.** `start` returns a `Problem`: the Base Filtering Engine service is not running, access denied, another session of this product open, or another Windows error. The first is the case where Windows Firewall is also off, and the product must not claim any rule is active. None of these leaves a rule active, and a failed `start` leaves the session closed.
  - **A crash needs no code.** Windows closes a dead process's engine handle and removes its objects.
- **Not decided here:** when the service opens the session. Nothing needs network rules yet, and opening a WFP session for no reason adds a failure mode, so the service does not use the crate. The first rule that needs it (GO-042 and GO-044) wires `start` into Start and `stop` into Stop, shutdown and recovery, and decides how a `Left` or `Unverified` result shows in the status.
- **Tested:** 14 tests in the crate. 8 need administrator rights, and all passed elevated with `NETWORK_ENGINE_REQUIRE_ELEVATED=1`. New ones cover: filters added to a session are visible from outside it and all gone after `stop`; a second `start` keeps the session; a session cannot open while another holds the provider and can after; and a real crash test. The crash test starts a copy of the test program that opens a session and adds a filter, checks from outside that the filter is listed and that a session of its own is refused, then kills the copy with no clean shutdown. Within 10 s the provider, sublayer and filter are gone and a new session starts clean. The waiting logic of `stop` is tested with fake readings: released after a few reads, stuck, and unreadable. A test that runs only without administrator rights checks that Windows then refuses with access denied, so the `AccessDenied` mapping is real, not assumed (added in review).
- **Review of its own first run:** the first crash test timed out. The child printed its ready line after the test harness's own "test … ... " text, on the same line, so an exact match never saw it. The child now prints a marker and the parent looks for it inside the line.
- **Not tested:** a stopped Base Filtering Engine. Stopping it turns Windows Firewall off, so no test does that. The error mapping is tested with the error codes Windows gives. Also untested: a crash of the installed service while it holds a session, because the service does not hold one yet.
- **Update, 25 December 2026:** the service has held a session since GO-044 (ADR-039), and a crash of the installed service while it held filters has been run (ADR-045). The service was killed, and the WFP export went from 9 references to the product's provider to 0 half a second later. The filters then were those of the update hold (4 updaters, 8 filters), not of the full game-only block. A stopped Base Filtering Engine is still not tried.
- **Note, 25 December 2026:** the decision above says that the service treats `Left` and `Unverified` as a session that needs Restore. The service does not do that (read in the code). It reports the `NetworkRulesLeft` issue, and Stop still ends at Idle when the journal's changes were put back. The app then says that Windows may still hold a network rule and that restarting the PC removes it. This is what ADR-039 describes.
- **Consequences:**
  - `Left` can also be the result when another live copy of the service holds the provider. Only one copy runs, so this is a sign of a leftover or a second install.
  - Tests that kill a process and tests that need administrator rights need an elevated runner (GO-047, GO-073).
- **Update, 25 December 2026, later:** the service of build d6e5b47 was killed mid-session with the full block on (19 program files). No filter of the product was left after the kill or after the service had started again.

## ADR-029 — Filter sets in one transaction (GO-042)

- **Status:** Decided (9 December 2026); GO-042.
- **Date:** 9 December 2026
- **Context:** A network rule is often several filters, for example IPv4 and IPv6, or one per executable. If some go in and others fail, the result is a half-applied policy that nobody chose. OPTIMIZATION_SAFETY §2.3 asks for explicit transactions and a check after applying.
- **Decision:**
  - **`Engine::add_filters`** adds a set in one WFP transaction. If any add fails, the transaction is aborted and none of the set exists. Every filter is checked for conditions before the transaction begins, so a filter that would match everything stops the whole set before anything is added.
  - **Read back after commit.** The set is listed again. If any filter is missing, the rest of the set is removed and the call fails with `NotVerified`. If the read-back itself fails, the whole set is removed and the error returned, because the caller gets no keys to remove it with (fixed in review: the first version left the set active). If that removal also fails, closing the session removes the set. A partial or unknown set is never left active after a call that failed.
  - **`Engine::delete_filters`** removes a set in one transaction. Every key is checked first: one unknown key (`NotFound`) or one filter of another program (`NotProductOwned`) and nothing is removed. A key listed twice is removed once.
  - `add_filter` and `delete_filter` are the same calls with a set of one.
- **Tested:** 3 new elevated tests, 18 in the crate, all passed as administrator with `NETWORK_ENGINE_REQUIRE_ELEVATED=1`. A set of three, IPv4 and IPv6, added and listed whole. A set whose third filter Windows refuses (it reuses the first one's key) leaves neither of the two added before it, and an existing filter is untouched. A set holding a filter with no conditions is refused before anything is added. A removal that includes another program's filter or an unknown key removes nothing, and a whole set with a repeated key is removed.
- **Not tested:** the `NotVerified` path. It needs a committed filter to disappear before the read-back, which no test can arrange safely. Its cleanup uses `delete_filters`, which is tested.
- **Not decided here:** service wiring. Nothing applies network rules yet. GO-044 is the first feature that blocks anything, and it wires `NetworkSession` into Start, Stop, shutdown and recovery.
- **Update, 25 December 2026, later:** the `NotVerified` path is now unit tested. The check after the commit is a function of its own, and tests give it a list with a filter missing, and a list that cannot be read: the set is removed and the call fails. The service is wired (ADR-039).

## ADR-030 — Application identity in filters (GO-043)

- **Status:** Decided (9 December 2026); GO-043.
- **Date:** 9 December 2026
- **Context:** Blocklist Mode restricts named background programs, so a filter must match the program that makes a connection, and only that program. OPTIMIZATION_SAFETY §2.1 and §2.3 ask for application-specific rules over IPv4 and IPv6.
- **Decision:**
  - **`Condition::App(path)`** matches connections made by one program file. The service passes a full path. Windows turns it into the file's app ID (`FwpmGetAppIdFromFileName0`, the device path of the file) and the filter matches `FWPM_CONDITION_ALE_APP_ID` against it. A copy of the same file at another path does not match.
  - **The file must exist.** Windows resolves the path when the filter is built. A path it cannot resolve fails the whole set.
  - **Everything is built before the transaction.** Each filter in a set is checked and converted, app IDs included, before the transaction begins. A missing program or a filter with no conditions stops the set with nothing added.
  - **Both IP versions are separate filters.** An application rule for one program is two filters, `ConnectV4` and `ConnectV6`, added as one set (ADR-029).
- **Not decided here:** which programs may be named. Blocking a shared host such as `svchost.exe`, or anything Windows or a game depends on, is a policy question for GO-044 and GO-045. The classifier (ADR-021) is the starting point. The wrapper matches whatever program it is given.
- **Tested:** 21 tests in the crate, all passed as administrator with `NETWORK_ENGINE_REQUIRE_ELEVATED=1`. The live test copies the test program twice into a temporary folder, opens loopback listeners on IPv4 and IPv6, and adds two Block filters that name one copy and the listeners' ports. That copy could not connect on either IP version. The other copy, the same file at a different path, connected on both, and so did the test process. After `delete_filters` the named copy connected again. The test blocks only that copy on two loopback ports, inside a dynamic session, so it cannot affect anything else. A second test checks that a set with a program path that does not exist adds nothing.
- **Supported matrix covered so far:** outbound TCP over loopback, IPv4 and IPv6, on Windows 11 build 26200. Not yet covered: UDP, connections to other hosts, programs started from a network share or a junction, and programs that are replaced or updated while a rule is active. GO-044 tests real background programs, and GO-047 tests alongside Windows Firewall and third-party products.
- **Update, 25 December 2026:** outbound TCP to a remote IPv4 address, the documentation address 192.0.2.1, has been covered since 13 December (ADR-039). Two elevated tests are now written for more: a UDP send to 192.0.2.1, and a TCP connect over IPv6 to the documentation address 2001:db8::1, which skips on a PC with no IPv6 route. They need administrator rights, so a UAC prompt, and have not been run: a normal test run returns early from them. So UDP and remote IPv6 are still not covered. The IPv6 test also asserts that the rule refuses a UDP send over IPv6.
- **Update, 25 December 2026, later (UDP, IPv6 and short paths):**
  - **The elevated tests ran.** The UDP send to 192.0.2.1 returned success, not the error 10013 the test expected. The test was removed, and the UDP assertion of the IPv6 test with it. The IPv6 test skipped itself, as this PC has no IPv6 route, so **remote IPv6 is still not shown**.
  - **UDP is blocked, without an error.** Live on build d6e5b47, a blocked program asked a DNS server on the local network over IPv4. Its sends reported success and it got no reply, on a socket opened before the session and on new ones. Replies came back after Stop. Windows 11 build 26200 drops the packet; a program cannot tell from the send that it was blocked. Only IPv4 and one server.
  - **Short 8.3 paths.** A program started through a short path keeps the short names in the process list, while Windows matches rules by the long ones. In the current source a rule names the program by its long names (unit tested on the development PC; installed at the end of that day as build 3e32e2e, not run live). The elevated test `a_program_started_by_its_short_path_is_blocked` returns early without administrator rights and ran on CI (Windows Server 2025 runner, 25 December): the process list kept the short names, a rule with the short names did not block the program, and the rule with the long names did. So the gap was real and the fix closes it. Not run on the development PC.

## ADR-031 — Network mode is an allowlist (owner direction)

- **Status:** Direction decided by the product owner (9 December 2026). Design reviewed under GO-048: conditional go (docs/REVIEW_NETWORK_ALLOWLIST.md). The owner accepted every recommendation of that review's section 8 (listed below). Step 1, the computed block list (GO-044), is built (ADR-038, ADR-039) and was run live in the Fortnite lobby on 25 December 2026, not during a match, and through a full Fortnite match on 26 December. Step 2 is not built.
- **Date:** 9 December 2026
- **Context:** ADR-013 made Blocklist Mode the v1 default and gated strict allowlisting behind GO-048. On 9 December the owner said a block list is too complex: while a session runs, the game and the programs Windows needs should keep network access, and other programs should not. They supplied a list of protected Windows processes and services ("Game Optimizer — Protected Windows Processes & Services Whitelist.md").
- **Decision:**
  - **The v1 network mode is an allowlist.** This supersedes ADR-013's "v1 network mode: Blocklist" and the "start with conservative blocklist behaviour" consequence of ADR-004. The GO-048 conditions still apply: opt-in, a warning, a fast restore, and "Game-only internet isolation" off by default (ADR-011).
  - **What Windows needs is covered by scope, not by a list.** No rule names a Windows program or a service. In Step 2 the rules match only programs that run as the user who started the session. Services under their own accounts do not carry the user's SID and are not expected to match (claim c4, to be confirmed by test T3). Per-user services do run as the user and stay online through the Windows-folder rule. In Step 1 each Block names a program file and never one that a service-account or other-session process uses. No service is listed or stopped.
  - **The decision is per program file.** WFP matches files, not processes. A file keeps network access if any of its processes runs from the Windows folder, is in a critical category of the classifier (ADR-021, which includes the VPN clients it knows), is a game or listed dependency on the game list or was started by a running game, is a launcher, or is on the user's keep-online list. A file the classifier could not verify also keeps access. Everything else of the user is blocked. Being in the foreground or playing sound protects a process from throttling, not its network access (D3).
  - **Two steps.** Step 1 is a computed block list: one Block per blocked file, added at Start and as programs start, with the existing wrapper (ADR-027 to ADR-030). Step 2 is strict default-deny: one Block matched to the user's SID, with higher-weight Permits, opt-in after tests T1 to T10 of the review.
  - **The owner's whitelist file.**
    - Its process list is covered by the classifier. A test checks every entry. One gap found on the development PC was added to the lists: the ACE anti-cheat folder (found by the service check). HP OMEN utilities, found by the dry run, were added and then removed at the owner's direction: OMEN Gaming Hub is the optimiser this product replaces, so it is throttled and blocked like any other program.
    - Its Rust helper is not adopted. It fails open when a path is unknown and hardcodes `C:\Windows`.
    - Its service list is kept, corrected, in the review's appendix B, as the reference for any future service feature.
    - Its blanket "EcoQoS and Idle priority for every unknown program" was first not adopted, because OPTIMIZATION_SAFETY §3.2 forbade it. The owner then chose a blanket throttle with the existing reversible actions (ADR-032). Idle priority is still not used.
- **Owner's answers to the review (9 December 2026), all as recommended:**
  - D1: Step 1, the computed block list, comes first. Step 2, strict default-deny, comes later and is opt-in.
  - D2: voice chat (Discord, TeamSpeak, Mumble) is on the keep-online list by default.
  - D3: being in the foreground or playing sound does not keep a program online. The UI lists before Start what will be cut, with a one-click keep-online.
  - D4: the WebView2 runtime stays online. Widgets is blocked.
  - D5: update traffic is limited with the Delivery Optimization cap. The "Pause Windows & app updates" toggle is renamed to "Limit Windows & app updates".
  - D6: users may add programs to the keep-online list.
  - D7: no service is stopped in v1.
- **Consequences:**
  - Windows Update and Delivery Optimization traffic is not reduced, because it is service traffic. The Delivery Optimization cap (research section 6.4) is the supported way to limit it.
  - Voice chat stays online through the default keep-online list (D2). VPN programs the classifier does not know are cut unless the user adds them to that list (GO-045). VPN clients the classifier knows are kept online as its Networking category.
  - The user's own tools, such as the browser, chat and editor, lose network access during a session. The warning must say so.
  - On a PC with several signed-in users, Step 1 blocks a file for everyone until its Blocks also match the user (test T2). Step 2 restricts only the user who started the session.
  - **Update, 25 December 2026:** D5's Delivery Optimization cap is not built. It waits for an elevated check that the setting takes effect on Windows 11 Home without a restart and that reset returns the exact earlier state, and that check has not run. Windows Update is now paused for the session, and the toggle is called "Hold Windows & app updates" (ADR-041). Store app downloads are still not limited.
  - **Update, 25 December 2026, later: the check has run,** elevated. The background download limit was 45% (set by Windows). After `Set-DOPercentageMaxBackgroundBandwidth 20` it read 20% (set by an administrator), with no restart. After the reset it read 45% again, and every `Get-DOConfig` value was as before. Not tested: whether the limit slows a download already running, or Store updates. The cap is still not built; that is the owner's choice (GO-039).
- **Owner, 26 December 2026:** the warning under the switch is removed, although this ADR said the warning must say that the browser and other tools lose the internet. The list before Start still shows the running programs that will.
- **Owner, 26 December 2026, later:** the list before Start is removed too, which changes D3. Start blocks at once, and the game and its anti-cheat are kept online as before. Other apps the user wants online are added under Settings, **Ignore network isolation** (ADR-039). **Consequence:** a program the service does not know to keep, such as a game that is not in the game list and was not started by a launcher, is cut without a warning. It shows in the list during the session.

## ADR-032 — Throttle every unprotected program (owner decision)

- **Status:** Decided by the product owner (9 December 2026). Supersedes ADR-024's fixed list. Reopens OPTIMIZATION_SAFETY §3.2, "No blanket EcoQoS application to all non-game processes". Amended by ADR-033: heirs, programs in use, minimum age, log. ADR-034 halves the journal saves of a pass.
- **Date:** 9 December 2026
- **Context:** On 9 December the owner asked that every program not known to be needed be throttled during a session, as long as Windows stays stable and nothing the game or its anti-cheat uses is touched. The PC's bundled optimiser, HP OMEN Gaming Hub, is one of the programs to throttle, not to protect. OPTIMIZATION_SAFETY §1 and ADR-011 allow a prohibited item to be reopened by an explicit, documented decision. This is that decision.
- **Decision:**
  - **Targets.** Every process in the user's Windows session that the classifier (ADR-021) leaves unprotected. The classifier stays fail-closed. It protects Windows itself and the Windows folder, security, audio, display, input, networking and storage software, drivers, anti-cheat, the game list and its dependencies, programs a running game started, launchers, this product, service accounts, other sessions, and any process it could not verify. Being protected means the policy never changes it. There is no list of programs to throttle.
  - **The program in use is left alone.** The classifier protects the foreground process and processes with an audio session. The policy also skips every other process of the same program file, so a browser's helper processes are not slowed while its window is in use or while it plays sound.
  - **Same actions.** EcoQoS (ADR-023) and Below Normal priority (ADR-022), both journaled and reversible. Idle priority, suspending and ending a process are still not used. The whitelist file's "EcoQoS and Idle priority" is not adopted for that reason: Idle with EcoQoS can starve a program.
  - **Put back when used.** When a throttled program comes to the foreground or opens an audio session, its changes are restored at once through the journal (`Journal::restore`), and it is left alone for the rest of the session. ADR-024's "keeps its change until the session ends" no longer holds.
  - **Exits close their records.** When a throttled process exits, its records are closed straight away (not restorable, the process has ended), so a long session with many short-lived processes does not fill the journal.
  - **Bounded.** At most 384 processes throttled at a time (`background::MAX_THROTTLED`). The journal's limit of open records goes from 256 to 1024, so the policy's 768 records leave the other modules the 256 they had. Reaching the cap is logged, and new processes are left alone until some exit.
  - **Stop stays fast.** A pass takes the apply gate and the journal for one process at a time, so Stop never waits for a whole pass.
  - **Quiet log.** A protected process gets no outcome. It is not counted and not logged, because most processes are protected. Each throttled process is logged once, with each change.
  - **Unchanged from ADR-024.** The "Throttle idle apps (EcoQoS)" toggle decides, on by default (ADR-011). Nothing is applied until the foreground and a fresh audio report are known. A pass stops when either changes. The apply gate and the lock order stand.
- **Removed:** the HP OMEN entries that ADR-031's review had added to the classifier (the `hp` vendor folder and the `hp.omen` and `omencommandcenter` prefixes). A test checks that they are no longer protected.
- **Tested:** unit tests. An unknown program gets both changes and a targeted restore puts both back. A protected process gets no outcome and no record. Candidates skip seen processes, other sessions and programs in use. An audio session in a helper process marks the whole program in use and releases its throttled main process. A process that exits is released. A targeted journal restore touches only the records named. The cap fits the journal. All workspace tests pass.
- **Not yet tested:** that switching to a throttled program feels immediate while a real game runs, which needs the owner's judgment. The first pass over about 90 targets was measured on 11 December with the previous build (about 10 seconds for 115 programs, see ADR-034).
- **Consequences:**
  - The user's own tools, such as the browser, chat and editor, run slower during a session until the user switches to them. This is the owner's intent.
  - A program the classifier does not know but that a game needs, such as an overlay or a mod tool outside the game's folder and not started by the game, is throttled unless the user adds it to the game's dependencies. Slower, not stopped.
  - Each throttled process costs up to four journal saves at Start. With about 90 targets on the development PC that is a few seconds of disk writes, off the runtime thread. ADR-034 halves that, to one save per record, and puts back a whole release in one save. Batching a process's two records into one save is a possible later change.
  - A downgrade to a build with the old limit of 256 cannot load a journal holding more than 320 records. It reports the journal unusable instead of guessing.

## ADR-033 — Inherited priority, programs in use, and short-lived processes

- **Status:** Decided (10 December 2026). Amends ADR-032 after its first live run.
- **Date:** 10 December 2026
- **Context:** The first live run of ADR-032 (session 5, Rise of Nations, 33 minutes) restored all 52 open changes at Stop with no failures. It also showed four faults:
  - Windows gives a new process its creator's priority class when that class is Below Normal or Idle. Children of throttled shells came up at Below Normal. The priority module skipped them as "set on purpose", so they were never recorded, and 13 stayed at Below Normal after Stop.
  - Tools started and ended processes many times a second, such as `sleep`, `cut` and `timeout` from shell scripts. The policy throttled 105 of them, each costing up to four journal saves.
  - Helpers of the program in use, such as the terminal and web views it started, were throttled because their program file differs from the one in the foreground.
  - "Not restorable" lines in the log gave no reason, and protected processes were not counted, which OPTIMIZATION_SAFETY §3.3 asks for.
- **Decision:**
  - **Heirs.** The session remembers which processes it lowered and when (`background::Lowered`). A process started by one of them while it was lowered is a heir. The parent is checked by ID and start time, so a reused ID is not taken for a lowered parent. A heir found at Below Normal gets a journal record that says Normal before and Below Normal after, made without writing anything (`operation::adopt`). Stop and recovery then put it back to Normal like any other change.
  - **A heir that is protected or in use is put back at once.** It is recorded, then restored to Normal. If the service cannot set its priority, nothing is recorded. A game started by a throttled program therefore runs at Normal.
  - **Other heirs stay throttled.** They also get EcoQoS, and their own children count as heirs.
  - **Programs in use include what they started.** In use now covers every process started, directly or not, by a process of the program in the foreground or with an audio session. Such processes are not throttled, and are put back if they were.
  - **Minimum age.** A process is looked at once it has run for 10 s (`background::MIN_AGE_SECS`). A heir in use is looked at whatever its age, so its priority is put back straight away.
  - **Log.** Each pass logs how many protected processes it left alone, by category. "Not restorable" and "restore failed" lines give the reason.
  - **Options locked during a session.** The UI's option switches are locked from Start until the session is Idle again. The options are sent with Start, so a switch changed later would show a state the session does not run with.
  - **Label.** "Pause Windows & app updates" is renamed "Limit Windows & app updates" (D5, ADR-031). It is still not wired.
- **Guessing:** a heir at Below Normal is assumed to have inherited it. A program can also ask for Below Normal when it starts a process. In that case Stop sets that process to Normal, which the program did not ask for. The cost is a helper running at Normal priority. The alternative leaves heirs at Below Normal after every session.
- **Not covered:** a heir that is protected or in use, and that its lowered parent started and that ended within 10 s, is not recorded. It ends on its own. A heir of a heir put back at once is not tracked.
- **Tested:** unit tests. Heirs by start time, including a parent put back before the child started and a reused parent ID. A heir in use is a candidate whatever its age, and a non-heir in use never is. A heir in use is put back to Normal at once with no open record. A heir left to run is recorded without a write, and restoring puts it back to Normal. A heir at Normal is lowered as usual. Processes started by the program in use are in use and are released. Young processes are skipped. All workspace tests pass.
- **Seen on screen (11 December):** a session was started through the service's pipe with every option off, so nothing on the machine was changed, and the real UI was captured. The pill read Active and a note read "Locked while optimisation runs. Stop it to change these." The switches of the Background and Hardware cards were dimmed. Clicks posted onto two locked Hardware switches changed nothing. The same click at idle flipped a switch, and a second click put it back. After Stop the note was gone and the switches were free. The Background card shows "Limit Windows & app updates". Not seen: a click on the real Start button, which would apply the UI's own options to the machine.
- **Consequences:** Fewer journal writes, because short-lived tools are never touched. The 10 s wait means a new background program runs unthrottled for up to 15 s: the age plus the 5 s check interval.
- **Update, 25 December 2026 (heirs at Stop, at the cap and after a crash):** three gaps could leave a heir at Below Normal after a session. A heir that no pass had looked at when the session ended, for example one younger than 10 s, was never recorded. At the cap of 384 throttled processes, a heir was neither recorded nor put back (ADR-034, Not done). A third case was a crash of the service, after which only recorded heirs were put back. The changes are in source and not installed.
  - **When a session is restored** (Stop, the restore after the game exits, or service shutdown), the service first restores the journal. It then reads the process list, up to three times, and puts back to Normal every process it can trace as having inherited Below Normal, that no pass had recorded and whose priority it is allowed to set, protected ones included. Each is recorded before it is changed.
  - **At the cap,** heirs are still looked at, and are put back to Normal instead of throttled.
  - **A heir that is put back is remembered,** so what it started is recognised too. This replaces "A heir of a heir put back at once is not tracked" above.
  - **When a service starts after one that did not stop its session,** for example after a crash, it notes which programs the journal still lists as lowered, restores the journal, and then makes the same sweep.
  - Only a program that is still running counts in that note. One that has ended is left out, because its process ID may since have been another program's.
  - **Not found after a crash:** the service knows only the programs whose priority record is still open. A child of a program whose record had already been closed is not found, for example one put back during the session or closed because it had exited.
  - A child of a program that had exited before the service started again is not found.
  - Nor is a program that a heir had started before the service recorded that heir, if no pass had recorded the program itself.
  - **Not found at all:** what a heir started is not recognised if that heir ended before any pass or sweep reached it.
  - **Tests:** unit tests for the heirs at Stop, a chain of heirs, the cap and a service that starts again pass. No test uses a protected heir. Of the limits above, a test shows the exited program; the others come from reading the code. None of this has run live.
- **Update, 25 December 2026, later (run live on build d6e5b47, no game):**
  - At Stop, a child that was born Below Normal and that no pass had recorded was put back ("put back 1 process(es) that inherited Below Normal and no pass had recorded"). Parent and child ended at Normal.
  - The service was killed mid-session just after a throttled program started a child. The restarted service's sweep put the child back, and parent and child ended at Normal.
  - A unit test shows that a program started by one in EcoQoS does not inherit EcoQoS, so looking by priority alone is enough.
  - Not run live: the cap of 384, and a chain of heirs.
- **Owner, 26 December 2026:** accepted as a limit that in rare cases a program started by a throttled one keeps Below Normal until it is closed.

## ADR-034 — Fewer journal saves at Start and Stop

- **Status:** Decided by the product owner (11 December 2026), implemented and tested live. Proposed on 10 December, reviewed and corrected on 11 December. Amends ADR-019, ADR-020 and ADR-032. ADR-035 and ADR-036 came out of the same work and were decided with it.
- **Date:** 10 December 2026
- **Context:** The second live run of ADR-032 (session 7, Fortnite) showed the journal's cost at the two busiest moments. The service log gives:
  - At Start, the first pass changed 58 programs with 106 records within two seconds (54 programs in the first second). A record cost two saves, one before the change and one for the mark: about 212 saves. A save writes the whole file, flushes it, renames it over the old one and flushes again. The old build did not time a save, so what one cost on that run is not known.
  - When the user switched windows, one release put back 36 programs with 72 records in one second, 72 saves. The log has whole seconds only.
  - The minimum age of ADR-033 cannot spread the burst at Start, because every program already running is old enough.
  - The owner saw freezes of about a second when switching windows and when sound started. The saves are a possible cause. That is a hypothesis, not a measurement: the disk counters taken for this ADR (below) show a disk that was busy with small writes and never saturated, and the same PC runs with about 99 percent of its 15.2 GB of memory in use even with no game test running. Memory pressure is the likelier cause of the stutter in that run. The saves are reduced here because they are a cost the policy can control, not because they were shown to be the cause.
  - A baseline of the previous build, from the live test of 11 December (30 test programs, one parent with 24 children, a program named like a launcher helper and a test game, beside about 60 to 90 programs of the owner's session): the first pass changed 115 programs, wrote 557 log lines and ran about 10 seconds from the first to the last throttling line. Releasing the 26 programs of the parent started 298 ms after the report. Stop restored in 787 ms. The system-wide disk counters show writes peaking at 574 per second at Start, 979 per second at the release and 894 per second at Stop, The disk was busy for at most 10 percent of any second, with an average write time of at most 1.6 ms and a queue of at most one.
- **Decision:**
  - **Only the record is durable.** `Journal::begin` still saves before anything is changed, exactly as before (OPTIMIZATION_SAFETY §6.1, steps 3 and 4). The later mark from `Recorded` to `Applied` is not saved on its own. It is held in memory and goes to disk with the next save: the next record's `begin`, a restore, or the flush at the end of a pass and after the power plan at Start. Recovery treats `Recorded` like `Applied` (ADR-019) and decides from the live target, so a mark that never reached the disk changes nothing. Memory is never ahead of the disk except for an `Applied` mark held only in memory.
  - **One save per restore call.** `Journal::restore` still asks the restorer for each record in turn, newest first, but it saves the new statuses once, after the last. A release of 72 records is one save, and so is Stop. If that save fails, memory stays as it was and every record of the call stays incomplete. Stop then reports that not everything was restored, and Restore tries again. It writes nothing, because the targets are already back.
  - **Not deferred:** the record of the original before a change, and the statuses written when an apply fails and is rolled back. Those keep their own save. They are rare.
  - **A rest after each program that cost journal writes.** The pass waits twice as long as that program's saves took, at least 5 ms and at most 250 ms, before the next one (`background::Pacing`). While one program's saves take between 2.5 and 125 ms, that keeps the saves to about a third of the pass's time. The rest holds no lock and is cut into 10 ms slices. It ends at once when the foreground or the audio sessions change or the session stops, so Stop and putting a program back never wait for it. There is no setting for it: it is removed by changing `Pacing::DEFAULT`.
  - **Measurable.** `Journal::stats` counts saves, bytes and the time the saves took. Each pass, release, restore and startup recovery logs its saves, their time, the size written and the elapsed time of the call. A release also says how many records were closed because the program had ended.
- **Not done:**
  - An append-only journal file. It would remove most saves, but it changes the format of the file that recovery depends on, and it saves the flushes only if records of process changes may be written without one, which OPTIMIZATION_SAFETY §6.1 does not allow. It is worth revisiting only if the new log lines show the disk is still disturbed.
  - Recording both changes of a program in one save. It needs the apply path split in two, and the original would be read a little earlier than it is written.
  - Saving the records of a whole pass at once. That would read each original seconds before it is written, so a restore could put back a stale value, which is a guess.
  - Spreading a pass over several turns of the follow task, with a budget of saves or time per turn. The simple rest is expected to give most of the benefit, to be checked against the new log lines.
  - A heir that is neither put back nor recorded once the cap of 384 is reached. This predates this ADR and is its own change. *25 December 2026: changed in source (ADR-033, update), unit tested, not run live.*
- **Tested:** 22 new tests and one new crash child, and the existing ones still pass.
  - Journal: a lazy mark is not saved until the next save; a flush saves it and costs nothing when there is none; a journal dropped after a lazy mark loses only the mark; a later save keeps an earlier lazy mark through a crash; a restore call makes one save however many records it closes; a restore that cannot be saved leaves every record incomplete; a restorer that panics mid-batch changes nothing on disk or in memory; a child killed at six points (after the record, after the change, after the lazy mark, after the flush, after an immediate mark, during the restore) and inside a batch restore; memory is never ahead of the disk except for a lazy status; a journal at every limit still fits and loads; the statistics count only saves that worked, including a time above zero.
  - Operation: a lost `Applied` mark does not weaken recovery; a restore whose marks were lost is repeated without writing; a target changed or removed after a lost restore is left alone; an apply makes one durable save and a rolled back one two.
  - Service, on real harmless processes: a pass over three programs makes seven saves (the old build made twelve) and a restore of the six records one; the rest ends at once on a foreground change or the end of the session; closing the gate during a rest does not wait for it; a release is one save and is refused once the gate is closed; a pass stops when the foreground or the audio changes during a rest, and what it did is saved; the rest follows the measured time of the saves and is zero without pacing; the rest after a program scales with its disk time and is bounded.
  - Live on the installed service (service build 5119D30B, Fortnite, 11 December, about 18 minutes, ended by a Stop from the UI). Read from the service log and system counters, with no handle opened on the game or its anti-cheat:
    - **First pass:** 123 programs looked at, 52 changed, 97 saves taking 408 ms in all (about 4 ms each), 3099 KiB written, 827 ms of rest, 1389 ms from start to end. The rest is the rule's twice the time of the saves. The earlier Fortnite run (session 7, previous build) made about 212 saves for 58 programs. The 10 second baseline above is not a like for like comparison, because that test had a parent with 24 children and 30 test programs.
    - **Release at a window switch:** 71 of 71 changes put back in one save (4 ms, 25 KiB, 47 ms in all). Session 7 needed 72 saves for 72 records.
    - **Stop:** 25 changes put back in one save (2 ms, 19 KiB), 13 ms in all, 0 not restorable, 0 failed.
    - **Programs that exited before their release:** many, each closed as not restorable with one save of 2 to 6 ms and no failure. Most were short-lived helpers of the monitoring scripts run beside the game.
    - **Warnings and errors:** none in the session. Nothing from Epic or Fortnite was throttled.
    - **System counters, the two five-minute windows reported:** lowest available memory 509 MB, then 1030 MB. Paging peaked at 30,075 pages per second in the first window and 9,839 in the second. Disk time peaked at 33 percent and latency at 6.9 ms. Memory, not the journal, is still the likelier cause of any stutter.
    - **Not tested in this run:** the automatic restore after the game exits, because the session was stopped by hand first. It was seen in the Apex run and the scenario run below.
  - Live, the same scenario as the baseline, on the same build (11 December, after the Apex session, 0 failed checks). It starts 30 background programs, a launcher-named program, a test game and a parent with 24 children, beside 125 readable processes of the owner's session. The owner's session differs from the baseline's, so the figures are close but not identical.
    - **First pass:** 200 programs looked at, 97 changed, 184 saves taking 420 ms, 867 ms of rest, 1459 ms in all. The first and last throttling lines are about 1 s apart (baseline: about 10 s). It wrote 484 log lines (baseline: 557). The launcher-named program and the test game were left alone.
    - **The terminal comes into use:** the first release line came 105 ms after the report (baseline: 298 ms). The release put back 52 changes, 26 programs, in one save of 4 ms and 23 ms in all.
    - **Stop:** 32 changes put back in one save, 12 ms in all (baseline: 787 ms), and the state was Idle 18 ms after the command. No program differed from before the session. Three programs of the owner's were at Below Normal before the run and after it.
    - **Automatic restore:** the test game was killed. The session restored itself after 31 s ("closed for 30 s"), with 30 changes put back, 0 failed, 26 ms in all.
    - **A window switch to VS Code during the run** put back 51 programs, 101 changes, in one save of 2 ms, 38 ms in all. The list held Code.exe, OpenConsole.exe, claude.exe and the 30 test programs, which fits ADR-033 sparing what the program in use started. It was inferred from the log, not traced.
    - **Warnings and errors:** none.
  - Live crash recovery (elevated, same build): 40 test programs and a game, the service killed with 21 programs throttled and the first pass still going. The service control manager restarted it after 5.6 s, and startup recovery put back 30 changes in one save of 1 ms, 8 ms in all. No test program stayed throttled, no program differed from before, there were no warnings or errors, and the new instance reported Idle. The test programs and the game list were cleaned up.
- **Consequences:**
  - A lost mark is visible only in the journal file, where the newest record of a pass may say `Recorded` until the next save. Nothing may tell `Recorded` and `Applied` apart.
  - A crash or panic inside one restore call loses the marks of that call instead of one record's. Recovery then repeats the restore, which reads each target first and writes nothing for one that is already back. The only case it cannot tell apart is another program setting exactly the value this session had set, in the gap between the restore and the next recovery. That risk existed before (ADR-022, ADR-023). The gap is now one restore call: the restorer calls for its records plus one save. It has not been measured, and the new log lines give the elapsed time.
  - If the final flush of a save fails after the rename, the disk can be a step ahead of memory. That is harmless, because recovery decides from the live target.
  - A first pass takes longer because of the rests. By the rule above, on a disk where a save takes 4 to 5 ms, the pass is expected to take about one and a half times as long. That is an estimate from the rule, not a measurement, and on a faster disk the 5 ms minimum makes it relatively longer. A new background program is throttled correspondingly later. The numbers of the rest are guesses to tune from the new log lines.
  - The durable floor stays: one save per record, about 106 for a pass over 58 programs. If the live log shows that is still too much, the next steps are recording a program's two changes in one save, or the log file, which need a decision.

## ADR-035 — A program that exits during its change is Skipped, not Failed

- **Status:** Decided by the product owner (11 December 2026), implemented. Proposed on 10 December, reviewed and corrected on 11 December. Amends ADR-020.
- **Date:** 10 December 2026
- **Context:** In the Fortnite run, programs that exited between being picked and being changed were counted as Failed ("the process has ended") although nothing was wrong, and logged as warnings.
- **Decision:**
  - **Skipped when the target is gone.** If the write or the read back reports that the target ended, the apply logs it at INFO, and the roll back reads the target again. If the target is still gone, the record is closed as `NotRestorable` (saved at once) and the result is Skipped with the reason. Skipped means nothing was changed that needs putting back. Usually nothing was recorded either. In this case a record exists, closed.
  - **Still Failed:** a change that is refused, silently ignored or half written, and a target reported gone at the write that the roll back then finds in place. The last case logs a warning after all.
- **Tested:** `a_target_that_vanishes_during_the_change_is_skipped_and_its_record_closed`, on a fake target that vanishes during the write, and the existing tests of refused, ignored and partly written changes, which still end Failed or NotApplied.
- **Consequences:**
  - The UI and the log count a program that exits mid-change as Skipped. A real failure stays visible.
  - The result Skipped now covers one case with a record. A reader of the journal sees a `NotRestorable` record for it.

## ADR-036 — Protect the Fortnite and Steam helper programs by name

- **Status:** Decided by the product owner (11 December 2026), implemented. Proposed on 10 December, reviewed and corrected on 11 December. Amends the protected lists of ADR-021 and, through them, ADR-032.
- **Date:** 10 December 2026
- **Context:** In the Fortnite run the policy throttled `FortniteLauncher.exe`, `FortniteBootstrapper.exe` and `CrashReportClient.exe` beside the game. The first two are the game's own launch stubs, and the owner expected them protected. A review of the first version of this list on 11 December found that most of its names had no evidence on this PC, one was wrong, and one would have exempted every Unreal program.
- **Decision:** These names are protected, each with the evidence that it exists and runs on the development PC:
  - `fortnitelauncher.exe`, `fortnitebootstrapper.exe` (launcher) and `crashreportclient.exe` (game dependency, not critical, so the game list outranks it): throttled in the live run. The crash reporter is shared by Unreal software, idles until a crash, and slowing it saves nothing.
  - `beservice_fn.exe` (anti-cheat): the BattlEye service of Fortnite, in `Common Files\BattlEye`. That folder is already protected, so the name matters only for a copy elsewhere.
  - `epiconlineserviceshost.exe` and `epiconlineservicesuihelper.exe` (launcher): in the log of the Epic Online Services installer on this PC.
  - `gameoverlayui64.exe` (launcher): Steam starts it for each game and leaves it until the game exits, as Steam's own log shows. The Steam folder has no 32-bit overlay file.
- **Not listed:**
  - `UnrealCEFSubProcess.exe`: the web view of every Unreal program, not one launcher. The helper of the running game is protected already as a process the game started (ADR-021), and the rest are left to the policy.
  - `EpicOnlineServicesInstallHelper.exe`: an installer helper that runs as SYSTEM, which is protected already, and not during a game.
  - The helpers of the Riot, Battle.net, GOG, EA, Ubisoft, Rockstar and Xbox launchers. None is installed on this PC, so no name could be checked, and a wrong name fails without a sign (the first version listed the wrong Steam file). A name is added when a live run shows it throttled beside a game.
- **Tested:** `the_epic_and_fortnite_helpers_are_protected`; `steams_overlay_is_protected_under_the_name_it_runs_with`, through the whole classifier with the path from Steam's log; `what_the_live_run_throttled_beside_fortnite_is_now_protected`, which separates the three names the run throttled from the files that were protected before; and `general_purpose_names_and_games_are_not_listed`, which now also pins the names above that are left out.
- **Consequences:**
  - A by-name entry also decides network access from GO-044 on: ADR-031 keeps launchers and critical categories online. So a wrong entry now costs more than a missed optimisation, and `rules.rs` says so. The owner decided on 11 December that crash handlers and installer helpers keep network access (ADR-038).
  - A launcher not named here still has its helpers throttled. That is the blanket policy of ADR-032, and the log shows which ones.

## ADR-037 — Follow processes by reading the list when Windows refuses the trace

- **Status:** Decided by the product owner (11 December 2026), implemented and tested live. Amends GO-020 and ADR-024.
- **Date:** 11 December 2026
- **Context:** In session 14 the owner played Apex Legends. At Start the service's ETW session was refused with "Access is denied", although the service runs as LocalSystem, which may start one. Without the trace the session had no game detection: nothing was throttled, and nothing would have been restored when the game closed. A test session at 01:18, with Apex and `EAAntiCheat.GameService.exe` running, was refused the same way. Three test sessions at 00:50 to 00:52, before Apex started, got the trace. No running session used the name. At 01:34, after Apex and its anti-cheat had exited, the same test got the trace. So the refusal comes with that game or its anti-cheat. Which of them refuses it, and how, is not known. The log's hint said the service needed administrator rights, which was wrong for the service.
- **Decision:**
  - **Fallback.** If the trace cannot start, the session logs a warning and follows processes by reading the process list every 2 s (`POLL_INTERVAL`). Each read lists every process and opens it for its name and start time, as Task Manager does. The tracker is reconciled with the list, so starts and exits are seen within 2 s instead of at once. Game detection, the background policy and the automatic restore then work as with the trace.
  - **A trace that stops during a session** is replaced the same way, instead of ending game detection.
  - **The hint** for "Access is denied" now says that another program can refuse the trace.
  - `DetectionUnavailable` is now reported only when the first process list cannot be read.
- **Not done:** retrying the trace during a session, for example after the game exits.
- **Tested:** `reading_the_process_list_finds_starts_and_exits` on a real harmless process; the tests of a trace that stops now expect the session to keep following.
  - Live, Fortnite (11 December): Windows gave the trace, so the fallback was not used.
  - Live, Apex Legends (11 December, session 12, over an hour, service build 5119D30B): Windows refused the trace again ("Access is denied") with Apex and its anti-cheat running, so the refusal has now been seen in three sessions of the installed service, each with this pair running, and in none without it. Which of the two refuses it is still not known. The session logged the warning and followed by reading the list. It found the game and went Active, and the first pass looked at 113 programs and changed 50, with 89 saves in 1480 ms, close to the Fortnite run's 123 programs and 1389 ms. Every release was one save with none failed. There were no warnings or errors apart from the expected one. The session restored itself 30 s after Apex closed ("r5apex_dx12 closed for 30 s"), with 25 changes put back, 0 failed, 11 ms in all.
- **Consequences:**
  - A game or a background program is seen up to 2 s later than with the trace. A program that starts and ends within 2 s is never seen. The background policy waits 10 s before it looks at a program anyway (ADR-033).
  - Each read opens every process once. That is a small cost every 2 s, and only while a session runs without the trace.

## ADR-038 — Which program files keep network access (GO-044 step 1, first part)

- **Status:** Decided by the product owner (11 December 2026): crash reporters and installers keep network access. The rest applies ADR-031 and its answers D2 to D4. First implemented as a plan only. The blocking that uses the plan is in ADR-039 and was run live in the Fortnite lobby on 25 December 2026.
- **Date:** 12 December 2026
- **Context:** GO-044 step 1 blocks, during a session, every program file of the user that is not kept online (ADR-031). ADR-036 left one question for the owner before GO-044: whether crash handlers and installer helpers keep network access. On 11 December the owner answered yes. The first part of step 1 works out the decision for each file and changes nothing, so the list can be reviewed on a real PC before any rule exists.
- **Decision:**
  - **Per program file** (`process_engine::network`). Windows' filtering platform matches files, so a file keeps network access if any process that runs it keeps it online. A file that a service or another Windows session also runs is therefore never blocked.
  - **The classifier decides first, without the program in use.** It is asked with no foreground program and no audio sessions (D3). Every category it protects keeps the file online: the Windows folder, the critical categories (which include the VPN clients it knows), games, their dependencies and the programs they started, launchers, other sessions and anything it could not verify.
  - **Then the built-in keep-online names:** the WebView2 runtime (D4) and voice chat (D2): `discord.exe`, `discordptb.exe`, `discordcanary.exe`, `teamspeak.exe`, `ts3client_win64.exe`, `ts3client_win32.exe`, `mumble.exe`. Only Discord was seen on the development PC. A wrong voice-chat name only leaves that program blocked.
  - **Then crash reporters and installers, by name** (the owner's answer). A file name containing `crashhandler`, `crash_handler`, `crashpad`, `crashreport`, `errorreporter`, `setup`, `installer`, `installhelper` or `unins`, or an image ending in `.tmp` (Inno Setup's copy of its installer). The first live plan blocked `redengineerrorreporter.exe` and a running VS Code installer, and kept `bravecrashhandler.exe` only because it could not be read unelevated. A bare `install` is not used, because it would also keep `omeninstallmonitor.exe` online, and OMEN is blocked like any other program (ADR-031).
  - **Then the user's names** (D6). The list can be added to in code. Storing and editing it is GO-045.
  - **Everything else of the user is to be blocked.**
- **Not done here:** any filter, the network session's wiring into Start, Stop, shutdown and recovery, the option in `StartSession`, the decision for programs that start during a session, and the list in the UI before Start. Those are the next parts of GO-044.
- **Tested:** unit tests in `network.rs`: an ordinary program is blocked; the program in use and a program playing sound are blocked (D3); an unknown foreground or audio list keeps nothing online; games, their dependencies, programs they started and launchers stay online; the Windows folder, services, other sessions, known VPN clients and this product stay online; anything unverified stays online, including everything when the session being optimised is unknown; voice chat, WebView2 and crash reporters stay online; crash reporters and installers stay online by name while `omeninstallmonitor.exe` is blocked; a user's name keeps its program online; a file is blocked only if no process keeps it online; the built-in names are not on the protected lists, so they are still throttled. A live test (`tests/live_network.rs`) works out the plan for the real process list and checks that this product, the Windows folder and every file run outside the user's session are kept online, and that nothing is blocked without its facts read.
- **Live plan on the development PC (12 December, unelevated, with an empty game list, before the crash reporter and installer names were added):** 292 processes, 151 program files, 124 kept online and 27 to be blocked. Blocked were, among others, Brave, VS Code, the Claude client, the terminal and Git Bash tools, Widgets, OMEN's background programs and Cyberpunk 2077, which is not in the game list. Read unelevated, many system programs are kept as unverified. As the service, they are protected by their account instead.
- **Live plan again, after the names were added (12 December, after an Apex session, same conditions):** 220 processes, 130 program files, 110 kept online and 20 to be blocked: Git Bash tools, Cargo, the Claude client, VS Code, Codex, Copilot, the terminal, Widgets and the Start feed, OMEN's background programs including `omeninstallmonitor.exe`, and a few small helpers. No crash reporter or installer was running, so the names are covered by the unit tests only.
- **Consequences:**
  - The user's own tools lose network access during a session, as ADR-031 says. On the development PC that includes the editor and the Claude client, so blocking is tested only on test programs until the owner agrees to a real run.
  - A game that is not in the game list loses network access. The list before Start (GO-044) has to make that plain.
  - A file name that contains `setup` or `installer` keeps any program online. That is the safe way to be wrong for this purpose.
- **Update, 25 December 2026:** the parts listed under "Not done here" were built with GO-044 to GO-046 (ADR-039). The live run that day found that a process which could not be read could lift a block (ADR-039). In source, the plan now marks such a process apart: it still keeps its file online, but it lifts a block already in place only if the same process is unread again on the next update and a fresh list of the processes still has it. This is unit tested with fake rules, not run live.

## ADR-039 — How a session blocks the network (GO-044 to GO-047, protocol 9)

- **Status:** Implemented. Unit tests and the elevated engine tests passed (13 December 2026). Run live with the block on in the Fortnite lobby on 25 December 2026 (installed build dcfac37, protocol 10), not during a match. *A full match followed on 26 December (update at the end).* That run found a bug. A fix for it and a check that Windows still lists the rules are in source, with protocol 11. They are unit tested with fake rules and are not installed (update below). *Later that day build d6e5b47, which has them, was installed and run live with no game; the changes made after that build were installed at the end of that day as build 3e32e2e and not run live (updates at the end).*
- **Date:** 12 December 2026
- **Context:** ADR-038 works out which program files keep network access. This ADR records how the service applies that plan during a session, how the user sees and changes it, and how it is undone. It follows ADR-031 and the owner's answers D1 to D7.
- **Decision:**
  - **Off unless the user turns it on.** "Game-only internet isolation" is off by default (ADR-011). When it is on, Start first asks the service for a preview and shows the programs that would lose the internet (D3). Nothing is blocked until the user confirms.
  - **One pair of rules per blocked file.** Each blocked program file gets one Block at the IPv4 connect layer and one at the IPv6 connect layer, added together or not at all. A rule names the file by its native path (`\Device\HarddiskVolume3\...`), the form the process list gives, so the service does not have to open the file. The app ID is the lowercase path; a unit test shows it equals what Windows makes for the same file.
  - **Only connections that leave the PC.** Each rule also requires that the connection is not to a loopback address or to one of this PC's own addresses. A program still reaches its own helpers on the PC.
  - **New programs within 2 seconds.** While the session follows processes, the service brings the rules in line every 2 seconds. A program that starts in between may connect out for up to that long. A file that a protected process starts to run, such as a program the game started, gets its block lifted then.
  - **Blocked stays blocked.** A blocked file stays blocked after its program exits, until the session ends, so restarting a program does not get it through.
  - **Keep online with one click (D3, D6).** The preview and the in-session list have a Keep online button for each program. It saves the name in the UI's settings (`ui-settings.json`) and, during a session, lifts the block at once. The service checks every name: a bare `.exe` file name, at most 128 names.
  - **Restore network (GO-046).** One button lifts every rule of the session and blocks nothing more in it. The rest of the session goes on. Stop does the same, first, before the journal restore.
  - **No journal.** The rules live in the service's dynamic WFP session, so Windows removes them when the session closes, when the service stops and when it crashes (ADR-028). After every release the service asks Windows what is left. If a rule is still listed, or Windows cannot be asked, the status carries the `NetworkRulesLeft` issue and the UI says that restarting the PC removes it.
  - **Failures are shown, not hidden.** If the WFP session cannot be opened, the network module is reported as failed and the session runs without it. A file that cannot be blocked is counted as failed and not tried again in the session.
  - **The user's own Windows session only.** The service takes the user's session from the pipe client that sent Start. Without it, Start with the network block is refused.
  - **Protocol 9.** `StartSession` gains `block_network` and `keep_online`. New commands: `PreviewNetwork`, answered with `NetworkPreview`; `KeepOnline`; `ReleaseNetwork`. The status gains `network`: the blocked file names, at most 128, how many more, and whether it was released. Lists are capped so every message stays inside the 64 KiB frame.
- **Not done:** inbound connections are not blocked, only connections the program starts. A rule applies to every user who runs that file until rules are scoped to the user (review test T2). Packaged apps are matched by their file only (T6).
- **Tested:**
  - Unit tests: the service blocker with fake rules; the server's Start, Stop, Restore network, Keep online and preview with fake rules; the keep-online name checks; the settings file; the status text.
  - Elevated engine tests, run as administrator on 13 December 2026, all 28 network-engine tests passing, with no test firewall rule left afterwards: a NotLoopback block leaves loopback alone and refuses a connection to 192.0.2.1 with WSAEACCES; a rule added later cuts a connection already open (review T4, claim c5); a Windows Firewall block is not undone by our Permit, and removing our rules leaves the firewall rule in place (GO-047, review T7). They use a copy of the test program, a loopback listener and the documentation address 192.0.2.1, so they cannot cut the PC's internet.
  - Live run with the block on: passed on 25 December 2026, in the lobby (update below).
- **Consequences:**
  - The list before Start is the user's check. A game that is not in the game list shows up there and can be kept online with one click.
  - Removing a name from the keep-online list takes effect at the next Start.
- **Update, 26 December 2026: no list before Start.** The owner removed it. This replaces the preview in the decision above. The UI sends Start at once with the saved list and no longer sends `PreviewNetwork`; the service still answers it. The list is added to under Settings, **Ignore network isolation**, from the installed desktop apps (read from the Start menu's shortcuts) or **Other…** for any `.exe`. Only the file name is kept. Store apps are not listed. Matching is by file name, so a helper program with another name is not kept online. Tests cover the reading of shortcuts, the cap of 128, ticking and cancelling, and Start carrying the saved list. Not run in an installed build. *Later:* installed as a7c69d6 and the picker used. An added app has not been checked live for keeping its internet.
- **Update, 25 December 2026: live run.** 14:12, session 26, installed build dcfac37 (protocol 10), Fortnite in the lobby. NetLimiter's service (`nlsvc`) and the Windscribe service were running.
  - The preview listed 12 programs to block, none of them game-related, and 111 to keep. Among the 12 were Office Click-to-Run, OMEN's background programs, Widgets and a test copy of curl (`go-netprobe`). The keep-online list held `claude.exe`, `code.exe`, `codex.exe` and a test control, so the editor and the Claude client stayed online.
  - Start took 24 ms. The blocked test copy was refused ("Bad access") in 22 ms. A connection to 192.0.2.1 was refused in 1 ms, where without the block that address runs into a 5 s timeout. The kept control loaded a page during the block, and DNS still answered.
  - A program started during the session was blocked after 3.5 s. That is longer than the 2 seconds above. The trace also reports a process start 1.0 to 2.7 s late (ADR-016), and the two delays were not measured apart.
  - Restore network gave the programs their internet back, and the log read "released; 13 program file(s) have their internet back; Windows lists no rule of this product". Stop then ended at Idle with no issues.
  - Fortnite kept 12 to 14 established TCP connections. Its log has 2 movement warnings (`ClientAdjustPosition`) at 13:12:56 UTC, during the block, out of 3 in the whole 21-minute log. They did not come at a moment a rule changed.
  - The service used 0.14 s of CPU over 60 s with the block on, and 3.0 MB of private memory.
  - **Not shown:** the block during an actual match. The settings of the third-party firewalls were not examined, and the product does not detect or report a conflict with them.
- **Update, 25 December 2026: a bug found in that run.** The service lifted the block on `go-netprobe2.exe` and then blocked it again at once. A short-lived copy that had exited read as "could not be verified", which keeps a file online (ADR-038). The log read "session 26: network: could not be verified: could not read which account it runs as; lifting its block".
  - In source, a process that could not be read is now told apart from one with a reason that was read (`Access::Unsure`). On its own it lifts a block only if the same process is read again on the next update, is still unread, and is in a fresh list of the processes. The list is needed because process events can reach the service 1.0 to 2.7 s late (ADR-016), so its own list can still hold a program that has exited. A reason that was read lifts it at once, as before. All of this is unit tested with fake rules and not run live.
- **Update, 25 December 2026: the rules are checked (in source, not installed).**
  - Every 30 s, a session with rules, from the block or the update hold, asks Windows which rules of this product it lists, through a new look and not through its own session.
  - If one is missing, as after a restart of the Base Filtering Engine, the service removes the rest, blocks nothing more and reports `NetworkRulesLost`. The session stays Active, and only Stop and Start block again. An engine that is not running counts as missing rules. If Windows cannot be asked for another reason, the service logs a warning and changes nothing.
  - The app says "The network block ended: Windows no longer holds its rules." and does not show the session as a full success. This is not yet seen on screen.
  - The check runs from the task that follows processes, so a session that cannot follow them does not check.
  - **Protocol 11** adds the `NetworkRulesLost` issue, which an older app could not read. The installed service speaks protocol 10.
  - **Tests:** unit tests with fake rules for the fix and the check pass. The 30 s timer and the real query of Windows have no test and have not run. A real restart of the Base Filtering Engine has not been tried.
- **Update, 25 December 2026, later: build d6e5b47 (protocol 11), live with no game.** It was installed over the old one, so the fix and the check above are now installed.
  - **Full block:** 20 program files blocked, updaters among them. A test copy of curl that held a connection open got HTTP 200 before the block; its next two transfers failed, the reconnect refused. Stop, without Restore network, left no rule of the product.
  - **Killed service:** with 19 program files blocked, no filter of the product was left after the kill or after the restart (ADR-045).
  - **A new program is online until it is seen:** a copy of curl started during the session that finished in 0.3 s was not blocked.
  - **UDP** over IPv4 is dropped, without an error to the program (ADR-030).
  - **Not tried:** the lifted-block case of the bug above, the lost-rules message, and the block during a match.
- **Installed, 25 December 2026:** build 3e32e2e replaced d6e5b47 on the development PC. The installed files match the package, and the service started Idle with no issues. Nothing else was run on it.
- **Update, 25 December 2026, later: changes after d6e5b47 (installed at the end of that day as build 3e32e2e, not run live).**
  - **The 2 s check is not skipped.** The pass could skip a tick, which left a new program online for up to about 4 s (3.5 s was measured on build dcfac37). The tick is now reset after each pass. No test covers this, and it has not been measured again.
  - **Short 8.3 paths** are named by their long names (ADR-030).
  - **A greyed-out button can no longer be activated** from the keyboard or a screen reader. Before, Stop could be sent during Preparing or Restoring, and the start with isolation could be confirmed before the list of programs going offline was shown (D3). Tests cover both.
  - **Known limit, found by reading:** with the network panel open, Tab can still reach the controls behind it. This does not skip the list, because Start with isolation on always shows it first.
  - **Tests added:** the filters the service builds (each a Block on one program, over both IP versions, loopback spared), and an elevated test that has Windows list them; Start blocking a running program unless it is kept online; the follow task blocking a later one and finding lost rules (fake rules, the check every 1 s).
- **Update, 26 December 2026: a session with Fortnite and the block on (build 3e32e2e).** 20 minutes, with a full match. At Start 15 program files were blocked, updaters among them; 5 more were blocked as they appeared, an Office update client among them. The owner reported no lag and no disconnects. One lift: `sdxhelper.exe`, an Office helper, was blocked and 4 s later lifted as "could not be verified: could not read which account it runs as". It was not blocked again, so the lift-and-block loop of the earlier bug did not return. It had its internet for the rest of the session, which is the rule for a program that cannot be verified (ADR-038). Stop released 19 files and Windows listed no rule of the product. No warning or error in the log.

## ADR-040 — Telemetry sources and what is not shown (GO-050 to GO-057)

- **Status:** Implemented in the UI. The CPU temperature was decided by the owner on 19 December 2026 and is shown as "CPU temp", though it is not proven to be the CPU's own temperature. No RAM temperature is shown, because ADR-013 allows one only with a reliable supported sensor (GO-055). Leaving out the vendor APIs is a recommendation for the owner (GO-057, review below). The forced GPU preference is deferred, not yet confirmed by the owner. Readings were checked against direct sources during gameplay on 25 December 2026, not against Task Manager (update below). Overhead measured on 13 December 2026 with the GPU idle: opening the GPU sources took 355 ms once, then each sample took 2.7 ms on average and 3 ms at worst, with 3.1 ms of CPU time. At one sample every 2 seconds that is about 0.15% of one core. **27 December 2026:** the owner's request to re-enable the GPU switch decides GO-057: the Windows per-game preference is in v1, and no vendor API is used. A source scan fails on any GPU vendor library or clock or voltage name.
- **Date:** 12 December 2026
- **Context:** The home page shows CPU, GPU and RAM tiles. UI_SPEC §2.3 and ADR-013 forbid made-up values: a figure the PC does not give is shown as unavailable. The UI runs as the signed-in user, so every source must work without administrator rights, and this product installs no driver (OPTIMIZATION_SAFETY).
- **Decision:**
  - **RAM (GO-050):** used is total minus available, from `GlobalMemoryStatusEx`, shown in GB of 1024³ bytes with the percent. A failed read shows N/A.
  - **CPU usage (GO-051):** the change of `GetSystemTimes` between two samples. The first sample shows "Measuring…".
  - **GPU (GO-053):** DXGI lists the hardware adapters; the one with the most dedicated memory is shown, which is the discrete GPU of a laptop with two. Usage comes from the "GPU Engine" performance counters, as in Task Manager: each engine's use summed over processes, and the busiest engine.
  - **GPU temperature (GO-054):** the graphics kernel's adapter performance data (`D3DKMTQueryAdapterInfo`). If the driver reports no temperature sensor, none is shown. It is asked only while the GPU shows activity, so that the tile never wakes a sleeping laptop GPU; while idle the tile says "Idle". *Exception (25 December 2026, in source):* when the usage counters fail, activity is not known and the temperature is asked at each sample, so a sleeping GPU may be woken while the window is open. Unit tested; a failed counter has not been tried live.
  - **CPU temperature (GO-052), recommendation: not shown.** *Superseded on 19 December 2026 by the owner's decision below.* Windows has no user-mode source for the CPU's own sensor. Reading it needs a kernel driver, and the usual ones are on Microsoft's vulnerable-driver blocklist and are flagged by anti-cheat. The ACPI thermal zones that WMI and the "Thermal Zone Information" counters give are board sensors, often fixed, and not the CPU. The tile keeps showing N/A for the temperature, with the CPU's usage.
  - **RAM temperature (GO-055), recommendation: not shown.** Module sensors are read over the SMBus, which needs a kernel driver too. ADR-013 allows it only with a reliable sensor, so no RAM temperature is offered.
  - **Sampling (GO-056):** a 2 s timer runs only while the window is shown. The GPU counters and the adapter are opened once. An ignored test (`telemetry::tests::sampling_cost`) measures the cost of a sample.
  - **Vendor APIs (GO-057), recommendation: not in v1.** The kernel's data gives the GPU temperature without NVIDIA's or AMD's libraries, so v1 needs neither their licences nor their packaging. A later version can revisit this for figures the kernel does not give, such as hot-spot temperature.
- **Not verified yet:** that the GPU temperature matches Task Manager on the development PC; that asking it only while active keeps a laptop's discrete GPU asleep; the cost of a sample. *25 December 2026: the GPU temperature was compared with `nvidia-smi`, not with Task Manager; the sleep question is still open; the cost of a sample was measured on 13 December (status).*
- **Consequences:** the CPU and RAM temperatures are not shown, and the CPU tile keeps "N/A" for its temperature. If the owner wants them, it takes a kernel driver, which this ADR advises against. *Superseded for the CPU on 19 December 2026 (below). RAM temperature is still not shown.*
- **Update, 13 December 2026 (the owner noticed the N/A and wants a CPU temperature):** the first claim above, that the ACPI thermal zones are board sensors and often fixed, was written from general knowledge and not tested on the development PC. It was only half right. Probed read-only as a normal user, with no driver:
  - The development PC is an HP Victus 15 with an AMD Ryzen 5 7535HS. The Windows "Thermal Zone Information" counters, readable without administrator rights, show two zones. `_TZ.TZ01` stays at 20.05 °C and is not the CPU. `_TZ.THRM` moves with load: about 84 °C at 66% CPU use, 66 °C at 19.6%, and between 61 and 76 °C in later samples. The counter is documented on the PC as tenths of a Kelvin, so °C is the value divided by 10, minus 273.15.
  - Nothing proves that `THRM` is the CPU. Microsoft describes a thermal zone as a region the platform vendor defines through ACPI, so a zone is not guaranteed to be the CPU. The name is a firmware label.
  - Every route to the CPU's own sensor that was found needs a kernel driver: WinRing0 (on Microsoft's driver block rules, CVE-2020-14979), PawnIO, HWiNFO's driver, AMD's Ryzen Master driver (the SDK needs administrator rights and may not be redistributed without an agreement with AMD), and HP's `HpReadHWData.sys`. HP's OMEN Command Center appears to read the temperature through HP's driver and AMD's. That is inferred from the files in its package, not from HP. Both drivers are already running on this PC, installed by HP's software. The HP BIOS WMI sensor classes exist here and return no instances. `MSAcpi_ThermalZoneTemperature` needs administrator rights. `Win32_TemperatureProbe` is documented as never filled in.
  - No anti-cheat vendor says anything specific about reading performance counters. A counter read opens no handle to a game, but that safety is reasoning, not a vendor statement.
  - **Recommendation for the owner:** show the `THRM` reading on the CPU tile under the honest name "System temp (thermal zone THRM)", and only when the counter exists. Never call it "CPU temp" on a guess. To earn the CPU label on this PC, compare it once with OMEN's CPU reading at the same moment, at idle and under load. A match within a few degrees says `THRM` is the CPU here. It still cannot say so on other PCs, so the label stays "System temp" in the product. No driver is added, and the tile stays "N/A" on a PC that has no such zone. A zone that never changes, like `TZ01`, is not shown.
  - How the NVIDIA app does it, read-only, later the same day: it also uses a driver of its own. `FrameViewKM_x64.sys`, signed by NVIDIA, 29 KB, service `FvKMDSvc`, installed under `system32\VRFCAT-Plugins`, is running on this PC. A text scan of the file finds MSR, `HalGetBusData`, SMN, AMD and Intel and none of the words temperature or thermal. That fits reading the CPU's registers directly, which on a Ryzen goes through SMN. It was not disassembled, and the link from this driver to the overlay's "CPU TEMP" line is inferred, not seen.
  - A rough comparison, not a test: the owner's screenshots showed 64 °C in OMEN at 28% CPU use and 61 °C in the NVIDIA overlay at 15%. `THRM` read 62.05 °C at 20% a little later. That is within a few degrees of both, which supports `THRM` being the CPU on this PC. The three readings were not taken at the same moment.
  - Also found: Windows gives CPU package power without a driver through the Energy Meter counters (`RAPL_Package0_PKG`). Its unit is unverified. It could feed a real CPU power figure later.
  - **Not verified:** that `THRM` is the CPU. How OMEN gets its reading. The unit of the counter beyond its own help text. Whether the Energy Meter value is in milliwatts. The contents of Microsoft's block list, which could be checked only by name and file-version rules.

- **Update, 19 December 2026 (owner decision, go):** the owner chose to show the thermal zone reading on the CPU tile, labelled **"CPU temp"**. That overrides the recommendation above ("System temp (thermal zone THRM)"). Built in `optimizer-ui/src/thermal.rs`: the counter `\Thermal Zone Information(\_TZ.THRM)\High Precision Temperature`, which reads tenths of a kelvin, so 3402 is 67.05 °C. Checked against the plain `Temperature` counter at the same moment (340 K), and the app's read matched the counter exactly (70.05 °C). It needs no driver and no administrator rights, so ADR-013 still holds: nothing is installed or loaded.
  - A value outside −40 to 125 °C is not shown. A missing counter shows "No sensor". A failed read shows "Could not read", and the last real figure stays dimmed for 6 seconds, as for every tile (GO-060).
  - **Not verified, and the label claims more than the reading proves:** that `THRM` is the CPU and not the chassis. Before the label can be called earned, compare the reading with OMEN's CPU figure at the same moment, at idle and under load. Until then "CPU temp" is a known gap, not a finding.
  - **Not done:** the on-screen check of the new tile, and the OMEN comparison. *25 December 2026: the installed app's tile figures were recorded during gameplay, with captures of its window (below). The OMEN comparison is still open.*

- **Update, 25 December 2026: checked against direct readings during gameplay** (installed app, build dcfac37).

  | Time | Tile | App | Direct reading |
  |---|---|---|---|
  | 13:54:25 | CPU temp | 89 °C | `_TZ.THRM` 89.05 °C |
  | 13:54:25 | GPU temperature | 68 °C | `nvidia-smi` 69 °C |
  | 13:54:25 | GPU usage | 48% | busiest 3D engine of the discrete GPU 49.8% |
  | 13:54:25 | RAM | 14.8 GB, 97% | 14.77 of 15.21 GB |
  | 13:56:22 | CPU temp | 87 °C | `_TZ.THRM` 87.05 °C |
  | 13:56:22 | GPU temperature | 66 °C | `nvidia-smi` 66 °C |
  | 13:56:22 | GPU usage | 28% | discrete GPU 26.4%, while the integrated GPU read 40.4% |

  - At 13:56 the integrated GPU was the busier one and the tile still showed the discrete GPU's use, so the choice of adapter is right on this laptop.
  - CPU usage was roughly consistent. It was not read at the same instant.
  - From 13:54 to 14:14 `THRM` stayed between 85 and 93 °C (median 86). `TZ01` stayed fixed at 20.1 °C, so it is not a CPU sensor.
  - **Not shown:** that `THRM` is the CPU's temperature. A match with the counter shows only that the app reads the counter correctly. A load step test is still to run, and a comparison with OMEN Gaming Hub needs the owner.
  - **29 December 2026:** OMEN Gaming Hub and the app both read 72 °C at the same moment, fans at maximum, light load. The owner declined a load test and the figure stays labelled "CPU temp" (GO-052 closed). That it follows the CPU under load is not shown.
  - The app's own CPU time in these runs includes the test's window captures, so it is not an overhead figure.
  - **What this supersedes:** the statements above that the CPU temperature is not shown and that the tile keeps "N/A", and any older record that says the same.
- **Sensor support (GO-052 to GO-055), 25 December 2026.** Every source is read as the signed-in user, and the product installs no driver. A read that fails for a moment shows the last figure, dimmed, for up to 6 seconds (GO-060).

  | Reading | Source | When there is no figure | Checked on 25 December | Not proven or not checked |
  |---|---|---|---|---|
  | RAM used and percent | `GlobalMemoryStatusEx` | "N/A", "Could not read" | matched the direct reading at 13:54 | Task Manager |
  | CPU usage | `GetSystemTimes` | "Measuring…" at first, "Could not read" | roughly consistent | a reading at the same instant; Task Manager |
  | CPU temp | thermal zone counter `_TZ.THRM` | "No sensor" without the counter or the `THRM` zone, "Could not read" for a failed or implausible read. The missing zone case is unit tested; its live test, on a zone name that does not exist, is skipped by a normal test run and passed when run by hand | matched the counter | that `THRM` is the CPU |
  | GPU usage | "GPU Engine" counters, busiest engine of the GPU with the most memory of its own | "Measuring…", "Could not read", "No GPU found", "GPU unavailable" | within 2 points of the direct reading | Task Manager; other GPU combinations |
  | GPU temperature | `D3DKMTQueryAdapterInfo`, no vendor library | "Idle" with no activity, "No sensor", "Could not read"; in source, still asked when the usage counters fail, which may wake a sleeping GPU (unit tested, not run live) | within 1 °C of `nvidia-smi` | Task Manager; that a sleeping laptop GPU stays asleep |
  | RAM temperature | none; it would need a kernel driver | not shown | nothing to check | not applicable |

  - In source, a GPU that gets a new id after a driver reset or reinstall is listed and opened again. Only the check for a changed id is unit tested, and a real driver reset has not been tried.
  - In source, nothing is sampled while the window is minimised. No test covers this, and it has not been tried.
- **Update, 25 December 2026, later (tests; the table above is as it was):** tests now check the RAM figures against a second Windows source, the CPU times against Windows' per-processor counters, that a failed RAM read shows as stale and then as an error, that the whole RAM tile has no temperature, that a GPU failure leaves the CPU and RAM tiles live, that a GPU with a new id is opened again, that a PC without the thermal zone counter reads "No sensor" (also on the card, headless), and that nothing is sampled while the window is hidden or minimised. The installed build d6e5b47 showed "CPU temp" with usage, "Idle" for the GPU and RAM with its percent; the stale and "No sensor" states were not seen. That `THRM` is the CPU is still not shown.
- **GPU preference, 27 December 2026: re-enabled by the owner.** The service sets `GpuPreference=2;` for the followed game's own program files under the HKEY_USERS hive of the user who pressed Start (read from the token of the app that sent Start; the service holds no privilege for WTSQueryUserToken), keeping any other setting in the value, journaled and put back only while still the session's. The store is undocumented (below). A game already running reads it only at its next start. No vendor API is used.
- **GPU preference (GO-057), 25 December 2026: deferred.** The "Force High-Performance GPU" switch stays off and locked, marked "Not available in this version" (in the source, not yet seen on screen; *later that day seen on build d6e5b47*). This was taken on the reviewer's recommendation, and the owner has not confirmed it. ADR-011 still allows it later as a per-game, user-approved preference.
- **Review of the graphics preference and the vendor APIs (GO-057), 25 December 2026.** It comes from reading published pages only, some of them not from Microsoft, NVIDIA or AMD. Nothing was built, run or tested for it, and no registry value or driver profile was read or written.
  - **Recommendation, not confirmed by the owner:** v1 does not read or write the Windows per-app graphics preference from a program, and the switch stays unavailable. At most, a later button may open Windows' own page with the documented address `ms-settings:display-advancedgraphics`. Microsoft notes that the page exists only on devices with advanced graphics options. No documented link to one app's setting was found. The button is not built.
  - **Mechanism.** The user sets it under Settings, System, Display, Graphics: pick the app, choose Let Windows decide, Power saving or High performance, save and restart the app. A Microsoft DirectX blog post (19 January 2023) says the per-app choice overrides the system-wide one and that an entry can be reset or removed. No documented Microsoft API was found that lets one program set it for another. `IDXGIFactory6::EnumAdapterByGpuPreference` only lets an app choose the adapter for its own device.
  - **Where it is stored.** `HKCU\Software\Microsoft\DirectX\UserGpuPreferences` is described only by community answers and third-party projects, not by the Microsoft pages read. Treat the path and format as undocumented and liable to change. UI_SPEC §3.3 leaves undocumented registry tweaks out of the design.
  - **Scope.** Per user, inferred from the HKCU location. Microsoft says a service or an impersonating process should not use `HKEY_CURRENT_USER`, and names `RegOpenCurrentUser` for that. The proposal is that a future write belongs in the app, running as the signed-in user, and not in the service.
  - **Driver settings.** NVIDIA's Control Panel help says that from Windows 10 20H1 the Windows preference overrides its "Preferred graphics processor" setting for that app. Writing the preference can therefore override a choice the user made there.
  - **Restore path, only if the owner later accepts the undocumented route (a proposal, untested).** Before writing, journal whether the key and value existed, with the exact type and string. Change only the `GpuPreference` token and keep the rest. On restore, act only if the string still equals what was written, so a later change by the user is left alone. If the value did not exist before, delete only that value, never the key. Otherwise write the old string back. It takes effect at the app's next start, so it cannot affect a game already running.
  - **NVAPI: none in v1 (recommendation).** v1 telemetry does not need it, the Windows preference outranks the driver setting, and the GPU selection settings are poorly documented. The licence does not block it. In the NVIDIA/nvapi repository on GitHub, the MIT licence file names the libraries, and `nvapi.h` and `NvApiDriverSettings.h` carry their own MIT notices. Other files were not checked.
  - **NVAPI packaging.** The repository's README says the implementation comes with the installed NVIDIA driver, so there is no runtime to ship. If headers, derived bindings or the library are used, their copyright and permission notice go into the third-party notices. Take files only from the GitHub repository at a pinned commit: an archived NVIDIA docs copy of `nvapi.h` (release 545) still carries a proprietary notice.
  - **NVAPI and a per-app choice.** Possibly through driver profiles, but not proven, and it concerns Optimus laptops. `NvAPI_DRS_RestoreProfileDefault` removes every user change to a profile, so it is not a safe undo. A safe undo would save each earlier setting, restore only those, and delete only a profile the app itself created. `NvOptimusEnablement` is set by a program in its own file, so it cannot be set for another app.
  - **ADL: none in v1 (recommendation).** No AMD headers or SDK files are vendored. If AMD figures are needed later, look at ADLX first: AMD says ADL is superseded by it, and its licence file is MIT.
  - **ADL licence.** AMD's repository is inconsistent. `adl_sdk.h`, `adl_defines.h` and `adl_structures.h` carry an MIT notice. The ADL SDK EULA (a PDF dated 2016) that the docs point to is restrictive: royalty-free but revocable, non-transferable, object code only, only for software that works with AMD products, with terms passed on to distributors and end users, AMD's notices reproduced, no publishing of the SDK or its documents, and an indemnity to AMD. No root licence file was found. Which text governs is a legal question, so assume the stricter one.
  - **ADL packaging and a per-app choice.** AMD says the binaries come with the AMD display driver, so there is no runtime to ship. Shipping ADL-derived code under the EULA would add terms to the product's end-user terms. No documented way to set a per-app GPU was found: the PowerXpress call chooses per adapter, the application-profile functions do not say a profile can select a GPU, and `AmdPowerXpressRequestHighPerformance` is set by a developer in their own program.
  - **No clock, voltage, fan or power-limit calls** in any version under this recommendation.
  - **Not verified:**
    - The registry path, value name, data format, the meaning of the numbers, other tokens in the string and any form naming one adapter come only from non-primary sources. "Not documented" means not found in the searches and pages used.
    - Per-user scope is inferred. Microsoft does not state it for this setting on the pages read.
    - Whether removing the entry is the same as Let Windows decide, and whether Settings or Windows rewrites the value on its own.
    - How the preference works with AMD's driver settings, or with Vulkan and OpenGL games. NVIDIA's statement covers only its own Control Panel.
    - Whether writing the NVAPI `SHIM_*` settings changes which GPU a game uses, which values are needed, whether saving a profile needs administrator rights, and whether profiles are per user or per machine.
    - NVIDIA's Driver Settings Programming Guide could not be read, and NVIDIA support article 5035 returned an error (403).
    - Licence headers were checked only for the five headers named above. The reads of `adl_defines.h` and `adl_structures.h` stopped partway or were summaries of long files. No commit or release number was recorded.
    - Which ADL licence governs. It needs AMD or legal advice.
    - Whether an ADL application profile can set the GPU. The DLL name AMD installs was not stated on the pages read.
    - ADLX was checked only for its licence, not for what it can do or what else it bundles.
  - **Sources:** https://devblogs.microsoft.com/directx/navigating-the-redesigned-graphics-settings-page/, https://learn.microsoft.com/en-us/windows/apps/develop/launch/launch-settings, https://learn.microsoft.com/en-us/windows/win32/sysinfo/predefined-keys, https://www.nvidia.com/content/Control-Panel-Help/vLatest/en-us/mergedProjects/nv3d/Setting_the_Preferred_Graphics_Processor.htm, https://github.com/NVIDIA/nvapi, https://docs.nvidia.com/nvapi/group__drsapi.html, https://github.com/GPUOpen-LibrariesAndSDKs/display-library, https://gpuopen.com/adl/, https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_6/nf-dxgi1_6-idxgifactory6-enumadapterbygpupreference, https://learn.microsoft.com/en-us/windows/win32/api/winreg/nf-winreg-regopencurrentuser, https://raw.githubusercontent.com/NVIDIA/nvapi/main/License.txt, https://archive.docs.nvidia.com/gameworks/content/gameworkslibrary/coresdk/nvapi/nvapi_8h_source.html, https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/display-library/master/Public-Documents/ADL%20SDK%20EULA.pdf, https://gpuopen-librariesandsdks.github.io/adl/group__POWERXAPI.html, https://gpuopen-librariesandsdks.github.io/adl/group__APPPROFILESAPI.html, https://gpuopen.com/learn/amdpowerxpressrequesthighperformance/, https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/ADLX/main/LICENSE

## ADR-041 — Hold Windows and app updates during a session

- **Status:** Decided by the product owner (13 December 2026): no update the user did not start may run during play, from Windows or from any app Windows does not need. The design below is Claude's; D7 (no service is stopped) still holds. Implemented; unit tests pass (13 December 2026). Run live on 13 and 25 December 2026. On 25 December a stand-in updater was refused a connection (update below).
- **Date:** 13 December 2026
- **Context:** During an Apex match on 13 December, Windows Update (`MoUsoCoreWorker`, `wuauserv`) and Store installs (`AppXSvc`, `ClipSVC`, `StateRepository`) used CPU while memory was nearly full, and the owner had input delay. Their own pause in Settings had run out on 7 December. Store auto-updates were already off by policy (`AutoDownload` = 2), yet Store installs ran: on Windows 11 Home that policy is not respected. D5 (ADR-031) only capped update traffic. The toggle "Limit Windows & app updates" was not wired.
- **Decision:** one session option, "Hold Windows & app updates", on by default at the owner's request.
  - **Windows Update is paused** the way the Settings app pauses it: the six `Pause...` values under `HKLM\SOFTWARE\Microsoft\WindowsUpdate\UX\Settings`. Through `operation::apply`, so the values as they were go in the journal first and are written back at Stop, after a crash and at the next start. The pause ends on its own after 12 hours, so a service that never comes back cannot hold updates for long. A longer pause of the user's is left alone. If the user changes the pause meanwhile, restore leaves their choice.
  - **App updaters lose the internet** for the session, by file name, whoever runs them, services included: Edge, Brave and Google's updaters, Office Click-to-Run, Adobe, Mozilla's maintenance service, Java, Squirrel's `Update.exe` and `updater.exe`, and the HidHide and ViGEm updaters. Updaters that run as services are blocked at Start, from the services' image paths, before they run; the others when they start, within 2 seconds (*25 December 2026: looked for every 2 s; the live block run took 3.5 s for a new program, ADR-039*). Without the network an updater cannot download, so it installs nothing. The user's keep-online list can keep any of them online.
    - *25 December 2026, short window:* an updater that is not a service is blocked only when it is seen. The service looks every 2 s, and a new program took 3.5 s in the live block run (ADR-039), so such an updater has a short window in which it can connect. In a session that cannot follow processes, one that starts later is not blocked.
    - *25 December 2026, Delivery Optimization:* "installs nothing" holds only for what an updater downloads itself. Edge and Microsoft 365 updates can also be downloaded by the Windows Delivery Optimization service, which no rule names, so the hold does not promise that those are stopped. This is from the repo's research (docs/RESEARCH_NETWORK_BLOCKING.md) and was not observed.
  - **Nothing else changes.** No service is stopped or disabled (D7), no scheduled task is touched, and nothing persists past the session except what the journal puts back.
- **Not covered:** Store app updates. They download through Windows services (`InstallService`, Delivery Optimization) that share a host process with others, so no rule can name them, and the policy that should stop them is not respected on Home. The Delivery Optimization cap (D5) is still the way to limit them. *25 December 2026: it could at most slow automatic downloads. Whether automatic Store updates count for it is not documented, and it has not been probed or built (ADR-031).* An update that is already installing finishes. Defender's definition updates come through Windows Update and wait for the session to end.
- **Tested live** on 13 December 2026, installed service, a session with only this option on:
  - The six values were written with a 12-hour pause, journal first. Windows Update took the pause: its own state (`UpdatePolicy\Settings`) moved to the session's start time, and Settings showed "Updates paused until 12/13/2026".
  - Four updater files were blocked at Start before any ran: `braveupdate.exe`, `microsoftedgeupdate.exe`, `officeclicktorun.exe` and Google's `updater.exe`.
  - Stop put back the owner's values of 30 November exactly and removed every rule; Windows listed none afterwards.
  - Windows keeps its own "paused" state until it next reads the values, when Settings opens or at its next scan. The values it reads then say the pause ended on 7 December, so updates resume.
  - Not tested on 13 December: that a blocked updater cannot download while one runs. Shown with a stand-in on 25 December (below).
- **Consequences:** security updates wait until the session ends, at most 12 hours after a crash. The toggle text says so.
- **Update, 25 December 2026: live run with a stand-in updater.** 14:10, session 25, installed build dcfac37, Fortnite in the lobby, with the throttle and the update hold on.
  - The stand-in was a copy of `curl.exe` named `updater.exe`, not any vendor's own updater. Started during the session, it was refused a connection ("Bad access" after 30 ms), while an ordinary control program loaded a page (HTTP 200).
  - Its one try before the session timed out, put down to a network hiccup just after the return to the lobby. Repeat tries with fresh copies connected in about 0.15 s.
  - Restore network was accepted, and the stand-in then loaded the page.
  - At Stop, 66 changes of the session were put back, 2 were not restorable (both the stand-in's, which had exited) and 0 remained. The Windows Update pause, set for 12 hours, was restored exactly.
  - Not tried: a vendor's own updater, and a download already running when the block lands.
- **Update, 25 December 2026:** the check that Windows still lists the rules (ADR-039) also covers the rules of the update hold (unit tested with fake rules, not run live). Store app updates are still not held, and the D5 cap is not built (ADR-031).
- **Update, 25 December 2026, later:**
  - Tests now run the pause against a registry key of their own: recorded, written and put back value for value, also from a fresh journal as after a crash; a pause the user changes meanwhile is kept; a longer pause, or a value of another type, is left alone.
  - Live on build d6e5b47, after the runs, the six values were as before them. The installed app says under the switch that Store app updates are not held.
  - In the current source that note also says "Edge and Microsoft 365 updates may still download." It was installed at the end of that day (build 3e32e2e) and has not been seen on screen.
  - The tick fix of ADR-039 also covers updaters that start during a session.
  - The Delivery Optimization check for D5 has run (ADR-031). The cap is not built.
- **Owner, 26 December 2026:** accepted as limits that Microsoft Store, Edge and Microsoft 365 updates can still download during a session, and that refusing an updater's download has only been shown with a stand-in program. The D5 cap stays unbuilt.
- **Owner, 26 December 2026:** the explanation under the switch is removed. What is not held is said in the user guide, not on screen.

## ADR-042 — Safety review: Nagle and adapter power toggles (GO-049)

- **Status:** Taken on the review's recommendations on 25 December 2026, **not yet confirmed by the product owner.** Nagle: no-go. Adapter power: conditional go, narrowed to one setting, and not wired, because its live check and benchmark have not been done. Review written 13 December 2026. **Decided by the owner on 27 December 2026:** both switches are on, overruling the recommendations (update below).
- **Date:** 13 December 2026
- **Context:** ADR-011 reopened two toggles that PROJECT_GUIDELINE §3.2 and OPTIMIZATION_SAFETY §2.4 prohibit: "Disable Nagle packet delay" and "Adapter peak power mode". ADR-011 asks each review to record what changes, the measured benefit, the risks, the saved state and restore path, and a recovery test.
- **Evidence and its limits:** the review reads Microsoft and vendor documentation and runs read-only queries on the development PC, with no administrator rights and no change. A second pass checked the sources behind 18 claims of the Nagle note and 22 of the adapter note. None was unsupported. One inference was overstated and is worded down below. A few sources could not be opened and are named under Not verified.
- **Measured benefit, both:** none. No source found measures an in-game latency gain on Windows 10 or 11 from any of these settings, and this product has no benchmark harness yet (M7). Absence in the searches run is not proof that no benefit exists.

### 1. Disable Nagle packet delay

- **What changes:** Nagle's algorithm holds a small TCP write until the last segment is acknowledged. The program that owns a socket turns it off with the `TCP_NODELAY` option, per socket. Microsoft documents one per-adapter registry value near this, `TcpAckFrequency` under `Tcpip\Parameters\Interfaces\<adapter GUID>`, and it controls delayed ACK, not Nagle. Microsoft documents `TcpNoDelay` only for Message Queuing. No Microsoft page found says Windows 10 or 11 reads a `TCPNoDelay` value under Interfaces. The tweak guides that use it give no measurement and cite no Microsoft source.
- **Scope:** there is no per-program setting from outside the program. The supported options are per adapter, per port range or destination prefix (a transport filter with a TCP template, which has no Nagle parameter), or per socket by the program itself. Reaching a game's sockets from outside would mean opening handles on the game, which the product never does.
- **Benefit:** only one real trace was found, a 2012 server-to-server case of about 300 ms per transaction, fixed on the server side. It is not a game and not Windows 11. On this PC the default Internet template already uses a 40 ms delayed ACK timeout, not the 200 ms of older articles, so the worst stall on this side is smaller than the guides say. That is an inference. Real-time game traffic is mostly UDP, which neither mechanism touches. A single sample of the running single-player game on this PC showed no internet-facing socket.
- **Risks:** whether a change applies to live connections or only after a restart is not known for Windows 11, and Microsoft's older notes say restart. If a restart is needed, a per-session change cannot be journaled and restored. A per-adapter change affects every program on that adapter, including bulk transfers, and adds small packets. A VPN or virtual adapter has its own GUID and would not be covered. A client-side ACK change alone cannot shorten the game server's delay, though Microsoft's own 2012 fix did choose the receiving side, so this point is weak. Writing HKLM needs administrator rights.
- **Saved state and restore:** possible in principle. One journaled operation per adapter, the original as absent or a number, written back only while the live value is still ours, as the update pause does (ADR-041). It cannot meet the contract if a restart is needed.
- **Baseline on this PC:** none of `TcpAckFrequency`, `TCPNoDelay` or `TcpDelAckTicks` is set, globally or on any of the 11 interface keys. There are no transport filters. Wi-Fi is the only adapter with a default route.
- **Recommendation: no-go.** Remove the toggle. Reopen only after an administrator test, outside a session, shows on this Windows 11 build that (a) a real Nagle or delayed-ACK stall happens, (b) the value applies to live connections, and (c) restore works live. Even then, at most an opt-in per-session `TcpAckFrequency` change on the adapter holding the default route, never `TCPNoDelay` and never global. A safe use today is read-only: show the current values in a diagnostics view and say "not changed".

### 2. Adapter peak power mode

| Setting | Verdict | Reason |
|---|---|---|
| "Allow the computer to turn off this device" | no-go | No benefit while a game sends traffic. Microsoft warns of battery drain on modern-standby PCs. There is no uniform write route: on this PC neither adapter has a WMI instance or a `PnPCapabilities` value, and the PowerShell cmdlets do not expose the checkbox. |
| Energy-Efficient Ethernet and Green Ethernet | no-go | The saving is a small latency at most, with no measurement. The writes are vendor specific and restart the adapter. Problem reports are about EEE being on, which the user can turn off by hand. |
| Interrupt moderation | no-go | Microsoft calls it a CPU against latency trade-off for microsecond-sensitive servers. No game measurement, more CPU in a CPU-bound game, and a restart. Revisit only if the M7 harness shows a gain. |
| Wi-Fi power saving through the power plan | conditional go | The only item inside the existing journal and power API. No adapter restart is documented. Plugged in only. |
| Vendor driver power modes | no-go | Unknown meaning, vendor specific names, restart. |

- **Why driver properties are out:** Microsoft says the driver is restarted automatically after a change on the Advanced page, and the cmdlets restart the adapter unless told not to. With no restart the registry and the driver disagree, and the journal cannot verify the state. A restart cuts the connection at Start, at Stop and in crash recovery, which can happen mid-game.
- **The one conditional item:** the Wi-Fi "Power Saving Mode" value in the active power plan (subgroup `19cbb8fa-5279-450e-9fac-8a3d5fedd0c1`, setting `12bbebe6-58d6-4636-95bb-3217ef867c1a`; 0 Maximum Performance, 1 Low, 2 Medium, 3 Maximum). It is read and written with `PowerReadACValueIndex` and `PowerWriteACValueIndex`, then `PowerSetActiveScheme`, as the power module (ADR-025) already does.
  - **Gate, skip and say why otherwise:** on AC, a Wi-Fi adapter carries the default route, the setting can be read, and the AC value is not already 0. Never on battery. Never touch the battery value.
  - **Journal first,** with the plan, subgroup, setting, original and desired values. Restore reads the live value; if it is still 0 it writes the original back and re-applies if that plan is active; if it differs it leaves it as the user's; if the plan is gone it is not restorable. It never writes a value that was not recorded. It edits the user's own plan, so a crash between apply and flush leaves the change in it until recovery runs, the same exposure as ADR-026 §3.
  - **Before any code path:** a live check on a Wi-Fi adapter that the link does not drop and gateway pings continue while the value is applied and restored, and an M7 benchmark of round-trip time and jitter with the value at 2 and at 0, several runs each, on a PC where it was not already 0. Without that benchmark it is no-go.
  - **Rename** the toggle to say what it does: "Wi-Fi power saving: maximum performance while plugged in". Keep it off by default.
- **On this PC the toggle would do nothing:** the only plan, Balanced, already has the plugged-in value at 0, so apply would skip it as already in the desired state. The Wi-Fi driver is already at transmit power Highest with U-APSD off. The Ethernet adapter has Green Ethernet and Power Saving Mode enabled and EEE disabled, but its cable is out, so it carries no game traffic.
- **Not verified:** how long Wi-Fi takes to reconnect after a driver restart. What the Realtek and MediaTek vendor keywords do. `Get-NetAdapterPowerManagement` failed on this PC without administrator rights. Whether `PowerSetActiveScheme` makes the Wi-Fi driver reassociate. Whether the `PnPCapabilities` values of Microsoft's Windows 7 note still hold. The beacon-interval papers and the Linux kernel bug report behind the Wi-Fi power-save anecdotes could not be opened. Whether other Windows builds hide the Wireless Adapter subgroup. Whether a Windscribe VPN adds an adapter when connected, which would move the default route.

### Found during the review: dead switches

- Six toggles in the UI look live and do nothing: "Disable Nagle packet delay", "Adapter peak power mode", "Purge standby RAM on start", "Ultimate Performance CPU plan", "Disable SSD/HDD sleep states" and "Force High-Performance GPU". Nothing in Rust reads them and the service protocol has no field for them. The last one shows ON by default. Only the session lock dims them. ADR-011 says a toggle that is not wired must not pretend to work. This is why the owner found on 13 December that the RAM purge did nothing.
- **Recommendation:** until each review is decided, show these toggles locked, off, and marked "Under review, not available", and start the GPU one off. Remove a toggle when its review says no-go.

### Decision needed from the product owner

1. Nagle: no-go, remove the toggle.
2. Adapter power: conditional go as above, with the rename, not wired until the live check and the benchmark pass.
3. Dead switches: lock and label them now.
- **Consequences:** nothing in the service changes with this ADR. If the owner agrees, the UI change is small and the first real work is the M7 benchmark harness, which every conditional item here waits for.
- **Update, 19 December 2026 (decision 3 done).** The Apex Legends test showed three Hardware switches ON that did nothing, and the owner asked for the fix. All six dead switches are now off, cannot be changed, and read "Under review, not available" under their titles. Their properties are removed, so nothing can turn them on. "Force High-Performance GPU" no longer starts on. Decisions 1 and 2 are still with the owner.
- **Update, 25 December 2026 (decisions 1 and 2, not yet confirmed).** The owner asked for what was left of M3 to M5 to be finished and did not decide these one by one. Each was taken on the recommendation above, and the owner can reverse either.
  - **Nagle:** no-go. The toggle is removed from the screen (in the source, not yet seen on screen).
  - **Adapter power:** conditional go as in §2, not wired. The toggle is renamed "Wi-Fi max performance while plugged in", a shorter name than the one proposed above, stays off and locked, and reads "Not available in this version". The live link check and the benchmark have not been done.
  - **Dead switches:** three are left of the six: "Wi-Fi max performance while plugged in", "Force High-Performance GPU" and "Keep hard disks spinning during play". All three are off, locked and marked "Not available in this version". "Disable Nagle packet delay" (this ADR), "Purge standby RAM on start" and "Ultimate Performance CPU plan" (ADR-026) are gone. These switch changes are in the source, have no test and have not been seen on screen.
  - **Forced GPU preference:** deferred (ADR-040).
- **Update, 25 December 2026, later:** headless UI tests now cover the switch changes above, and the installed build d6e5b47 shows them so. Decisions 1 and 2 are still not confirmed by the owner.
- **Update, 27 December 2026: re-enabled by the owner.** The owner asked for every disabled switch to be re-enabled and to work, overruling the recommendations above. Built as reversible, journaled session changes, off by default. Unit tests use temporary power plans and test registry keys; nothing has run live yet.
  - **Nagle:** `TcpAckFrequency` and `TCPNoDelay` set to 1 on each interface key with a default gateway, the values as they were journaled and written back only while still 1. This writes `TCPNoDelay`, which this review advised against, and whether either value applies without an adapter restart is still not established. No adapter is restarted.
  - **Wi-Fi power:** the plugged-in Power Saving Mode value of the active plan set to 0, only on AC, as in §2. The live link check and the benchmark were not done first.
- **Live, 27 December 2026 (build 7d18d17, installed service):** a session with only the four switches on and a stand-in game (a copy of `timeout.exe` named as a listed game, in a temporary folder). Nagle: `TcpAckFrequency` and `TCPNoDelay` set to 1 on the 5 interface keys that carry a default gateway. Wi-Fi: skipped, already at maximum performance. Disk: 1200 s set to 0. GPU: `GpuPreference=2;` written for the stand-in's path. Stop put back all 7 changes; every value read the same as before the session, and the GPU value was gone again. The first install (c8072eb) skipped the GPU preference, because the service holds no privilege for WTSQueryUserToken; fixed in 7d18d17. Not shown: any change in latency, frame rate or GPU choice in a real game, and whether Windows reads the Nagle values without an adapter restart.

## ADR-043 — The report says how the session went and what a Stop put back (GO-065)

- **Status:** Implemented; unit tests pass (18 December 2026). Protocol version 10. Run live against the installed service on 19 December 2026 (see below). Not seen on screen yet.
- **Date:** 18 December 2026
- **Context:** The 13 December review of GO-065 found that the app could not tell full success from partial success. A start in which one module failed stayed green "Console Mode Active". A failed-only module was preceded by "Nothing on the system needed changing". Skipped and failed counts were mostly not shown. After Stop the app said only that the system was ready: the service clears every module at Stop, and `ModuleOutcome::Restored` was never produced, so nothing said what was put back, or that a change was left because its setting had moved.
- **Decision:**
  - **The verdict comes from the modules the service already reports.** Full when nothing failed. Partial when something failed and something changed. Failed when something failed and nothing changed. A module that left everything alone is not a failure. No protocol change was needed for this.
  - **The title, the status pill and the card border show it.** Partial reads "Console Mode Partly Active" with a "PARTIAL" pill, Failed reads "Nothing Could Be Applied", both in amber. Full is unchanged and green.
  - **The text leads with the verdict, then what was done, left alone and failed, with counts.** "Partly applied. High Performance power plan on, EcoQoS set on 5 background apps. 3 background apps were left alone. Windows Update could not be paused." A failed change says it was left as it was. The "nothing needed changing" opener is used only when nothing failed.
  - **The status carries what the last restore did.** New `restore` on the status: how many changes were put back, how many were left because the program closed or its setting changed (restore never guesses, §6.4), and how many are still not put back. The service sets it after every Stop and after recovery at start, adds a retry's counts to the first pass's so the total stays true, and clears it when a new session starts. After Stop the app says "Settings restored: 14 changes put back." Where changes were left it says how many and why. After a failed Stop it says how many are still to do, though the modules are gone.
  - **The text stays compact on purpose.** The home card is a fixed 220 px with a button, so there is room for about five lines of 13 px text. A per-module list does not fit there. If the owner wants one, it needs its own place on the screen.
  - **Update, 19 December 2026: found in the Apex Legends test.** With five modules on, the text ran to six lines and into the Stop button. The wording is shorter: "EcoQoS on 82 background apps, lower priority on 73", "Power plan unchanged (see the service log)". The same session now reads in about 240 characters, and a test holds it under 260. The text also has its own area above the button and ends in "…" if it is ever too long, so it cannot cover the button.
- **Not done:** `ModuleOutcome::Restored` is still never produced; the restore report replaces it for the UI. A report for the Stop that restores nothing is not kept (`restore` is empty). The text stays until the next session starts, so a day-old "Settings restored" can show; this is deliberate, because it also tells the user that recovery cleaned up after a crash.
- **Consequences:** a UI and a service of different versions say so and ask for a reinstall, as for every protocol change. The service must be reinstalled to send `restore`.
- **Tested live** on 19 December 2026. The new service (hash 98D7C77A…DD910F) replaced the installed one and answered with protocol version 10. One session with the background throttle and the update hold on, no game running, nothing else:
  - The status listed the two background modules with 0 changed, 0 skipped and 0 failed (no game was running; why nothing was throttled was not checked), Windows Update applied with 1 change, and the network block applied with 4 changes (`braveupdate.exe`, `microsoftedgeupdate.exe`, `officeclicktorun.exe`, `updater.exe`) and 126 to 127 kept.
  - Through the app's own text code that status reads "Session active. Windows Update paused, internet cut for 4 programs. 126 other programs keep the internet." The verdict was full.
  - Stop finished in the same second it was sent, and the status then carried `restore` with 1 restored, 0 not restorable and 0 remaining, which reads "Settings restored: 1 change put back. Your system is ready for optimisation."
  - The six Windows Update pause values were back exactly as before, and Windows listed no rule of this product.
- **Scope wording, found live:** in a session that only holds updates, the network module counts every running program that is not an updater as "kept", which is 126 here. "Kept online" would suggest a choice, so the text says "126 other programs keep the internet", which is true in both scopes. The text still says "internet cut for 4 programs" and cannot say they are updaters, because the status does not carry the block's scope. Saying so needs a new field on the network status and another protocol version. Not done.

## ADR-044 — Measured overhead and proposed budgets (GO-071)

- **Status:** Measured on 24 December 2026. **Budgets accepted by the product owner on 24 December 2026, with the trim on hide, and two of them changed on 29 December 2026.** The trim is built and measured (see the updates at the end).
- **Date:** 24 December 2026
- **Setup:** the development PC (12 logical cores, nominal 3294 MHz, Windows 11 build 26200), 1.5 hours after a restart, with the owner using Discord and other programs (whole-PC CPU 22 to 27%). No game running. The installed service of 19 December (protocol 10) and the release app at commit abff530. Each phase lasted 60 seconds, sampled every 2 seconds. The script is `tools/measure-overhead.ps1`. It reads only the counters of the product's own two processes and needs no administrator rights.
- **Two clocks, and why they disagree.** "% Processor Time" charges a whole 15.6 ms clock tick to the thread running when the tick fires. Both programs mostly wake on a timer and finish within a few milliseconds, before the next tick, so this counter undercounts them; one 2 s sample reads either 0 or 0.78% of a core. The app's exact CPU cycle count shows it: in one hidden minute it used 3.4 million cycles, about 1.0 ms, while the tick clock showed 0.0 ms. The cycle count is not readable for the service, which runs as SYSTEM, without administrator rights. The service figures below are tick-based and may be low.

| State | Process | CPU, one core = 100% | Working set | Private | Threads, handles |
|---|---|---|---|---|---|
| Idle, window open | service | 0 (tick) | 9.5 MB | 2.2 MB | 2, 124 |
| Idle, window open | app | 0.05% (tick); 0.15% from the measured 3.1 ms per telemetry sample (ADR-040) | 37.6 MB | 10.4 MB | 5 to 8, about 260 |
| Idle, app hidden | service | 0 (tick) | 9.5 MB | 2.2 MB | 2, 124 |
| Idle, app hidden | app | 0.002% (cycles: 1.0 ms per minute) | 37.6 MB after the window was shown; 24 MB if never shown | 8 to 10 MB | 4 to 5, about 253 |
| Session, app hidden | service | 0.10% (tick, includes the first pass) | not read in this run | 2.7 MB | 5, 136 |
| Session, app hidden | app | 0.29% (tick) | about 37.6 MB | 10.5 MB | 7 to 10, about 286 |

- **The session** had the background throttle and the update hold on, no game. The service picked 15 background programs to throttle (some already had a setting it leaves alone), paused Windows Update and cut 4 updaters. Stop put back 24 changes, with none left or remaining, and the six Windows Update pause values were back exactly as before. No warning or error in the service log.
- **What the numbers say.** In every state both programs together stay under 0.5% of one core, which is under 0.05% of this 12-thread CPU. The app is busier during a session because it reports the foreground program and the audio sessions to the service. Memory stays small: the service holds about 2 MB of its own, the app about 10 MB.
- **One budget is missed.** ADR-009 accepted about 30 MB of working set for the app. It is 24 MB until the window is first shown and 37.6 MB after, and hiding the window does not give it back. Most of the difference is shared Windows libraries, fonts and the drawn window, not the app's own memory.
- **Proposed budgets,** each with room above the measurement:
  - Service, idle: under 0.1% of one core and 15 MB working set. In a session: under 1% of one core and 25 MB.
  - App, hidden: under 0.05% of one core. Window open: under 1% of one core. Working set: either accept 40 MB, or keep 30 MB and have the app trim its own working set when it hides (`SetProcessWorkingSetSize` on itself, which Windows supports and which touches no other process). **Recommendation:** trim on hide and keep 30 MB, then measure again.
- **Not measured yet:** the service with a game running and the follow loop at work; the network block on; the service by cycle count, which needs an elevated run; runs longer than a minute; the first pass after Start on its own. *25 December 2026: the live runs in a Fortnite lobby have since read the service with a game running, and once with the block on (0.14 s of CPU in 60 s, 3.0 MB private, ADR-039). They were not runs of this script, and not in a match.*
- **Repeatable:** `tools/measure-overhead.ps1 -Seconds 60` measures the open and hidden states and changes nothing. With `-RunSession` it also runs one session and stops it, and prints what was put back. It refuses to run while a game is running or a session is active.
- **Found while building the script.** `Process.MainWindowHandle` names winit's hidden helper window once the main window is hidden. A close message sent to it destroyed it, and the app kept running without it. The app had to be restarted. The script finds the window by its title instead.
- **Update, 24 December 2026: budgets accepted, trim on hide built.** The owner accepted the budgets above and the recommendation. The app now keeps the 30 MB budget by giving memory back when it hides: two seconds after the window hides, if it is still hidden, it calls `SetProcessWorkingSetSize` on its own process with the "trim as much as possible" values. The pages stay in memory as standby and come back without reading the disk. No other process is touched, and a failure only means nothing is given back.
  - **Measured on the release app,** 60 seconds each, the same script:

    | State | App CPU, by cycles | App working set | Private |
    |---|---|---|---|
    | Window open | 82.5 ms per minute, 0.14% of one core | 29.9 MB at most | 10.6 MB |
    | Hidden, after the trim | 7.6 ms per minute, 0.013% of one core | 2.6 MB at most, 0.3 MB a few seconds after a second hide | 10.4 MB |

  - The window-open figure by cycles agrees with the telemetry cost measured in ADR-040 (about 0.15% of one core). The hidden figure is higher than the 1 ms of the earlier run, probably because pages taken out come back as the idle app touches them. It stays under the 0.05% budget.
  - The window was opened again after a trim: it drew normally, showed the service's latest status, and had 8.2 MB in its working set four seconds later.
  - The PC was short of memory during this run, and Windows had trimmed the service to 1.8 MB on its own, so the open-window figure may be lower than on a PC with free memory. Measure again on another PC before release.
- **Update, 25 December 2026, later: build d6e5b47 measured** with `tools/measure-overhead.ps1 -Seconds 60 -RunSession`, 16:20 to 16:24, no game, whole-PC CPU 23 to 31%. The session had the throttle and the update hold, no network block; Stop restored 68 changes with none remaining, and the Windows Update pause values were back exactly. The service figures are tick-based and may be low.

    | State | Process | CPU, one core = 100% | Working set at most | Private |
    |---|---|---|---|---|
    | Idle, window open | service | 0 (tick) | 10.3 MB | 2.7 MB |
    | Idle, window open | app | 0.10% (cycles) | 39.9 MB | 11.1 MB |
    | Idle, app hidden | service | 0 (tick) | 10.2 MB | 2.4 MB |
    | Idle, app hidden | app | 0.004% (cycles) | 3.6 MB | 11.2 MB |
    | Session, app hidden | service | 0.60% (tick) | 11.0 MB | 3.5 MB |
    | Session, app hidden | app | 0.27% (cycles) | 8.5 MB | 11.2 MB |

  - **Within the budgets:** the service idle and in a session, and the hidden app while idle.
  - **Above a budget:** the app's working set with its window open, 39.9 MB against 30 MB. The 24 December run read 29.9 MB on a PC short of memory.
  - **Not settled:** the hidden app during a session used 0.27%, as it did on 24 December (0.29%). The budget "App, hidden: under 0.05%" does not say whether it covers sessions.
- **Update, 26 December 2026: a session with a game (build 3e32e2e).** Fortnite running, network block on, 18.5 minutes, read through WMI every 10 s while a recorder also asked the service for its status: service 0.14% of one core and 10.5 MB at most, app 0.66% of one core and 37.9 MB at most. Whether the app window was open was not recorded, so the app figures are not set against a budget.

- **Update, 29 December 2026: build 4d96bf0 measured** with `tools/measure-overhead.ps1 -Seconds 60 -RunSession` on the installed app, with no input for the whole run, 5 GB of memory free before and after, whole-PC CPU 17 to 19% and no game. The session had the throttle and the update hold, no network block. Stop restored 21 changes with none remaining, the Windows Update pause values were back exactly, and the service log had no warning or error. The service figures are tick-based and may be low.

    | State | Process | CPU, one core = 100% | Working set at most | Private |
    |---|---|---|---|---|
    | Idle, window open | service | 0 (tick) | 1.6 MB | 1.5 MB |
    | Idle, window open | app | 0.10% (cycles) | 36.4 MB | 10.9 MB |
    | Idle, app hidden | service | 0 (tick) | 1.5 MB | 1.5 MB |
    | Idle, app hidden | app | 0.001% (cycles) | 2.3 MB | 10.7 MB |
    | Session, app hidden | service | 0.18% (tick) | 5.1 MB | 2.8 MB |
    | Session, app hidden | app | 0.32% (cycles) | 9.5 MB | 10.9 MB |

  - **Within the budgets:** the service idle and in a session, and the app's CPU with its window open or hidden and idle.
  - **Above a budget:** the app's working set with its window open, 36.4 MB against 30 MB. Earlier runs read 37.6 and 39.9 MB, so this is how the open window behaves and not an effect of low memory.
  - **Not settled:** the hidden app during a session used 0.32%. The budget "App, hidden: under 0.05%" does not say whether it covers sessions.
  - The service's working set is lower than on 25 December, probably because Windows had trimmed it while it sat idle. Its private memory is the steadier figure.

- **Update, 29 December 2026: the owner changed two budgets.**
  - **Working set with the window open: under 40 MB,** replacing 30 MB. The trim on hide stays.
  - **App, hidden: under 0.05% of one core applies while no session runs.** No separate CPU limit is set for the hidden app during a session.
  - With these, build 4d96bf0 meets every budget. The margin can be thin: build d6e5b47 read 39.9 MB with the window open.

## ADR-045 — Recovery matrix results (GO-073)

- **Status:** Run on 25 December 2026. Every row of the failure matrix in TESTING_RELEASE §4 has a result except a Windows restart and shutdown during a session, which need the owner's PC restarted and are left to the owner (steps below). A real ETW event loss has never been forced. *The restart was run that evening (update at the end).*
- **Date:** 25 December 2026
- **Live run today** (`tools/recovery/Test-CrashRecovery.ps1`, installed service of 19 December, release app at f1343ba, no game). Session 24 had the background throttle and the update hold on: 13 programs given EcoQoS, 9 lowered in priority, Windows Update paused, 4 updaters cut off by 8 WFP filters.
  - **App killed mid-session:** the service kept session 24 active. A restarted app connected again and later showed the service's report.
  - **Service killed mid-session (elevated, `Stop-Process -Force`):** the WFP export held 9 references to the product's provider before the kill and 0 half a second after it, so the dynamic session released every filter when the process died. The service control manager started a new instance 5.9 s after the kill. Startup recovery restored 23 changes, newest first, in one save of 2 ms, 9 ms in all, before serving the pipe. It also stopped the process trace the killed instance had left running. The new instance reported Idle with "23 restored, 0 not restorable, 0 remaining".
  - **After:** the six Windows Update pause values were exactly as before. Of the 118 processes alive before and after, none had a different priority class. The WFP export after the restart held no filter of the product. No warning or error in the service log. The app showed "Settings restored: 23 changes put back."

| Injected failure (TESTING_RELEASE §4) | Result | Evidence |
|---|---|---|
| UI closed with X | Passed | GO-014; seen again on 24 December: the window hides, tray and service stay. |
| UI killed from Task Manager | Passed | Today, mid-session; also GO-017. |
| UI loses IPC connection | Passed | GO-017: Offline shown, controls disabled, reconnects with backoff. Today the app reconnected after the service restart. |
| Service crashes during WFP apply | Passed for the dynamic session | GO-041 crash test (a killed process's session and filter both removed); today with 8 live filters. Startup checks the journal first (ADR-019). |
| Service crashes after a change | Passed | Today: process policy and Windows Update. 11 December (ADR-034): 21 programs mid-pass. The power plan restorer is the same ADR-020 path; the plan switch is skipped on this PC (no High performance plan), so it has no live crash run. |
| Interrupted apply or restore | Passed in tests | Journal crash tests kill a child at six points of apply and during a restore, and inside a batch restore (ADR-019, ADR-034). |
| Journal write fails | Passed in tests | `nothing_is_applied_when_the_record_cannot_be_saved`, `a_restore_that_cannot_be_saved_leaves_every_record_incomplete`. |
| Malformed journal | Passed in tests | `an_unusable_journal_refuses_everything_and_is_left_alone`; the service then reports the journal problem and starts no session. |
| WFP transaction fails | Passed in tests | GO-042: a failed set leaves none of it. |
| ETW event loss | Not forced | GO-021: the resync triggers exist and are polled every 5 s, but a real loss has not been produced in a test. |
| Sensor provider unavailable | Passed in tests | GO-060 tile tests: each tile says why, the others keep working. |
| Game exits unexpectedly | Passed live | Apex Legends (session 22, 19 December) and a killed test game (11 December): restored after the 30 s grace. |
| Windows shutdown or restart during a session | Restart passed; shut down **not run** | Pre-shutdown handling restores the session within 30 s (ADR-015). If it does not finish, the journal is recovered at the next start, the same path as today's crash run. Restart run live on 25 December (below). |

- **Owner steps for the restart test:** start a session with the update hold on, note the time, and restart Windows from the Start menu. After signing in, open the app: it says "Settings restored" with a count only if the service still had something to recover when it started. `C:\ProgramData\GameOptimizer\logs\service.log` should show "session N: restoring" before "service stopped", or, if the restore did not finish, "recovery restored N change(s)" after "service starting". In Settings, Windows Update should not be paused.
- **Limit of the crash script:** the service restarts itself only twice in 24 hours (install.rs). A third kill in a day leaves it stopped until started by hand, and its journal is then recovered at that start.
- **Update, 25 December 2026, later: run on build d6e5b47, with the full block** (16:13, no game). The service was killed while 19 program files were blocked and a test program at Below Normal had just started a child that no pass had recorded. No filter of the product was left after the kill or after the restart. The service was running again about 6 s later, restored 71 changes and was Idle with none remaining and no issues. The startup sweep put the child back, and parent and child ended at Normal. The six Windows Update pause values were as before the day's sessions. A test now also shows that a service that starts with a power plan change still recorded puts the plan back.
- **Update, 25 December 2026, evening: restart during a session, build 3e32e2e** (no game). The owner restarted Windows from the Start menu less than two minutes into session 31: update hold on, 4 updaters blocked, priority and EcoQoS changes on the user's programs. Eight seconds later the service had run its pre-shutdown restore: the network rules were released, Windows listed none of the product's, and the Windows Update pause was put back. All 60 journal records of the session were closed before the service stopped, 49 restored and 11 not restorable because their programs had ended. The service started about 135 s after boot (delayed start), had nothing to recover, and reported Idle with no issues. The six pause values matched those from before the session, and the log has no warning or error. The app shows no restore message in this case. Not tried: a shut down during a session (Fast Startup is off on this PC). If a restore did not finish at shutdown, recovery would wait for the delayed start; that has not happened.
- **Update, 29 December 2026: restart during a session with the re-enabled switches, build 4d96bf0** (no game). The owner restarted Windows from the Start menu 27 s after session 37 started, with the throttle, the update hold (4 updaters blocked), Nagle on 5 adapters and hard disk sleep set to Never. The High performance switch was also on and was skipped, as this PC has no such plan. The pre-shutdown restore released the network rules, with none of the product's listed after, and put back the 7 machine changes in 62 ms: none not restorable, none failed. Changes to programs were put back or ended with their programs. The service started again 2 minutes 15 s after boot (delayed start) with nothing to recover. The power plan, the hard disk and Wi-Fi settings, the Nagle values, the number of GPU preference values and the six Windows Update pause values were identical to those recorded before the session.

## ADR-046 — Programs started by a game launcher are protected (GO-074)

- **Status:** Implemented in the classifier on 25 December 2026; unit tests pass. Installed on the development PC on 25 December 2026, with the narrowing below.
- **Date:** 25 December 2026
- **Context:** The GO-074 review of the service log found that on 10 December, before Fortnite was in the game list, the background policy set EcoQoS on the Fortnite client while it was not in front, and its priority change failed with "Access is denied" because Easy Anti-Cheat protects the process. A game not in the list was protected only while it was in front or playing sound. That is against the product's rule never to change a game or its anti-cheat, and the failed attempt touched an anti-cheat-protected process.
- **Decision:** rule 8 of the classifier now protects a program whose parent chain, up to 32 levels, holds a running program on the protected list as a game launcher (Steam, Epic, Battle.net, EA, Ubisoft, Riot Client, the Xbox app, a game's own launcher such as `FortniteLauncher.exe`), as it already did for a running listed game. The category is game dependency, and the reason names the launcher. Parent links are checked against creation times, so a launcher that exited and whose process ID was reused protects nothing.
- **Effect on the network block:** every protected program keeps the internet (ADR-039), app updaters aside, which are cut by file name (ADR-041). So a game started from a launcher keeps it even when it is not in the game list. This narrows the known issue of ADR-039 that an unlisted game loses the internet.
- **Cost:** what a launcher starts that is not a game is also left alone, for example a web page a launcher opened in the browser, which then becomes the browser's child. That makes the throttle cover slightly less than ADR-032 intends, in exchange for never touching a game. The owner can review this.
- **Not covered:** a game started without a launcher, from a shortcut straight to its file. It is still protected only while in front or playing sound, and the game list remains the way to protect it.
- **Narrowed, 25 December 2026 (M7 review):** the review found the cost above was wider than written. A browser opened from Steam while no browser ran became the launcher's child, so the whole browser, and under the network block every process with its file name, escaped the throttle and kept the internet. Wallpaper Engine, started by Steam, did the same. And `is_child_of` accepts a parent when either creation time is unknown, so a reused PID could chain up to a launcher. Now the launcher rule does not reach through a browser (Firefox, Chrome, Edge, Brave, Opera, Opera GX, Vivaldi, Internet Explorer) or Wallpaper Engine, and it needs known creation times on every link up to the launcher. The rule for a listed game is unchanged. Test: `a_launcher_does_not_protect_browsers_or_unknown_links`.

## ADR-047 — Unsigned private beta (GO-076)

- **Status:** Decided by the product owner, 25 December 2026.
- **Date:** 25 December 2026
- **Context:** GO-076 asked for signed binaries and installer. There is no code-signing certificate, and the owner wants testers to use the product before buying one.
- **Decision:** the first release is a private beta, unsigned. The owner sends the package zip to testers of the owner's choice. There is no public download page. A code-signing certificate is required before any public release, and the steps in RELEASE_SECURITY_REVIEW.md, Signing, then apply.
- **Alternatives considered:** buying a certificate before the beta, which delays the beta and costs money before the product is tried by anyone but the owner; a public unsigned release, refused because strangers would meet SmartScreen warnings with no reason to trust the package.
- **What testers will see:**
  - SmartScreen may say "Windows protected your PC" when the app first starts. "More info", then "Run anyway", starts it.
  - On a PC with Smart App Control turned on, Windows may block the unsigned app and scripts with no way past the block. Such a tester is left out of the beta rather than asked to change that setting.
- **Integrity:** `SHA256SUMS.txt` inside the zip catches a damaged download but not a changed zip. The owner should send the zip's SHA-256 to each tester by a different channel from the zip, so a tester can check it with `Get-FileHash`. Which channel is the owner's choice and is still open.
- **Consequences:** the release gate "installer and binaries signed" (TESTING_RELEASE.md §6) applies to the public release, not to the beta. The service checks no signatures, so nothing in the code changes. The product stays proprietary (ADR-014).

## ADR-048 — Reporting another program's rules that override the block (GO-047)

- **Status:** Built in source, 27 December 2026. Not yet installed or run against another firewall.
- **Date:** 27 December 2026
- **Context:** GO-047 asks that conflicts with other firewalls be detected and reported, and that the product never disable another firewall. The owner asked to proceed with the milestone without being asked, so this takes the reporting route rather than recording the lack of detection as a limit.
- **How Windows decides** (Microsoft's "Filter arbitration" page): sublayers are weighed from the highest weight down, and a Block overrides a Permit, except a hard Permit in a sublayer weighed first, which a lower sublayer cannot override. A Permit is hard when its filter has `FWPM_FILTER_FLAG_CLEAR_ACTION_RIGHT`. A callout decides at run time and may return a hard Permit.
- **Decision:**
  - `wfp::contenders` reads every filter of other programs at the two connect layers, IPv4 and IPv6, with the sublayer weight and provider name of each. It counts a hard Permit or a callout in a sublayer weighed at or above this product's (0x2000). It reads only: no other program's object is changed or removed, and the delete path still refuses any filter that is not the product's.
  - The service asks at Start and with every 30 s rule check. A hard Permit that names no program, or names a program the block cuts off, raises the issue `NetworkRulesOverridden` (protocol 13). The card then starts with "Another firewall may let blocked programs online." and the session is shown as a partial success. It clears when the rule is gone, at Stop, and when the block ends.
  - Callouts are written to the service log once a session and not shown. Whether they let anything through is decided while they run. The live block run of 25 December held with NetLimiter and Windscribe running, so showing every callout would warn of a conflict that did not happen.
- **Alternatives considered:** recording the lack of detection as a documented limit; a live probe that connects as a blocked program, refused because it would send traffic as a real program the user runs; raising the product's sublayer weight, refused because it would put the product's rules above security products' (ADR-027).
- **Tested:** unit tests for the rule (weights, hard and soft Permits, callouts), for the Blocker (any program, a blocked one, an unblocked one, gone again, released) and for the service (raised, cleared, cleared at Stop), and the app text. An elevated test adds three test Permits in temporary sublayers in a dynamic session, naming a program on a volume that does not exist and one port, and checks that only the hard one weighed first is found; it also prints what this PC has. It has not run yet: it needs administrator rights.
- **Elevated run, 27 December 2026:** passed. Only the hard test Permit weighed first was found. On this PC (Windows 11 build 26200, with the NetLimiter and Windscribe services running) no rule of another program, hard Permit or callout, was weighed at or above this product's sublayer, so the issue is not raised here and no callout is logged. The Windows Firewall coexistence test and the ownership test passed in the same run.
- **CI, 27 December 2026:** the elevated test also passed on the CI runner (windows-2025, administrator), and it listed no rule of another program that could override the block. So a clean Windows install does not raise the issue by itself.
- **Not known yet:** what other PCs and other firewalls have. No third-party product has been set up to make a hard Permit, so the live path from such a rule to the card is shown by unit tests only.


## ADR-049 — "Improve input delay": trimming background programs' memory (GO-080)

- **Status:** Built on the product owner's decision, 29 December 2026. Off by default. Benefit not measured.
- **Context:** On 13 and 29 December, during Apex Legends, the development PC had under 1 GB of memory free and Windows read pages back from disk while the game ran. The owner reported input delay. The owner chose a memory trim of background programs and named the switch "Improve input delay", under Background processes.
- **Decision:** when the switch is on, each process the background policy may change has its working set trimmed once, with `SetProcessWorkingSetSize(-1, -1)`. That is Windows' documented "remove as many pages as possible".
  - **Same targets as the throttle.** The trim runs behind the same gates as the background policy (ADR-024, ADR-032). It never reaches the game, anti-cheat, launchers, security software, Windows itself, this product, other users' programs or a program in use. It works with "Throttle idle apps" on or off.
  - **Once per process per session,** when the policy first looks at it.
  - **Nothing is journaled.** The trim sets no limit and changes no setting. Windows keeps the pages on its standby and modified lists and gives them back when the program touches them. So there is nothing to record or put back, and Stop does not touch it. This is the one step of the policy that is not a journaled `Action`. OPTIMIZATION_SAFETY §1 asks for a saved state and an inverse operation; here Windows' own paging is the inverse, and a test shows a trimmed program keeps running.
  - **Not a standby purge.** OPTIMIZATION_SAFETY §5 forbids purging standby memory (ADR-026). The trim does the opposite: it adds pages to the standby list.
  - **Measured as it runs.** The log gives each program's working set before and after, and the memory available before and after each pass.
- **Risks:** a trimmed program is slow for a moment when it is used again, while its pages come back. Its dirty pages may be written to the page file, which is disk writes at Start. It may not help: Windows trims working sets itself when memory runs short.
- **Tested:** a real program is trimmed and keeps running; one that ended is skipped; a reused process ID is not trimmed. With the trim alone nothing is journaled and the priority is unchanged; with both switches only the throttle is journaled. A protected program and one in use are not trimmed. The status reports the `memory_trim` module only when the switch is on (protocol 14).
- **Not known yet:** whether it lowers input delay or page reads in a game. GO-080 needs a before and after.

## ADR-050 — Wi-Fi background scan off and streaming mode on for a session

- **Status:** Installed 30 December 2026. A live session set and restored both values. Measured in Fortnite: no gain in ping or frames.
- **Date:** 30 December 2026
- **Context:** In the Fortnite test of 30 December the Wi-Fi switch changed nothing on the development PC: the plan value was already Maximum Performance. The owner asked to improve the switches that showed no gain. In the same test the router answered in 2 ms at the median, with 15 jumps to 8 to 35 ms in about 17 minutes. A Wi-Fi background scan takes the radio off its channel and is a known cause of such spikes. That is a likely cause here, not a proven one.
- **Decision:** when "Disable Wi-Fi power saving" is on, the session also sets two Native Wi-Fi settings on each connected interface: `wlan_intf_opcode_background_scan_enabled` to false and `wlan_intf_opcode_media_streaming_mode` to true.
  - **Journaled and restored** like any other change (`set_wifi_scan`, module `wifi_power`). Restore writes back the values read before, only while they are still the session's.
  - **One client handle** is held from Start until the restore. Windows applies these settings while any client asks for them.
  - **Reconnects.** Windows resets both when the interface disconnects. The service checks every 30 s and sets them again. A restore while disconnected writes nothing and closes the record, since Windows has already reset the values.
  - **No link drop, no adapter restart, no driver.** `wlanapi.dll` is loaded only when needed, so the service starts on a PC without the wireless service.
  - **Not on the protocol.** The switch and its module name are unchanged.
- **Risks:** while the scan is off, Windows may not look for a better access point until the session ends or the link drops. If the service is killed, Windows may keep the settings until the next disconnect; recovery writes the old values when the service starts.
- **Seen live:** on the development PC, build 4cde2bd, the SYSTEM service set both values, read them back and restored them.
- **Measured, 30 December 2026:** Fortnite on the development PC, 20 minutes in 2-minute blocks, off and on in the order off on on off. Medians of 5 blocks each:
  - Finished Wi-Fi scans a block: 2 off, 0 on. The change does stop the scans.
  - Router ping every 100 ms: median 2 ms both; spikes of 10 ms or more 2.7 a minute off and 3.3 on; worst ping in a block 35 ms off and 39 on; nothing lost.
  - Frames: 88.8 and 89.7 a second; PC latency 23.8 and 23.9 ms.
  - So the background scans do not cause this PC's spikes. Their cause is not known.
- **Not known yet:** whether the settings revert when the handle closes.

## ADR-051 — Energy preference where there is no High performance plan

- **Status:** Installed 30 December 2026. A live session wrote nothing, as the power mode already asked for full performance. Not measured on a PC in the Balanced mode. Amends ADR-025.
- **Date:** 30 December 2026
- **Context:** Windows hides the High performance plan on PCs with modern standby, so the "High Performance power plan" switch did nothing on the development PC. The owner asked to improve the switches that showed no gain.
- **Decision:** when the High performance plan is absent, the session sets the active plan's plugged-in processor energy performance preference to 0 (favour performance), through `PlanValue` like the other plan values (`set_energy_preference_ac`, module `power_scheme`). It touches neither the minimum processor state nor core parking.
  - **The Windows power mode wins.** A power mode such as Best performance lies over the plan. When the active mode holds its own preference, nothing is written: the log says it already asks for full performance, or that the mode decides.
  - **Where the plan exists** the switch still changes to it, as in ADR-025.
  - **Reading the mode** means reading one registry value under `Control\Power`. The source scan that keeps the product away from service keys has a narrow exception for that line.
- **On the development PC:** the active plugged-in mode is Best performance, whose preference is already 0. The switch therefore still changes nothing here.
- **Not known yet:** any measured gain on a PC in the Balanced mode.
- **Open for the owner:** Windows' High performance plan ships a 100% minimum processor state, which OPTIMIZATION_SAFETY §5 says not to force (noted in ADR-025).

## ADR-052 — Graphics preference of known games set at Start

- **Status:** Installed 30 December 2026. Not yet run with a game with this switch on. Amends ADR-040.
- **Date:** 30 December 2026
- **Context:** a game reads its graphics preference when it creates its graphics device. The session wrote it only once the game was running, so the write raced the game's start, and a game already running needed a restart.
- **Decision:** the service keeps the paths games have run from in `game-paths.json` in its data folder (at most 32). At Start, with the switch on, it sets the preference for each remembered path whose program is still on the game list and on disk. It is journaled and restored as before. A game not seen before is handled as before.
- **Limit:** the path is learnt in a session with the switch on, so a game's first such session still races.
- **On the development PC:** Fortnite already has the preference, so nothing changes.

## ADR-053 — Public repository and public beta download

- **Status:** Decided by the product owner, 30 December 2026. Amends ADR-014 and ADR-047.
- **Date:** 30 December 2026
- **Context:** the owner is showing the project in a portfolio and wants people to install it.
- **Decision:**
  - The repository will be made public. The product stays proprietary, all rights reserved, with no LICENSE file.
  - An unsigned setup wizard is offered for download from a Google Drive link in the README. This replaces "there is no public download page" and "a certificate is required before any public release" (ADR-047).
  - The wizard runs the package's own `Install.ps1` and opens the owner's portfolio page after a successful install.
  - The hand-run test files (`crates/process-engine/tests`, `Test-Benchmark.ps1`, `tools/recovery`) were removed at the owner's request. They are in the git history. The automated tests stay.
- **Consequences:** people who download it meet SmartScreen warnings, and PCs with Smart App Control may block it. The product has been installed on one PC only (GO-077 is open). No written terms of use exist for people who download it. Slint's attribution is met by the About page, so ADR-014's Slint choice stands.
