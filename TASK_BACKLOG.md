# Development Task Backlog

**Status:** Initial ordered backlog  
**Rule:** Complete tasks in dependency order. Security, rollback, and measurement tasks are not optional cleanup.

Each task has an ID, implementation intent, and acceptance criteria. Tasks may be split into smaller issues once the repository is created.

## M0 — Product decisions and repository setup

### GO-001 — Confirm v1 platform and minimum Windows version
- **Status:** Done (ADR-012, docs/SUPPORT_MATRIX.md).
- Record the minimum Windows version and architecture(s) supported.
- **Acceptance:** support matrix is documented and CI/test machines match it.
- **Dependency:** none.

### GO-002 — Review and approve the visual UI draft
- **Status:** Done (ADR-010). Toggle conflicts are tracked in ADR-011.
- Map the supplied mock-up to the UI specification.
- Lock window dimensions, navigation, states, and theme options.
- **Acceptance:** approved screen/state list and assets are recorded.
- **Dependency:** UI draft from product owner.

### GO-003 — Resolve open product decisions
- **Status:** Done (ADR-010, ADR-011, ADR-013).
- Decide startup visibility, game auto-activation, first-release network mode, and Exit-while-active behaviour.
- **Acceptance:** decisions recorded in `docs/DECISIONS.md`.
- **Dependency:** GO-001, GO-002.

### GO-004 — Create repository and documentation baseline
- **Status:** Done. README, docs/, CONTRIBUTING.md, issue templates and a licence placeholder (ADR-014) are in place.
- Add root README, docs, task backlog, licence decision placeholder, contribution notes, and issue templates.
- **Acceptance:** a new contributor can understand the product and development workflow from the repository.

### GO-005 — Establish Rust toolchain and CI
- **Status:** Done locally: toolchain pinned and `.github/workflows/ci.yml` added. The workflow has not run yet, because the repository has no GitHub remote.
- **25 December 2026:** out of date: the repository is on GitHub and the workflow runs there. Its test step had failed for days: the elevated WFP tests put their scratch copies on another drive from the test program, and the runner's temporary folder is an 8.3 path. The copies now sit beside the test program, and CI runs the tests with `--no-fail-fast`. On the first run with this fix all 36 network tests passed, and 18 service tests failed on two test assumptions: the runner starts programs at Below Normal and uses High performance. The tests now set their own priority and plan.
- Pin Rust 2024 toolchain; add format, lint, test, and Windows build checks.
- **Acceptance:** CI runs `cargo fmt --check`, Clippy, unit tests, and a Windows target build.

## M1 — Native application foundation

### GO-010 — Create Cargo workspace and crate boundaries
- Create only the crates needed for the first vertical slice.
- **Acceptance:** workspace builds on the selected Windows target; dependency direction is documented.
- **Done (27 December 2026, review).** The workspace builds and tests on Windows 11 x64 (and on CI, windows-2025). The dependency direction is now written in ARCHITECTURE §3, and a source scan test fails on any workspace dependency it does not allow.

### GO-011 — Implement structured logging
- Add bounded structured logs with session/operation correlation.
- **Acceptance:** logs record errors and state transitions without high idle I/O or unnecessary personal data.
- **Done (27 December 2026, review).** The service log is capped at 1 MB with one older file kept, lines carry the session id, Start, Stop and state changes are logged, and the idle service wrote nothing for 11 minutes after install. Four lines that could print a full path, and so the account name, now print the file name only (GPU preference, two for a failed block, another program's rule).

### GO-012 — Implement versioned configuration schema
- Add defaults, validation, schema version, and migrations.
- **Acceptance:** invalid settings are rejected safely; old schema migration is tested.
- **Done (27 December 2026, review).** UI settings and the game list carry a schema version and are validated; an invalid file or an unknown version falls back to defaults (UI) or is refused and left untouched (game list), with tests. Only schema 1 exists, so the one migration tested is a file from before the keep-online list. Limit: an invalid UI settings file resets every UI setting, the keep-online list included.

### GO-013 — Build UI window shell
- **Status:** Preview built (`crates/optimizer-ui`). All custom controls are keyboard-focusable, with a visible focus ring.
- Implement main window, layout containers, controls, and theme plumbing.
- **Acceptance:** UI opens, resizes as designed, and does not use Electron/WebView runtime.
- **Done (27 December 2026, review).** The window is the fixed 760 × 480 of the approved design (UI_SPEC §1), built with Slint's software renderer: no Electron or WebView in the dependencies. Opened on every installed build.

### GO-014 — Implement notification-area icon and menu
- **Status:** Implemented. Hide on X, single instance and zero CPU while hidden verified. Exit restores a preview session before quitting. Windows shutdown/sign-out behaviour is not yet tested, and final tray icon art is pending.
- X hides the main window; tray Open restores it; tray Exit invokes deliberate shutdown.
- **Acceptance:** repeated hide/restore works; tray icon is cleaned up on exit; hiding does not stop the service.
- **Done (27 December 2026, review).** Hide on X and tray Open are verified, hiding leaves the service alone, and the tray icon is removed when the app ends, as it is dropped when `main` returns. Not tested: Windows sign-out and shutdown with the app open. The icon art is still a placeholder.

### GO-015 — Implement Windows Service skeleton
- **Status:** Implemented (`crates/optimizer-service`, ADR-015): `install`, `uninstall` and `run` commands, plus SCM Stop and Pre-shutdown handling. Verified on 8 December 2026 under the real SCM: install, config (LocalSystem, only `SeChangeNotifyPrivilege`, service SID, delayed auto-start, crash restart), and Stop with an active session restoring it in about 0.3 s. Crash test passed: force-killing the service during an active session made the SCM restart it after about 6 s (event log: "terminated unexpectedly... Restart the service"), and it came back Idle. The service accepts Pre-shutdown with a 30 s timeout configured. Note: with no recovery journal yet (GO-030) the killed session is simply dropped; that is harmless today because no modules change the system. Not yet tested: a real Windows restart with an active session, and upgrade over a running install.
- Add install/start/stop handling and service status reporting.
- **Acceptance:** service starts/stops correctly and handles SCM shutdown callbacks.
- **Done (27 December 2026, review).** Install, start, stop, Pre-shutdown and crash restart were verified under the real SCM (above), and the recovery matrix (ADR-045) ran on later builds.

### GO-016 — Implement secure Named Pipe IPC
- **Status:** Implemented. Restrictive ACL, remote clients rejected, first-instance check, versioned typed messages (`optimizer-core::protocol`), 64 KiB frame limit and request IDs. Verified against the installed service: a standard user can read/write the pipe but cannot create a competing instance (access denied), and the release UI accepts the real service's process. With the service stopped and a fake pipe server reporting an ACTIVE session, the release UI showed Offline; this was not confirmed against a control case proving the fake server was accepting connections, so treat it as likely rather than proven.
- Add ACLs, typed messages, protocol versioning, bounded frames, request IDs, and validation.
- **Acceptance:** authorised UI can connect; unauthorised clients and malformed commands are rejected.
- **Done (27 December 2026, review).** Pipe ACL, remote clients refused, frame limit, unknown commands, extra fields, a garbage body and a wrong protocol version refused, each with a test. The note above about the fake server stays a likely, not a proven, result.

### GO-017 — Implement service/UI reconnect and health state
- **Status:** Implemented. The UI shows Offline with controls disabled, reconnects with backoff (up to 10 s), and shows only service-reported state. Tested: UI killed and restarted mid-session, and service stopped.
- Handle service unavailable, restart, and UI reconnection.
- **Acceptance:** UI reports disconnected/reconnected states and does not falsely display successful operations.
- **Done (27 December 2026, review).** As above; the UI shows Offline and only what the service reports.

### GO-018 — Implement optimisation session state machine
- **Status:** Implemented in `optimizer-core::session` and owned by the service. Duplicate Start and Stop are tested. No modules are applied yet.
- Add Idle, Preparing, Active, Restoring, and Attention Required states.
- **Acceptance:** duplicate Start/Restore requests are safe and state transitions are unit-tested.
- **Done (27 December 2026, review).** Duplicate Start and Stop are safe and the transitions are unit tested. The note above that no modules are applied is out of date: the modules came with M3 to M5.

## M2 — Game and process awareness

### GO-020 — Implement ETW process event collector
- **Status:** Implemented (`game-detection::sys::ProcessTrace`, ADR-016). Tested elevated: start and stop events carry (PID, creation time, parent, session, NT image path). Events arrive 1.0 to 2.7 s after the process starts or exits. A session left by a killed run is replaced. An external `logman stop` is reported as the trace ending. Without admin it fails cleanly with access denied and leaves no session. Also works in the installed service with only SeChangeNotifyPrivilege. There a listed game was seen about 2.9 s after it started, and its exit about 1.8 s after it ended. Tracing runs only during a session (ADR-017).
- Subscribe to process start/stop events and handle session shutdown.
- **Acceptance:** events include a validated process identity; ETW failure is reported cleanly.
- **Done (27 December 2026, review).** As above. Limit seen live (26 December): Windows can refuse the trace at Start (access denied), and the session then reports that it cannot follow its game.

### GO-021 — Implement process snapshot/resynchronisation
- **Status:** Implemented (`sys::snapshot`, `ProcessTracker::reconcile`). Resync triggers: RT_LostEvent records, and the session's lost counters polled every 5 s. Tested elevated: 287 processes tracked, all with readable creation times. ETW creation time equals `GetProcessTimes`, so snapshot entries match later stop events. Real event loss has not been forced in a test.
- Enumerate existing processes at service startup and after ETW event loss.
- **Acceptance:** tracking state reconciles with the current process list.
- **Done (27 December 2026, review).** Reconcile against a snapshot is tested elevated. Real event loss has not been forced.

### GO-022 — Implement process identity and PID-reuse protection
- **Status:** Implemented (`identity`, `tracker`). Unit tests: a stale stop is ignored, a reused PID reports the old process stopped and the new one started, an old key never resolves to the new process, and a reused parent PID is not a parent.
- Track PID together with creation identity/time and executable identity.
- **Acceptance:** a reused PID cannot inherit the previous process's optimisation state.
- **Done (27 December 2026, review).** As above.

### GO-023 — Implement game profile model
- **Status:** Implemented.
  - Model, validation and matching: `profile` (ADR-016), with unit tests and an elevated `watch` test.
  - Storage: `profiles.json` in the service's secured data folder, `%ProgramData%\GameOptimizer` (ADR-017).
  - Editing: Settings → **Add game…** opens the Windows file picker; the service validates and saves the game. Tested through the release UI: add, duplicate refused with the reason shown, and remove.
  - Not yet: editing dependencies and renaming games in the UI.
- Store game executable identity and optional launcher/anti-cheat/dependency associations.
- **Acceptance:** profiles are versioned and validated; unknown dependencies are not automatically trusted.
- **Done (27 December 2026, review).** The game list is versioned and validated. A launcher or anti-cheat is trusted only by the built-in lists or as a child of a known launcher (ADR-046), never because a profile names it. Not built: editing dependencies and renaming in the UI.

### GO-024 — Add foreground game context
- **Status:** Implemented (ADR-018). The UI reports the foreground process through an event hook during sessions. The service checks it against its process list and the UI's Windows session, uses it to choose between several running games, and marks whether the followed game is in the foreground. It never ends a session. Tested on the installed service with the release UI on a real desktop.
- Use foreground window/process information as a supporting detection signal.
- **Acceptance:** foreground context does not replace ETW lifecycle tracking and handles access failures.
- **Done (27 December 2026, review).** As above; the foreground only picks between running games and marks the followed one, and a report the service cannot match to its process list or to the app's Windows session is ignored (tested in the service and the follower).

### GO-025 — Implement manual Start Optimisation request flow
- **Status:**
  - Start and Stop work end to end through the service.
  - A session follows a game from the game list, and Home shows which one. The session restores itself 30 s after the game closes (ADR-017).
  - Tested on the installed service: follow and restore, a returning game cancelling the restore, Stop during the wait, upgrade with an active session, and 20 rapid start/stop cycles.
  - With several listed games running, the session follows the one brought to the foreground (GO-024, ADR-018).
- Connect home-page button to service session creation.
- **Acceptance:** user action produces service-confirmed Preparing/Active/Failure states.
- **Done (27 December 2026, review).** As above; Start shows the service's Preparing, Active or failure, never its own.

## M3 — Recovery and safe resource controls

Note, 25 December 2026, for M3 to M5: the Fortnite runs and telemetry readings of that day used the installed build (commit dcfac37, service protocol 10). The crash recovery run of ADR-045, earlier that day, used the service of 19 December. The source changes of 25 December (commit 6007e69) are in neither, and they move the protocol to 11. They compile, clippy is clean, 353 workspace tests pass, and the 3 ignored ones passed when run by hand. Tests that need administrator rights returned early without testing anything. The new build is not installed, and nothing in it has been run live or seen on screen. An item below is marked Done only when the milestone review of that day found each of its criteria shown.

25 December 2026, later: build d6e5b47 (protocol 11), which includes those source changes, was installed over the old one, run live with no game and read on screen. After that, about 45 tests were added and some faults fixed: a greyed-out button could be activated from the keyboard or a screen reader; the network pass could skip a 2 s tick; a rule for a program started through a short 8.3 path named it by the short names; and the update note gained a sentence about Edge and Microsoft 365. These later changes are committed and pushed. They were installed at the end of that day as build 3e32e2e and have not been run live or seen on screen, so "not installed" in an entry below means not in d6e5b47. `cargo fmt` and clippy are clean, and `cargo test --workspace` gave 399 passed, 0 failed and 4 ignored (hand-run, read-only). Without administrator rights the elevated network tests and one service test return early. An item marked Done later that day rests on these tests and the runs on d6e5b47, and its entry says which.

### GO-030 — Implement durable recovery journal
- Persist original state before every temporary change.
- **Acceptance:** crash/restart tests recover incomplete records; writes are atomic and schema-versioned.
- **Status:** Done (25 December 2026, evening; below). Implemented (`optimizer-service::journal`, ADR-019). The journal is a versioned file in a private folder, replaced atomically on every save (the mark to Applied is saved with the next save, and a restore saves once, ADR-034). Incomplete records are restored at service start, before any session, and again by Stop. A journal that cannot be read is never overwritten and blocks sessions. Tested with unit tests, crash tests that kill a child process at six points of an operation and inside a batch restore, and on the installed service (recovery, damaged and newer files, session numbering across restarts, folder access as a standard user).
- **Review:** a six-lens review of the first version found 13 issues, all fixed (compact file with limits that fit together, checked numbers, unknown modules kept, save retry, file owner check, non-blocking Start, uninstall guard, clearer UI messages, protocol 5). Re-tested on the installed service (ADR-019).
- **Not yet covered:** power loss on real hardware and a real Windows restart with an incomplete record are untested.
- **25 December 2026:** not marked Done. Recovery after a killed process and a restarted service is shown by tests, and live on the service of 19 December, which was killed mid-session and restored 23 changes (ADR-045). The schema version is shown by tests. Atomic writes are only partly shown: no test interrupts a save. Still needs the owner: a Windows restart or shutdown during a session (steps in ADR-045). Power loss stays a recorded limit unless it is tested on hardware.
- **Changed in source (25 December 2026):** a service that starts after a crash also restores programs that inherited Below Normal from ones the journal still lists as lowered (ADR-033 update). Unit tested on real processes, not yet run live.
- **Limit:** a child of a program whose record had already been closed, or that had exited before the service started again, is not found. ADR-033 lists one narrower case too. A test shows the exited case; the others come from reading the code.
- **25 December 2026, later:** not marked Done. Atomic writes are now shown by tests: a save replaces the journal and never writes into it, and 40 kills of a saving process, some inside a save, never left the journal missing or a record cut off. That is a killed process, not lost power. Live on build d6e5b47, the service was killed mid-session with the network block on. When it started again it restored 71 changes, with none remaining, and its startup sweep put back a program that had inherited Below Normal. Only a Windows restart or shutdown during a session is still untried (owner; steps in ADR-045).
- **25 December 2026, evening:** Done. The owner restarted Windows during a session on build 3e32e2e. The service restored everything before it stopped (60 records: 49 restored, 11 whose programs had already ended), the update pause among them, released the network rules, and found nothing to recover after boot. With the crash tests this meets the acceptance. Still untried: a shut down during a session, a restart that leaves a record incomplete, and lost power.

### GO-031 — Implement generic reversible-operation interface
- Define prepare/apply/verify/restore/result contract for modules.
- **Acceptance:** modules cannot apply changes without a durable recovery record.
- **Status:** Done (`optimizer-service::operation`, ADR-020). Modules implement `read` and `write` per kind of change; `apply` and `OperationRestorer` drive the lifecycle. `write` needs a `Recorded` proof that only exists once the record is on disk. 17 unit tests with a fake target, including a check inside every write that the record is already on disk. Used by the priority, EcoQoS, power plan and update pause modules (GO-033, GO-034, GO-036, GO-039).
- **25 December 2026:** checked against the code, the acceptance is met. The network rules are not journaled, by design: they end with the service's WFP session (ADR-039).

### GO-032 — Implement protected-process classification
- Add protected categories and reasons for skip decisions.
- **Acceptance:** audio, security, display, input, networking, storage, driver, game and anti-cheat dependencies are protected by default.
- **Status:** Done (`process-engine`, ADR-021). A fail-closed classifier: a process is unprotected only when everything about it was read and nothing protects it, otherwise it is protected with a category and a reason for the skip log. Protected by default: audio, security, display, input, networking, storage, driver, game and anti-cheat dependencies, launchers, Windows components, service accounts, programs started by a game, other sessions, the foreground program and programs with an audio session. 27 unit tests and a live run over this machine's real process list. Run as the service in the M3 live tests. The service cannot see the user's audio sessions from session 0, so the UI reports them (protocol version 8, ADR-021).
- **Review:** fixed the game list outranking critical rules, unknown session or foreground leaving processes unprotected, the Windows folder assumed by name, and audio errors without the device. Added anti-cheat client name endings after a live run with a game running (ADR-021).
- **25 December 2026:** the acceptance is met. Later additions: more helper names (ADR-036), and what a game launcher starts is protected too, except through browsers and Wallpaper Engine (ADR-046). In the live run of that day Fortnite stayed at Normal priority. Limits: the lists are kept by hand, and audio protection needs the app running, without which nothing is applied (ADR-021).

### GO-033 — Prototype process priority read/apply/restore
- Implement only narrowly scoped, explicitly approved targets.
- **Acceptance:** prior state is restored; Realtime is impossible through policy validation.
- **Status:** Done as a prototype (`optimizer-service::priority`, ADR-022). It lowers an approved, unprotected process from Normal to Below Normal and nothing else, through the journal and operation interface, and restores it by Stop, shutdown or recovery. Realtime cannot be expressed: no such value exists, a record naming it cannot be read, and a process found at Realtime is never touched. 8 tests on real child processes: lower and restore, recovery after the service dies, a changed or ended process left alone, priorities set on purpose left alone, unapproved and protected processes refused, a reused process ID never touched. Wired into sessions by GO-035.
- **25 December 2026:** both acceptance criteria are met. Live: the installed service, running as SYSTEM, lowered and restored processes of the signed-in user (ADR-024, ADR-034, ADR-045, and the run under GO-035).

### GO-034 — Prototype EcoQoS read/apply/restore
- Use supported process power-throttling APIs for safe background targets.
- **Acceptance:** QoS state is recorded/restored; no claim of guaranteed E-core placement.
- **Status:** Done (25 December 2026, later; below). Implemented as a prototype (`optimizer-service::ecoqos`, ADR-023). It sets EcoQoS on an approved, unprotected process whose execution speed Windows decides, and nothing else, changing only the execution-speed bit and keeping the process's other throttling policies. Recorded in the journal by state name and restored by Stop, shutdown or recovery. The approval, identity and protection gates are now shared with the priority module (`process_target`). 7 tests, 6 on real child processes, with the state read back from Windows. Docs and code make no core-placement claim. Wired into sessions by GO-035.
- **25 December 2026:** recording and restoring the state is shown by tests, and live: the installed service, running as SYSTEM, set and restored EcoQoS on processes of the signed-in user (ADR-024, ADR-034, ADR-045, and the run under GO-035). "No claim of guaranteed E-core placement" is only partly shown: a search found no such claim in the product, and no test guards it.
- **25 December 2026, later:** Done. Both criteria are shown. A test now fails if the app's screen, its text code or the user guide says that programs run on efficiency cores. A test also shows that a program started by a throttled one does not inherit EcoQoS.

### GO-035 — Implement background-app policy model
- Add allowlisted app actions and skip explanations.
- **Acceptance:** no arbitrary process kill/suspend; every action is reversible or app-supported.
- **Status:** Done (26 December 2026, with an accepted limit; below). Implemented (`optimizer-service::background`, ADR-024). A fixed list of background helpers (sync clients, updaters, helpers), each allowing EcoQoS and Below Normal priority, the only two actions, both reversible with registered restorers. Applied during a session to listed processes as they appear, once the foreground is confirmed, behind the shared gates; every skip is logged and counted. The UI's "Throttle idle apps (EcoQoS)" toggle is sent with Start (protocol 6) and the UI reports what was changed. Tested live on the installed service, including restore by Stop and recovery after the service was killed mid-session.
- **Changed 9 December 2026 (ADR-032):** the owner replaced the fixed list with a blanket throttle. Every program in the user's session that the classifier does not protect gets EcoQoS and Below Normal. Every process of the foreground program and of programs with an audio session is skipped. A throttled program the user switches to, or that starts sound, gets its changes back at once. Changes of a process that exits are closed in the journal. At most 384 processes at a time; the journal holds 1024 open records. Unit tests pass. Run live on the installed service since: 10 December (ADR-033), 11 December (ADR-034, ADR-037), 19 December (docs/COMPATIBILITY.md) and 25 December.
- **25 December 2026:**
  - **Live** (installed build, Fortnite in the lobby): the first pass looked at 113 programs and changed 35. In all, 30 programs were newly Below Normal and 35 newly in efficiency mode, and Fortnite stayed at Normal. Stop restored 66 changes; 2 could not be restored because the stand-in updater of GO-039 had exited. No process differed from before the session.
  - **Acceptance:** both criteria are only partly shown. A search found no service or app code outside tests that ends or suspends a process, but no test would fail if such a call were added. Both actions are reversed in tests. Inherited effects are not always reversed. In the installed build, a program that inherited Below Normal and that no pass had recorded can keep it after Stop.
  - **Changed in source:** Stop now looks for such programs and puts back those it can trace to a lowered program, and at the limit of 384 they are put back too. Unit tested on real processes, not yet run live.
  - **Also changed in source:** a service that starts after a crash restores such programs too, working from what the journal still lists as lowered (ADR-033). Unit tested, not yet run live.
  - **Gaps these changes do not close:** at Stop or after a crash, what an inheriting program started is not recognised if that program ended before any pass or sweep reached it. After a crash, a child of a program whose record had already been closed, or that had exited before the service started again, is not found either. Such a process keeps Below Normal until it exits. ADR-033 lists one narrower case too. A test shows the exited case; the others come from reading the code. Whether a child also inherits EcoQoS is not tested, and the sweep looks only at priority.
  - **Not marked Done** for these reasons.
  - **Still needs the owner:** whether switching to a throttled program feels immediate during a game (ADR-032).
- **25 December 2026, later:**
  - **A test now guards "no arbitrary process kill/suspend":** it reads all product code and fails on a call that ends or suspends a process or starts a program, and on one that stops or changes a service outside the installer. It works from a list of names, so it does not prove there is no other way.
  - **Live** (build d6e5b47, no game): a program that had inherited Below Normal and that no pass had recorded was put back by Stop, and, after the service was killed mid-session, by the service's startup sweep.
  - A test shows that a program started by a throttled one does not inherit EcoQoS.
  - **Not marked Done:** the gaps above stay (a program that ended before any pass or sweep reached it; after a crash, the children of closed records and ADR-033's narrower case). Under "every action is reversible or app-supported" those are limits the owner has not accepted.
- **26 December 2026:** Done. The owner accepted the limit: in rare cases a program started by a throttled one keeps Below Normal until it is closed (the cases above and in ADR-033).

### GO-036 — Implement power-scheme discovery and restore
- Read current scheme, select approved alternative, and restore exact prior scheme.
- **Acceptance:** scheme restoration works after normal stop and service restart; AC/battery context is considered.
- **Status:** Done (25 December 2026, later; below). Implemented (`optimizer-service::power`, ADR-025). Switches to the built-in High performance plan only if it exists, only on AC, and not when a performance plan is already active; never selects Ultimate Performance. The user's plan is journaled first and restored by Stop, shutdown or recovery, unless the user picked another plan meanwhile. Off by default behind a new Hardware toggle, sent with Start. 8 tests, 7 on the real machine with temporary plans, including restore from a fresh journal as after a crash, a copy of a performance plan left alone, and a deleted original plan reported as not restorable instead of retried. This PC has modern standby and no High performance plan, so the real switch has not been run as the service.
- **25 December 2026:** not marked Done. Both criteria are only partly shown. The tests restore temporary plans, also from a fresh journal, and check the AC and battery rule. None has the service restore the plan at Stop or at start, or checks that Start passes the power source to the rule; both were read in the code. The real High performance switch has never run through the installed service. It needs a PC that offers the plan, or the owner accepting the tests. ADR-026's question about the plan's minimum processor state had no recommendation. ADR-025 was left as it is, so a built-in plan's own values are taken as acceptable. That is an interpretation of the owner's answer, not a separate answer.
- **25 December 2026, later:** Done. Both criteria are shown. Tests switch to a temporary plan as Start does, and see the service's own restorers put the user's plan back at Stop, and when a service starts with the change still recorded. A test shows that on battery, or with an unknown power source, nothing is recorded or switched. Not shown: the real High performance switch has never run, as this PC offers no such plan; that Start passes the power source to the rule is read in the code. ADR-025's reading of the plan's minimum processor state is still the owner's to overrule.

### GO-038 — Safety review: standby purge, Ultimate Performance plan, disk sleep
- Reopened by ADR-011. For each item, document what changes, the measured benefit, risks (battery, thermals, stability), the saved state and the restore path, then decide go or no-go.
- **Acceptance:** written decision per item in docs/DECISIONS.md; no code path enabled before approval.
- **Dependency:** GO-030, GO-031, GO-036.
- **Status:** Done (25 December 2026, later; below). Decided (25 December 2026). The review was written on 9 December (ADR-026). The owner answered "yes for m3", read as accepting its recommendations: standby purge no-go (it cannot be undone); no creating the Ultimate Performance plan, with the GO-036 High performance toggle in its place; disk sleep conditional go, narrowed to "Turn off hard disk after" on AC for rotating disks. That condition is not met: this PC has only NVMe and USB storage and no benchmark has shown a pause, so nothing is wired. Benefit was not measured. No code path is enabled, and the power module refuses Ultimate Performance.
  - In source, the standby purge and Ultimate Performance switches are removed from the screen. The disk switch is renamed "Keep hard disks spinning during play" and marked "Not available in this version". Not yet seen on screen.
  - **Not marked Done:** both criteria are only partly shown. The written decisions were checked by reading, and rest on how the owner's answer was read. That no code path is enabled is shown by tests for Ultimate Performance and the Start request, and otherwise by a search. No test covers the removed or locked switches.
- **25 December 2026, later:** Done. Headless UI tests show that the screen holds exactly the switches of this version, and that the three unavailable ones stay off and locked under a click and a screen reader's action. The installed app of build d6e5b47 shows no purge or Ultimate Performance switch, and the disk switch is off, locked and marked "Not available in this version". That the service has no code for a purge or a disk setting is read in the code. The decision still rests on reading "yes for m3" as accepting the recommendations (ADR-026); the owner can overrule it.
- **27 December 2026:** the owner asked for every disabled switch to be re-enabled and to work; disk sleep switch built and turned on (ADR-026, ADR-040, ADR-042). Unit tests pass with temporary plans and test keys. Applied and put back live on build 7d18d17 with a stand-in game (ADR-042); no effect on a real game is measured.

### GO-037 — Add active-session Stop/Restore UI control
- Add a visible action while optimisation is active.
- **Acceptance:** Stop initiates service restoration and UI remains in Restoring until confirmation.
- **Status:** Done (25 December 2026, later; below). While a session is active the main button reads "STOP OPTIMISATION" and sends `StopSession`; in Attention Required it reads "RESTORE SETTINGS" and retries the restore. Tray Exit also restores first. The button shows the state the service reports, never its own guess, and is disabled while Preparing or Restoring. Fixed: the service did not send status updates to a client while that client's own request ran, so the UI that pressed Stop jumped from Active to Idle without showing Restoring. Status changes now reach every client during its request, covered by a test over a real pipe that holds the restore and checks that Restoring arrives before the answer.
- **25 December 2026:** not marked Done. That Stop starts the restore is shown by tests, and a session was ended with Stop from the UI on 11 December (ADR-034). "The UI remains in Restoring until confirmation" is only partly shown: a test sees Restoring arrive before the answer, but none checks that Idle is held back, or how the app maps Restoring. In source, Stop now also puts back inherited priorities before it reports Idle (unit tested, not yet run live).
- **25 December 2026, later:** Done, in the current source. A test over a real pipe holds the restore and sees neither Idle nor the answer for 300 ms. Tests map all five service states to what the app shows, and headless UI tests show that a disabled button ignores a click, the keyboard and a screen reader. The last two were a fault: a greyed-out button could be activated from the keyboard or a screen reader, so Stop could be sent during Preparing or Restoring. That fix is not in the installed build d6e5b47. Stop putting back inherited priorities has since run live on d6e5b47.

### GO-039 — Hold Windows and app updates during a session
- Added 13 December 2026 at the owner's request: no update the user did not start runs during play, from Windows or from apps Windows does not need.
- **Acceptance:** Windows Update is paused for the session and the user's own pause values come back at Stop and after a crash; app updaters cannot download during the session; nothing is stopped or disabled (D7); what was not held is said.
- **Status:** Done (26 December 2026, with accepted limits; below). Implemented and tested live on 13 December 2026 (ADR-041). The toggle "Hold Windows & app updates", on by default, is sent with Start (protocol 9). Windows Update gets the Settings app's pause, at most 12 hours, through the journal. Known updater files lose the internet, services at Start from their image paths and the rest as they start, looked for every 2 s (a live block run of 25 December took 3.5 s for a new program, ADR-039); the keep-online list can keep any of them. Store app updates are not covered. An updater whose folder Windows does not give is kept online, as no rule can name it. Live: Windows took the pause (Settings showed "Updates paused until"), four updaters were blocked at Start, and Stop put the old values back exactly.
- **25 December 2026:**
  - **Live** (installed build, Fortnite in the lobby): a stand-in updater (a copy of curl.exe named updater.exe, not any vendor's updater), started during the session, was refused a connection (the try failed after 30 ms) while an ordinary control program loaded a page. The stand-in's one try before the session timed out, just after the return to the lobby; repeat tries with fresh copies connected in about 0.15 s. The Windows Update pause was put back exactly at Stop, and also after a service kill in the recovery run (ADR-045).
  - **Acceptance, one by one:** Windows Update paused and put back at Stop and after a crash: shown live on older builds; no test covers the code that reads, writes and restores the pause. Nothing stopped or disabled: partly shown, by a search only. App updaters cannot download: partly shown, with a stand-in for one listed name only, and Store app updates are not held. What was not held is said: partly shown. The user guide says Store app updates are not held. The installed app does not say it. In source, the line under the switch now does; it is not yet seen on screen, shows only while no session runs, and does not mention Delivery Optimization.
  - **Also not promised:** Edge and Microsoft 365 updates can be downloaded by the Windows Delivery Optimization service, which no rule names, so the hold does not promise that those are stopped (ADR-041). This is from the repo's research and was not observed.
  - **Not done.** Needs the owner: accept Store app updates as a limit, or have the Delivery Optimization cap (D5) built, which could at most slow their automatic downloads and would not hold them. Whether automatic Store updates count for that cap is not documented. The cap was accepted on 9 December and never built. It should be built only after an elevated probe shows that the Windows setting takes effect on Windows 11 Home without a restart, and that resetting it returns the exact earlier state. The probe has not run.
- **25 December 2026, later:** not marked Done.
  - Tests now run the pause against a registry key of their own: it is recorded, written and put back value for value, also from a fresh journal as after a crash; a pause the user changes during the session is kept; a longer pause, or a value of another type, is not touched. A test that reads the product code finds no call that stops or changes a service outside the installer.
  - **Live** (build d6e5b47, no game): updaters were blocked, and after the runs the six Windows Update pause values were as before them.
  - **What was not held is said:** the installed app says under the switch that Store app updates are not held. The sentence "Edge and Microsoft 365 updates may still download." is in the current source only (headless UI test).
  - **The probe has now run** (ADR-031): the Delivery Optimization setting takes effect without a restart, and a reset returns the earlier values.
  - **Still not shown:** a vendor's own updater refused, and a download already running. **Needs the owner:** accept Store app updates as a limit, or have the D5 cap built.
- **26 December 2026:** Done. The owner accepted the limits: Microsoft Store, Edge and Microsoft 365 updates can still download during a session, and refusing an updater's download has only been shown with a stand-in program. The Delivery Optimization cap (D5) is not needed for this task and stays unbuilt.
- **26 December 2026:** at the owner's request the app no longer explains anything under the switch. What is not held is said in the user guide only, not in the app.

## M4 — Network engine

### GO-040 — Create WFP provider/sublayer wrapper
- **Status:** Done (25 December 2026, later; at the end of this entry). Implemented (`network-engine::wfp`, ADR-027). A dynamic WFP session with the product's own provider and sublayer. Listing, adding and removing go through ownership checks. A filter owned by another provider is never listed, never removed, and was shown to survive `remove_all_filters`. 5 elevated tests passed. They skip when not administrator unless `NETWORK_ENGINE_REQUIRE_ELEVATED=1`. Used by the service since GO-044. **25 December 2026:** not marked Done. The elevated tests that show the acceptance passed on 9 and 13 December, and the engine's product code has not changed since. They returned early in the 25 December run, so one elevated run is needed. **25 December 2026, later:** Done. The elevated tests ran on the source of build d6e5b47, and those for this item passed: only the product's own filters are listed and removed. Since then the read-back check moved into its own function and rules use long path names. Unit tests cover those changes, one of them that only a filter with the product's provider key counts as ours. The elevated tests have not been run on the newer code on this PC; they run on CI.
- Implement lifecycle and product-owned object identification.
- **Acceptance:** only product-owned objects can be enumerated/removed by the module.

### GO-041 — Implement WFP dynamic session manager
- **Status:** Done (`network-engine::session`, ADR-028). `NetworkSession` holds one dynamic engine, always releases it on stop, and checks afterwards that nothing of the product is left. Start failures are named, including a stopped Base Filtering Engine. A real crash test kills a process holding a session and a filter and sees both removed. 14 tests, 8 of them elevated, all passed. Wired into the service by GO-044. **25 December 2026:** the acceptance is shown live on older builds: Restore network left no rule, and with the service of 19 December killed mid-session, its updater filters were gone within half a second (ADR-045). The automated crash test returned early in the 25 December run. **25 December 2026, later:** the elevated session tests, the crash test among them, passed on the source of build d6e5b47. Its service was also killed mid-session with the full block on, and no filter of the product was left after the kill or after the restart.
- Use dynamic session objects for temporary rules.
- **Acceptance:** closing the session releases test filters; crash tests verify cleanup.

### GO-042 — Implement transactional filter application
- **Status:** Done (25 December 2026, later; at the end of this entry). Implemented (`Engine::add_filters` and `delete_filters`, ADR-029). Sets of filters are added or removed in one transaction, all or none, and an added set is read back. A set that fails part way was shown to leave none of it. 3 new elevated tests passed. The service uses it since GO-044. **25 December 2026:** not marked Done. The elevated tests that show the acceptance passed on 9 and 13 December, and the engine's product code has not changed since. They returned early in the 25 December run, so one elevated run is needed. The case where the read-back finds a filter missing is not tested (ADR-029). **25 December 2026, later:** Done. The elevated test of a set that fails part way passed on the source of build d6e5b47. The read-back check has since moved into its own function, and unit tests now show that a set with a filter missing, or one that cannot be read back, is removed and refused. That newer code has not run elevated on this PC.
- Add/remove related rules in explicit transactions.
- **Acceptance:** failed transaction leaves no partial active rule set.

### GO-043 — Implement ALE application-identity matching
- **Status:** Done (29 December 2026, with an accepted limit; below). Implemented (`Condition::App`, ADR-030). A filter can name one program file through its Windows app ID. Live test as administrator: a copied helper was blocked on IPv4 and IPv6 loopback, while the same file at another path and the test process were not, and it connected again once the rule was removed.
- **25 December 2026:** not done. Shown: outbound TCP over loopback, IPv4 and IPv6 (elevated test), and to a remote IPv4 address (elevated test of 13 December to 192.0.2.1, and the live block run under GO-044). Not shown: UDP, and IPv6 to a remote host. Elevated tests for both are in the source; they need a UAC prompt, and the IPv6 one skips when there is no IPv6 route. They have not been run with administrator rights, and returned early in the normal run. The IPv6 one also asserts that UDP over IPv6 is refused. Also not covered: a program on a network share or behind a junction, or one replaced while a rule is active (ADR-030).
- **25 December 2026, later:** not done.
  - **UDP, live** (build d6e5b47, IPv4, one DNS server on the local network): a blocked test program got no reply, on a socket it had opened before the session and on new ones, and got replies again after Stop. Its sends reported success all the while. So a blocked UDP send is dropped without an error. The elevated UDP test expected an error, failed for that reason and was removed, as was the UDP part of the IPv6 test.
  - **IPv6 to a remote host: still not shown.** The elevated test ran and skipped itself, as this PC had no IPv6 route. It needs a network with IPv6.
  - **Short paths:** in the current source, a program started through a short 8.3 path is named by its long names (unit tested, not installed). An elevated test, `a_program_started_by_its_short_path_is_blocked`, records whether Windows would have missed the short-named rule. It returns early without administrator rights and ran on CI: a rule with the short names did not block the program, and the long-named one did. So the fault was real and is fixed.
  - Network shares, junctions and replaced programs are still not covered.
- **27 December 2026:** not done. The four IPv6 tests ran as administrator on the current source. A rule naming one test program blocked it over IPv4 and IPv6 loopback, by its path and by its device path, while a copy at another path stayed online. The rule that spares loopback blocked a connection to 192.0.2.1. The remote IPv6 test skipped again: this PC still has no IPv6 route. So the product's rule, which spares loopback, is still not shown over IPv6. That needs a network with IPv6.
- **29 December 2026:** done, closed by the owner with a limit. A new elevated test blocks a copied helper's IPv6 connect to an unused link-local address, which is off the PC and needs no IPv6 route, with the product's rule that spares loopback. It passed on CI as administrator: the helper got "refused 10013" only while the rule was on, and a copy at another path was not refused. **Accepted limit:** IPv6 to a global address on the internet is still not shown; neither this PC nor the CI runner has a global IPv6 route.
- Build/test application-specific rules using supported identity data.
- **Acceptance:** correct process identity is matched for IPv4/IPv6 connection scenarios in the supported matrix.

### GO-044 — Implement Network Allowlist Mode, step 1 (computed block list)
- **Changed 9 December 2026 (ADR-031):** the owner chose an allowlist over a block list. Design and open decisions: docs/REVIEW_NETWORK_ALLOWLIST.md. Earlier input: docs/RESEARCH_NETWORK_BLOCKING.md.
- **Ready:** the owner accepted D1 to D7 on 9 December 2026 (ADR-031). This step comes first (D1). The foreground program and programs playing sound are blocked like any other (D3). WebView2 stays online and Widgets is blocked (D4). No service is stopped (D7).
- Decide each program file of the user: kept online (Windows folder, critical classifier category, game list and programs a running game started, launcher, keep-online list, unverified) or blocked. Add one Block per IP version for each blocked file at Start, and for each program that starts during the session. Wire `NetworkSession` into Start, Stop, shutdown and recovery. Add a network option to `StartSession`.
- **Acceptance:** programs that are not kept online cannot connect out during a session; services, the game, its launcher and anti-cheat are unaffected in test profiles; every Block is gone after Stop and after a killed service; failures are visible.
- **Status:** Done (26 December 2026, with limits; at the end of this entry). Implemented; the elevated engine tests pass (13 December 2026), and a live run with the block on was made on 25 December (below). Part 1 (ADR-038) works out the plan. Part 2: the service blocks each file with one Block per IP version, connections that leave the PC only, behind the off-by-default option; programs that start during a session are looked for every 2 s; Stop, shutdown and crashes remove every rule; the UI lists the running programs it will cut before Start. Protocol 9.
- **25 December 2026:**
  - **Live** (installed build, Fortnite in the lobby): the list before Start held 12 programs to block and 111 kept, nothing game-related. A blocked probe was refused, a kept control program loaded a page, and a program started during the session was blocked after 3.5 s. DNS answered, and Fortnite kept 12 to 14 TCP connections. Restore network gave the programs their internet back, and Windows listed no rule of the product. Stop then ended the session with no issues.
  - **Acceptance, one by one:** programs not kept online cannot connect out: shown live for TCP, with the delay above for a new program and the lifted block below; UDP is not shown (GO-043). Services, the game, its launcher and anti-cheat unaffected: unit tests and the lobby run; not shown in a match, and the launcher's and anti-cheat's own traffic was not checked. Every Block gone after Stop and after a killed service: not yet shown live with the full block, because in this run Restore network had removed the rules before Stop. Both were shown live with the update hold's rules (ADR-043, ADR-045); Stop with a block is covered by unit tests with fake rules, and a killed holder by the engine crash test. Failures are visible: met in code and unit tests.
  - **Found in the run:** the service lifted one program's block when a short-lived copy that had exited read as "could not be verified", then blocked it again at once.
  - **Changed in source:** a process that could not be read lifts a block only if it is unread again on the next update and a fresh list of the processes still has it; a reason that was read still lifts it at once. Unit tested with fake rules, not yet run live.
  - **Added in source** (protocol 11): about every 30 s, in a session that can follow processes, the service checks that Windows still lists its rules. If one is gone, it removes the rest, reports `NetworkRulesLost` and blocks nothing more; the session stays Active, not Attention Required as the review (section 4) proposed. The check and what follows it are unit tested with fake rules. The 30 s timer and the real query of Windows have no test and have not run. The filtering engine has not been restarted to try this.
  - **Changed in source (app text):** the warning under the switch names app updaters as cut off (not yet seen on screen). In a session that has cut programs off and has no game detection, the card also says that no further programs will be cut off (unit tested). The card cuts off a text that is too long, and whether this one fits has not been seen on screen.
  - **Not marked Done:** "every Block is gone after Stop" is only partly shown, and the block has not been tried in a match, which needs the owner. No test touches the code that builds the real filters, or checks that Start blocks a running program.
- **25 December 2026, later:** not marked Done.
  - **Live** (build d6e5b47, no game): with 20 program files blocked, a test copy of curl that held a connection open got HTTP 200 before the block, and its next two transfers failed, the reconnect refused. Stop, without Restore network, left no rule. In another session the service was killed with the full block on (19 program files), and no filter of the product was left after the kill or after the restart. **So "every Block is gone after Stop and after a killed service" is now shown.**
  - A program that ran for only 0.3 s during the session was not blocked: it is online until it is seen.
  - **Tests now cover** the filters the service builds (each a Block on one program over IPv4 and IPv6, loopback spared), that Start blocks a running program unless it is kept online, and that a later one is blocked (fake rules). A test that has Windows list the real rules needs administrator rights; it returned early here and runs on CI.
  - **Changed in source since d6e5b47:** the 2 s tick is reset after each pass, so a pass is not skipped (no test, not measured again), and a short 8.3 path is named by its long names.
  - **From the earlier entries:** the lifted-block fix and the rule check are in d6e5b47; neither case has happened live. The rule check is now also tested through the follow task, with fake rules at a shorter interval.
  - **Still not shown:** the block during a match, and the launcher's and anti-cheat's own traffic. The match needs the owner.
- **26 December 2026:** a 20 minute session on build 3e32e2e with Fortnite running and the block on. The owner reported no lag and no disconnects. 19 program files ended up blocked, none of them a file of the game, its launcher or an anti-cheat, and updaters and programs started mid-session were caught. Stop left no rule of the product. One Office helper had its block lifted, as its account could not be read (ADR-039). The owner confirmed it was a full match. Done, with these limits: a program that starts during a session is online until it is seen, one that cannot be verified stays online, and IPv6 to a remote host is still to be shown (GO-043).

### GO-045 — Implement exceptions and dependency profiles
- With ADR-031 this is the keep-online list: voice chat by default (D2, accepted), VPN programs the classifier does not already protect as networking software, programs the user adds (D6, accepted), and the list shown before Start of the running programs that will lose network access. DNS and DHCP need no exception: they are services under service accounts and are not expected to match (test T3 confirms it).
- Add user-approved launcher, anti-cheat, DNS/DHCP, voice/VPN, and game service exceptions as applicable.
- **Acceptance:** unknown dependencies are surfaced rather than silently blocked.
- **Status:** Done (25 December 2026, later; below). Implemented (ADR-039). Built-in names: voice chat and WebView2 (ADR-038). The user's list is kept in `ui-settings.json`, sent with Start, added to with one click from the list before Start or during a session, and edited in Settings. The service checks each name.
- **25 December 2026:** not marked Done, as the acceptance is only partly shown. Tests show how the list is built and that asking for it blocks nothing. None checks that Start with isolation on asks for it first, or that the panel shows it. In the code, before Start the running programs that would lose the internet are listed, each with Keep online (at most 128 names, any others only counted). A program that starts later is not in that list; if it is blocked, it appears in the list shown during the session. In the live run under GO-044 the preview listed 12 programs, and a kept control program kept its access. No on-screen check of the list is recorded.
- **25 December 2026, later:** Done, in the current source. Headless UI tests show that with isolation on, Start first asks for the list and shows it, that nothing can be confirmed before the list is there or after the service refused it, and that the start carries the saved keep-online list. A server test with fake rules shows that a program started later is blocked and appears in the session's list. A fault was fixed: the greyed-out confirm button could be activated from the keyboard or a screen reader before the list was shown (D3); this fix is not installed. A known limit, found by reading: with the panel open, Tab can still reach the controls behind it. That does not skip the list, as Start with isolation on always shows it first.
- **26 December 2026:** the owner removed the list before Start. Apps that keep their internet are added under Settings, **Ignore network isolation**, from the installed apps or any `.exe`. The acceptance, that unknown dependencies are surfaced, now rests on the list during the session, which names a program only once it is blocked. Tests pass; not run in an installed build.
- **26 December 2026, later:** build a7c69d6 installed. The picker was used on screen and an app added. An hour of Apex Legends ran with the block on, with no lag or disconnects reported and nothing of the game blocked. The added app was not run, so its keeping the internet is not yet shown live.

### GO-046 — Implement emergency network restore
- Release the current product WFP dynamic session/rules.
- **Acceptance:** one action restores normal product-managed network policy; unrelated firewall rules remain untouched.
- **Status:** Done (25 December 2026, later; below). Implemented (ADR-039): "Restore network" in the Network card and the list lifts every rule of the session and blocks nothing more in it; the session goes on. Windows is asked afterwards what is left.
- **25 December 2026:** not marked Done. One action restores: shown live on the older build. The command behind the button (`release_network`) was used in two live runs and the programs had their internet back; a click on the button itself is not recorded. Unrelated firewall rules remain untouched: by the code only the product's own rules can be removed, and an elevated test showed on 13 December that a Windows Firewall rule stays. That test returned early in the 25 December run, so one elevated run is needed.
- **25 December 2026, later:** Done. Headless UI tests show that both Restore network buttons send the release command, which ran live on build dcfac37. The Windows Firewall test passed as administrator on the source of build d6e5b47. No click on the installed app's own button is recorded.

### GO-047 — Test WFP conflicts and third-party firewall coexistence
- Exercise Windows Firewall and representative third-party products.
- **Acceptance:** conflicts are detected/reported; the app does not disable another firewall.
- **Status:** Done (29 December 2026, with an accepted limit; at the end of this entry). Windows Firewall test written (ADR-039): a firewall block on a test program is not undone by this product's Permit, and removing this product's rules leaves the firewall's rule in place. Passed as administrator on 13 December 2026, with no firewall rule left afterwards. Third-party firewalls are not tested yet; the engine can only list and remove the product's own objects (GO-040).
- **25 December 2026:** not done. The NetLimiter and Windscribe services were running during the live block run, and there the blocked probe was refused and the kept control loaded a page. Their settings were not examined, so this is not a coexistence test. "Conflicts are detected/reported" is not met: the product does not detect or report them. "Does not disable another firewall" is partly shown: by reading the code it removes only its own objects, but the Windows Firewall test returned early in the 25 December run, and no run has shown another firewall still enforcing after a session. Needs the owner: accept the lack of detection as a documented limit or ask for it, and choose a third-party product to test.
- **25 December 2026, later:** not done. The Windows Firewall test passed again as administrator, on the source of build d6e5b47. The product still neither detects nor reports a conflict, and no third-party firewall has been tested. It needs the owner, as above.
- **27 December 2026:** not done. Built in source (ADR-048): the service reads other programs' rules at the connect layers and reports a hard Permit weighed before its block, for any program or a blocked one, as `NetworkRulesOverridden` (protocol 13); callouts go to the log only. Unit tests pass. The elevated test passed: only the test's hard Permit was found, and this PC, with NetLimiter and Windscribe running, has no other program's rule that could override the block. The Windows Firewall test passed again in the same run. Still to do: install the build, and a third-party firewall that makes such a rule, which no product here does.
- **29 December 2026:** done, closed by the owner with a limit. Detection and reporting are built and tested with a test rule (ADR-048), and the Windows Firewall test passes. **Accepted limit:** no real third-party firewall has been tried, because none here makes a rule that could override the block.

### GO-048 — Strict Allowlist feasibility and safety review
- **Status:** Done (25 December 2026, later; at the end of this entry). Decided. Review written (docs/REVIEW_NETWORK_ALLOWLIST.md, 9 December 2026): conditional go. The owner accepted all of section 8, so Step 1 (GO-044) may be built. Step 2 (strict default-deny) also needs the wrapper changes of section 4 and tests T1 to T10 of section 7. **25 December 2026:** the acceptance is only partly shown. The written decision exists. That no strict mode ships rests on reading the code: Step 2 is not built, but no test would fail if a rule without a program condition were added. **25 December 2026, later:** Done. The decision is written, and no strict mode ships: Step 2 is not built. A test now holds the block rules the service builds to naming a program. It would not catch a rule added by another path.
- Also covers the "Game-only internet isolation" toggle (ADR-011).
- Evaluate shared service hosts, DNS/DHCP, launchers, anti-cheat, and failure modes.
- **Acceptance:** written go/no-go decision; no strict mode ships without passing the review.

### GO-049 — Safety review: Nagle and adapter power toggles
- Reopened by ADR-011. Prefer per-application or per-session scope over global changes. Measure latency and throughput effects and document restoration, then decide go or no-go.
- **Acceptance:** written decision in docs/DECISIONS.md; no code path enabled before approval.
- **Status:** Review written (ADR-042, 13 December 2026). Recommendations: Nagle no-go, because the only documented per-adapter value is delayed ACK, no benefit was found on Windows 10 or 11, and there is no per-program scope. Adapter power conditional go, narrowed to the Wi-Fi power saving value in the active power plan, plugged in, behind a live link check and an M7 benchmark; on this PC it would change nothing, as the plugged-in value is already at maximum performance. Driver property writes are no-go because they restart the adapter and cut the connection. The review also found six dead switches in the UI that look live; it recommends locking and labelling them. **Done 19 December 2026 at the owner's request** after the Apex Legends test showed three of them ON: all six are off, locked and marked "Under review, not available", with no property behind them.
- **25 December 2026:** not done. Both outcomes were taken on the review's recommendations, and the owner has not confirmed them: Nagle no-go, and adapter power a conditional go that is not wired. In source, the Nagle switch is removed, and the adapter switch is renamed "Wi-Fi max performance while plugged in" and marked "Not available in this version". Neither is tested or seen on screen yet. No code path is enabled. No latency or throughput was measured. Wiring waits for a live link check and a benchmark on a PC where the value is not already 0.
- **25 December 2026, later:** not done. Headless UI tests now cover the removed Nagle switch and the locked Wi-Fi switch, and the installed app of build d6e5b47 shows both so. What is left is the owner's confirmation of the two outcomes.
- **27 December 2026:** the owner asked for every disabled switch to be re-enabled and to work; Nagle and Wi-Fi power switches built and turned on (ADR-026, ADR-040, ADR-042). Unit tests pass with temporary plans and test keys. Applied and put back live on build 7d18d17 with a stand-in game (ADR-042); no effect on a real game is measured.
- **Done (27 December 2026).** The owner's request to re-enable the switches is the go for both, against the review's Nagle no-go. The decision and its limits are in ADR-042. Limits: the Nagle values may only be read after an adapter restart, which the product never does; the Wi-Fi value is already at maximum on this PC; no latency or throughput gain is measured.

## M5 — Monitoring and hardware

### GO-050 — Implement system RAM telemetry
- Read used/available/total memory.
- **Acceptance:** values and units are verified; stale/unavailable status is handled.
- **Status:** Done (25 December 2026, later; at the end of this entry). Implemented (ADR-040). **25 December 2026,** installed app during gameplay: the RAM tile read 14.8 GB and 97% against a direct reading of 14.77 of 15.21 GB. It was not compared with Task Manager on screen. Stale and unavailable are only partly shown: tests cover the failed-read text and the shared stale holder, but no test passes a memory reading through the tiles, so a stale RAM figure is not tested. **25 December 2026, later:** Done. A test checks total and available memory against a second Windows source. Tests pass a failed read through the tiles: the last figure shows as stale, then the error. It has still not been compared with Task Manager on screen.

### GO-051 — Implement CPU utilisation telemetry
- Add low-overhead CPU utilisation provider.
- **Acceptance:** sample correctness and overhead are measured.
- **Status:** Done (25 December 2026, later; below). Implemented (ADR-040); unit tests cover the arithmetic. Overhead was measured: 2.7 ms for one sample of the tiles as they were on 13 December, before the CPU temperature, GPU idle (GO-056), and the whole app's CPU within its budget on 24 December (ADR-044).
- **25 December 2026:** not done. CPU use was roughly consistent with a separate reading, but the two were not read at the same instant, so sample correctness is not measured. It needs a comparison at the same moment, for example with Task Manager.
- **25 December 2026, later:** Done. A test reads the CPU times the tile uses and, at the same moment, those Windows counts for each processor, and they agree. Unit tests cover the arithmetic. Overhead was measured, also on build d6e5b47 (GO-056). The tile was not compared with Task Manager on screen.

### GO-052 — Evaluate CPU temperature providers
- Test supported sensor methods on target hardware.
- **Acceptance:** provider capability matrix and limitations are documented; unsupported sensors are handled honestly.
- **Status:** Evaluated (ADR-040), and updated 13 December 2026 after the owner asked for a CPU temperature. No driverless source is the CPU's own sensor, but the Windows thermal zone `_TZ.THRM` is readable without a driver or administrator rights and moves with load on the development PC. Recommendation for the owner: show it as "System temp (thermal zone THRM)", never as "CPU temp", after one comparison with OMEN's CPU reading. **Owner's go, 19 December 2026:** built as "CPU temp" anyway (`thermal.rs`, ADR-040 update). The reading is the counter's value, checked against the plain Temperature counter and against the live read. Whether `THRM` is the CPU or the chassis is still unproven; the OMEN comparison at idle and under load is open.
- **25 December 2026:** not marked done. The capability table and limits are now in docs/SUPPORT_MATRIX.md and ADR-040. During gameplay the app showed 89 °C while `_TZ.THRM` read 89.05, and 87 °C while it read 87.05. So the app shows the zone faithfully, which does not show that the zone is the CPU. Over a 20 minute recording the zone read 85 to 93 °C (median 86) while `_TZ.TZ01` stayed at 20.1 °C. A load step test is still to run. The OMEN comparison needs the owner, or the owner accepting the label as it is. In source, a PC without the `THRM` zone reads "No sensor", not a failed read. That is unit tested, and a live read of a zone name that does not exist passed when run by hand. It is not seen on screen, and not tried on such a PC.
- **25 December 2026, later:** not marked done. A headless UI test now shows "No sensor" on the card, and the installed app of build d6e5b47 showed "CPU temp" with usage. That `THRM` is the CPU is still not shown: the OMEN comparison needs the owner, or the owner accepting the label as it is.
- **26 December 2026:** the zone read 74 to 78 °C through an 18 minute recording with Fortnite running. No OMEN reading was taken, so the comparison is still open.
- **29 December 2026:** not yet done. The owner's screenshot shows OMEN Gaming Hub's CPU temperature and the app's "CPU temp" both at 72 °C at the same moment, with the fans at maximum and a light load. That is one point; a reading under load is still open.
- **Done (29 December 2026).** The owner declined the load test. The capability table and limits are documented, and a missing sensor reads "No sensor". Limit: "CPU temp" was compared with OMEN once, at light load, and matched; it is not shown to follow the CPU under load.

### GO-053 — Implement GPU adapter discovery and utilisation
- Support integrated and discrete adapter identification.
- **Acceptance:** correct adapter attribution on hybrid graphics systems.
- **Status:** Done (`optimizer-ui/src/gpu.rs`, ADR-040): DXGI adapters, the one with most dedicated memory shown, usage from the GPU Engine counters.
- **25 December 2026:** the acceptance is met on one hybrid PC. During gameplay the tile read 48% while the dedicated GPU's busiest 3D engine read 49.8%, and later 28% against 26.4% while the integrated GPU read 40.4%. So the tile followed the dedicated GPU. That was the older installed build. Added in source: the adapters are listed again when Windows says they changed. Only the check for a changed id is unit tested; the reopening is not, and no driver reset has been tried.
- **25 December 2026, later:** a test now shows that a GPU listed under a new id is opened again under it. A real driver reset has still not been tried.

### GO-054 — Evaluate GPU temperature providers
- Select supported methods and document driver/vendor restrictions.
- **Acceptance:** no false value when unavailable; provider failure does not affect other metrics.
- **Status:** Done (25 December 2026, later; below). Implemented (ADR-040): the graphics kernel's adapter performance data, asked only while the GPU is active; none shown when the driver has no sensor.
- **25 December 2026:** during gameplay the tile read 68 °C against 69 from nvidia-smi, and later 66 against 66. In the installed build a failed usage counter also hides the temperature, against "provider failure does not affect other metrics". Changed in source so that it is still read (unit tested, not yet run live). Not marked Done: "no false value when unavailable" is shown by tests, but "provider failure does not affect other metrics" only partly. The tests cover the GPU tile alone, and none shows that a GPU failure leaves the CPU and RAM tiles live. On the CPU tile, a failed temperature read also shows the last load as stale for up to 6 s. Not checked: that asking only while the GPU is active lets a laptop GPU sleep (ADR-040).
- **25 December 2026, later:** Done. Both criteria are shown by tests, one of them that a GPU failure leaves the CPU and RAM tiles live. Build d6e5b47 reads the temperature when the usage counter fails; a failed counter has not been tried live. Still not checked: the laptop GPU sleep. Not a GPU matter: a failed CPU temperature read still shows the CPU load as stale for up to 6 s.

### GO-055 — Evaluate RAM temperature support
- Determine if DIMM/module temperature can be read on supported hardware.
- **Acceptance:** display only when a reliable supported sensor exists; otherwise show unavailable/omit.
- **Status:** Done (25 December 2026, later; at the end of this entry). Implemented (ADR-013, ADR-040). No RAM temperature is shown: the RAM tile gives used memory and its share only. Module sensors need a kernel driver, which this product does not install. **25 December 2026:** only partly shown. By the code the RAM tile has no temperature input; the test checks its value and share, not that no temperature appears. **25 December 2026, later:** Done. A test checks every field of the whole RAM tile, so no temperature can appear in it.

### GO-056 — Implement telemetry sampling coordinator
- Coordinate sampling and stop unnecessary polling while idle.
- **Acceptance:** CPU/memory overhead is measured and meets the agreed budget.
- **Status:** Implemented, not marked Done (below). The 2 s timer runs only while the window is shown; the GPU sources are opened once. Measured 13 December 2026, GPU idle: 355 ms to open once, then 2.7 ms per sample (3 ms at worst, 3.1 ms of CPU time), about 0.15% of one core at one sample per 2 s.
- **25 December 2026:** not marked Done. CPU overhead is shown by the 24 December measurement of an older build against the accepted budgets (ADR-044): 0.14% of one core with the window open, 0.013% hidden. Memory is only partly shown: 2.6 MB hidden, and 29.9 MB with the window open against the 30 MB budget. But the PC was short of memory in that run, an earlier run read 37.6 MB, and ADR-044 asks for another measurement before release. Added in source: no sampling while the window is minimised (no test, not yet seen on screen), and no second read within 1 s of the last (unit tested). The overhead of the new build has not been measured. A measurement with a game running belongs to GO-071.
- **25 December 2026, later:** not marked Done. Build d6e5b47 was measured (ADR-044). CPU is small in every state. With the window open the app's working set was 39.9 MB, above the 30 MB budget. Hidden in a session the app used 0.27% of one core; the budget "App, hidden: under 0.05%" does not say whether it covers sessions. No sampling while minimised now has a headless test. It needs another reading on a PC with free memory, or the owner's word on the budget.
- **29 December 2026:** not done. Measured again with 5 GB free and no input (ADR-044): every budget is met except the app's working set with its window open, 36.4 MB against 30 MB. Closing it needs the owner: accept 40 MB for the open window, or ask for the memory to be reduced.
- **Done (29 December 2026).** The owner changed the budgets: under 40 MB with the window open, and the 0.05% CPU limit for the hidden app only while no session runs (ADR-044). Build 4d96bf0 meets them all. Limits: the service's CPU is tick-based, no game ran, and the hidden app has no CPU limit during a session.

### GO-057 — Evaluate optional GPU preference/vendor APIs
- Review Windows graphics preference, NVAPI, ADL, license and packaging requirements.
- **Acceptance:** written support decision; no overclocking/voltage control included.
- **Status:** Evaluated (ADR-040). Recommendation for the owner: no vendor API in v1.
- **25 December 2026:** not marked done, because the owner has not confirmed a decision. The product follows the recommendation of no vendor API in v1, and the Windows per-game GPU preference is deferred on the reviewer's recommendation (ADR-040). In source its switch reads "Not available in this version" (not yet seen on screen). A search found no overclocking or voltage control in the code; no test guards that.
- **Review written (25 December 2026):** ADR-040 now covers the Windows graphics preference, NVAPI and ADL, with mechanism, scope, restore path, licences, packaging and what was not verified. It comes from reading published pages only; nothing was run. Its recommendations are not confirmed by the owner.
- **25 December 2026, later:** not marked done. The GPU preference switch reads "Not available in this version" on the installed app of build d6e5b47 and in a headless test. The owner's confirmation is still open.
- **27 December 2026:** the owner asked for every disabled switch to be re-enabled and to work; GPU preference switch built and turned on (ADR-026, ADR-040, ADR-042). Unit tests pass with temporary plans and test keys. Applied and put back live on build 7d18d17 with a stand-in game (ADR-042); no effect on a real game is measured.
- **Done (27 December 2026).** The decision: the Windows per-game GPU preference is in v1, by the owner's request; no vendor API (NVAPI, ADL) is used, as ADR-040 recommends. A source scan now fails on any GPU vendor library or clock or voltage name in the product code, the manifests or the lock file.

## M6 — UI integration and polish

### GO-060 — Implement home-page status cards
- Wire CPU/GPU/RAM telemetry and sensor availability.
- **Acceptance:** loading, unavailable, stale and error states are readable.
- **Status:** Met in code and unit tests (18 December 2026); not yet looked at on screen. The 13 December review found six gaps; five are fixed. Loading shows "Measuring…". Unavailable shows "N/A" with "Not supported" (CPU temperature, ADR-040) or "No sensor" (a GPU with no temperature sensor). Error shows "Could not read" (CPU, RAM, GPU counter or GPU sensor) or "GPU unavailable" (DXGI failed), which no longer reads as "No GPU found". Stale is new: when a read fails, the last real figure stays for 6 seconds, dimmed, with "Last read Ns ago", then the tile shows the error. A gap of more than 5 seconds in sampling (a hidden window or a blocked UI) starts every rate over, so the first figure after Show no longer averages the hidden time. Seven new tests cover the GPU reasons, the sensor difference, the RAM failure, the CPU measuring, reading and failing steps, the stale timing and the gap reset. Clippy is clean and the workspace tests pass. Left as is on purpose: a missing GPU counter instance in an otherwise non-empty counter set still counts as 0% and Idle (rare, the stale-LUID case). Still to do: look at the stale dimming and the new texts on screen, and compare the GPU tile with Task Manager under load. The CPU temperature stays N/A; the owner wants it shown (see GO-052). **25 December 2026:** that is out of date. Since 19 December the CPU tile shows the thermal zone reading as "CPU temp" (GO-052), and no tile says "Not supported" now. A PC without that zone reads "No sensor" in source (unit tested, not yet seen on screen or tried on such a PC). **25 December 2026, later:** a headless UI test shows "No sensor" and a stale figure on the cards. Neither has been seen on a real screen.
- **Done (27 December 2026, review).** The loading, unavailable, stale and error texts have unit tests and a headless window test ("No sensor", stale figures); the cards with live figures were seen on the installed builds. The stale dimming has not been looked at on a real screen.

### GO-061 — Implement category side navigation
- Add Network, Background Processes, and Hardware pages/sections.
- **Acceptance:** navigation is keyboard accessible and consistent with approved mock-up.
- **Status:** Built as the approved draft lays it out (ADR-010, UI_SPEC §2.2): three category cards in the right rail, one open at a time, each opening its switches below it. Each card is a `Pressable`, so it can be reached with Tab and opened with Space or Enter, with a focus ring. Checked on 19 December 2026 through Windows UI Automation on the running app, with no clicks or key presses: every card and switch is listed with its name and type, opening each card through its accessible action shows its switches, and the locked switches report off and disabled. Fixed: the cards now tell a screen reader whether they are open (`accessible-expandable`, which Slint needs before it reports the expanded state), and the power plan switch no longer pushes its switch onto the card border ("(plugged in)" moved to a second line, "Only while plugged in"). Not yet tested: the Tab order and Space/Enter by keyboard, which need key presses in the owner's window; the expanded state on screen after the next rebuild.
- **Done (27 December 2026, review).** Built as the approved draft lays it out. A headless test now drives it by keyboard alone: Tab reaches each card, Enter or Space opens it and the card reports itself expanded, and Space and Enter turn a switch on and off.

### GO-062 — Implement theme selector
- **Status:** Implemented. Light/Dark/System are persisted to `%APPDATA%`. System mode re-reads the Windows setting each time the window is shown.
- Add approved theme options and persistence.
- **Acceptance:** theme applies without restarting service.
- **Done (27 December 2026, review).** As above; the theme is the app's own and needs no service restart.

### GO-063 — Implement launch-on-startup checkbox
- **Status:** Implemented using the per-user Run key with `--minimized`. Registry errors are shown under the checkbox.
- Register/remove UI startup entry for current user.
- **Acceptance:** setting accurately reflects Windows registration; startup does not begin optimisation.
- **Done (27 December 2026, review).** As above. Starting with `--minimized` only shows the tray: Start is sent only by the button.

### GO-064 — Implement tray startup behaviour
- **Status:** Implemented. `--minimized` starts in the tray, and a named mutex prevents duplicate instances. A second launch signals the running instance to show and focus its window, then exits.
- Start visible or silently in tray according to recorded decision.
- **Acceptance:** repeated login/start does not create duplicate UI instances.
- **Done (27 December 2026, review).** As above.

### GO-065 — Implement user-facing optimisation report
- Show applied, skipped, failed, and restored operations.
- **Acceptance:** user can distinguish full success from partial success.
- **Status:** Mostly met in code and unit tests (18 December 2026, ADR-043, protocol version 10), and run live against the installed service on 19 December 2026: one start and stop, the status carried `restore` and the app's text code rendered it correctly from the service's own frames. Not yet seen on screen. Fixed from the 13 December review: a per-session verdict (full, partial, failed) from the modules, shown in the title, the status pill and the card border, so a partial start is no longer green; counts for what was left alone (background apps, programs kept online) and for what failed, each failure saying the change was left as it was; Windows Update "left as it is" is no longer silent; the "nothing needed changing" opener is used only when nothing failed; and a restore report on the status, so that after Stop the app says how many changes were put back, how many were left because their setting had moved, and after a failed Stop how many are still to do. Tests: 5 in the UI, 3 in the service, 1 in the protocol. Not done: a per-module list. The text stays one compact paragraph because the home card is a fixed 220 px, so a list needs its own place on the screen and the owner's call. `ModuleOutcome::Restored` is still never produced. The network line cannot say that the cut programs are updaters, because the status does not carry the block's scope; that needs a new field and protocol version 11. Still to do: look at the three states on screen, and run a session with a game to read the verdict and counts with the background throttle actually acting.
- **Done (27 December 2026, review).** The per-session verdict (full, partial, failed) shows in the title, the pill and the card border, so full and partial success are told apart; tests in the UI, service and protocol, and live on the installed service. Not built: a per-module list.
- **30 December 2026, owner request:** the line "Settings restored: N changes put back. Your system is ready for optimisation." is gone. After a Stop the card says only what could not be put back. A full restore is shown by the card returning to "Ready to game?".

## M7 — Verification and release

### GO-070 — Build benchmark harness
- Integrate PresentMon capture/analysis workflow for repeatable game tests.
- **Acceptance:** benchmark instructions record machine, game, driver, power state, and test scenario.
- **Status:** Done (25 December 2026). `docs/BENCHMARK.md` gives the setup, the protocol and the definitions. `tools/benchmark/Invoke-BenchmarkRun.ps1` records, with every run, the machine, each GPU with its driver version and date, the display mode, the Windows build, the power source, battery and plan, the background load, Game Optimizer's state and modules, the game, the scenario and notes. It then captures with PresentMon 2.6.1 (Intel-signed; hash checked), with optional ping to the game server and temperatures during the run. `Get-FrameSummary.ps1` computes average fps, 1% and 0.1% lows (only with enough frames), frame-time percentiles, stutters, dropped frames, displayed fps and latency. `Compare-Benchmark.ps1` compares off and on. `Test-Benchmark.ps1` checks the maths on made-up captures (21 checks pass). Tried on the development PC on an animated test window, not a game: 143.5 fps on the 144 Hz screen, conditions and temperatures recorded. PresentMon works without administrator rights for programs under the user's account. Not yet tried on a game.

### GO-071 — Measure application overhead
- Measure idle/active service and hidden UI/tray CPU/memory.
- **Acceptance:** measured results and budgets are published; regression tests are repeatable.
- **Status:** Measured on 24 December 2026 (ADR-044) with `tools/measure-overhead.ps1`: window open, hidden, and one session with the background throttle and update hold, no game. Both programs stay under 0.5% of one core in every state. The service holds about 2 MB of its own memory, the app about 10 MB. The app's working set is 37.6 MB after its window has been shown, above the 30 MB accepted in ADR-009. The owner accepted the proposed budgets on 24 December 2026, with the trim on hide. The app now gives its own memory back two seconds after it hides: 2.6 MB hidden instead of 37.6 MB, 29.9 MB with the window open, and the window draws normally when opened again. Not yet measured: a session with a game, the network block on, the service by cycle count (needs an elevated run), longer runs. **25 December 2026:** the live runs in a Fortnite lobby have since read the service with a game running, and once with the block on (0.14 s of CPU in 60 s, ADR-039). They were not runs of the script, and not in a match. **25 December 2026, later:** build d6e5b47 was measured with the script, window open, hidden and in one session with no game (ADR-044).
- **26 December 2026:** measured in a session with Fortnite running and the block on (build 3e32e2e, 18.5 minutes): service 0.14% of one core and 10.5 MB at most, app 0.66% and 37.9 MB at most. Read through WMI every 10 s, not with the script; whether the app window was open was not recorded (ADR-044).
- **Done (29 December 2026).** Measured on build 4d96bf0, idle, hidden and in a session (ADR-044). The results and budgets are published and the run repeats with one command. Limits: no game in the script's runs, and the service's CPU is tick-based. The one missed budget is tracked in GO-056.

### GO-072 — Test optimisation benefit and regressions
- Run repeated baseline/optimised trials.
- **Owner request, 15 December 2026:** once production is done, compare the app active and inactive side by side, to see whether it actually helps: input latency, ping and packet loss, frame rate and smoothness.
- **Protocol to use:** the same game, scenario, map or route and time of day for both states. Alternate off and on runs so drift cannot favour one side. Several runs each, with medians and spread reported. The app's state, power source and background load are recorded for each run.
- **Measures:** frame rate and 1% lows, and frame-time distribution, from PresentMon. Input latency from a measured source such as the NVIDIA overlay's PC latency, or a measurement tool, and never from an estimate. Ping and packet loss to the game server, recorded for the same route. ICMP to the gateway is not a substitute for the game's own UDP traffic and is reported as a different measure.
- **Acceptance:** report median FPS, 1% lows, frame-time distribution, latency, ping and packet loss, temperatures and variance for both states; no unsupported performance claim. A null result is reported as a null result.
- **Dependency:** GO-070 harness and GO-071 overhead. Live game runs need the owner's go and the dev PC checks (idle, no foreground surprise, no build running).
- **Status:** Ready, waiting on the owner's game runs (25 December 2026). The tools follow the protocol above: each run is labelled off or on and checked against the service, the comparison reports medians and ranges per state, and calls a difference real only when the ranges do not overlap with at least 3 runs a side. It also warns when the driver, power or display mode changed between runs. The runs themselves need the owner to play the same scenario at least 3 times each way (docs/BENCHMARK.md §3). Latency: PresentMon's input-to-photon comes from Windows input events, and PC latency needs a Reflex game; neither is a hardware click-to-photon test, and the report says which one it is.
- **29 December 2026:** first attempt, on Apex Legends: no run recorded. Windows refused PresentMon's trace session while the game ran, very likely EA Anticheat (docs/BENCHMARK.md §6). The session stayed stopped and nothing was changed. `Start-BenchmarkSession.ps1` was checked with a stand-in process. Another game is needed, or manual readings for Apex.
- **30 December 2026:** first game runs, on Fortnite, on the development PC. **No significant gain was measured.** Not marked Done (below). PresentMon, attached by process ID, ran beside Easy Anti-Cheat with no warning.
  - **App off against on**, one stretch each: 7 minutes off, then 9 minutes on. On were the switches the owner uses: background throttle with the memory trim, internet block, update hold, Nagle, hard disks, Wi-Fi power, GPU and power plan (the last three changed nothing, as this PC already had those settings or no such plan). 30 s blocks, Mann-Whitney test.

    | Measure | Off | On | p |
    |---|---|---|---|
    | Frames a second | 116.5 | 118.1 | 0.82 |
    | 1% low, frames a second | 59.9 | 64.2 | not tested |
    | Frame time, 99th percentile (ms) | 13.9 | 13.1 | 0.50 |
    | PC latency, median (ms) | 19.0 | 19.5 | 0.48 |
    | Stutters a minute | 15.8 | 11.6 | not tested |
    | Ping to the router, median (ms) | 2 | 2 | not tested |
    | Lost router pings | 0% | 0% | not tested |
    | TCP connect to an Epic server, median (ms) | 118 | 118 | not tested |
    | Free memory, median (MB) | 1,577 | 2,067 | not tested |
    | Pages read from disk a second, 95th percentile | 920 | 158 | not tested |

  - **Wi-Fi scan block alone** (ADR-050), 2-minute blocks in the order off on on off, medians of 5 blocks: Wi-Fi scans a block 2 and 0; router ping spikes of 10 ms or more 2.7 and 3.3 a minute; frames 88.8 and 89.7; 1% low 40.8 and 41.5; PC latency 23.8 and 23.9 ms; nothing lost. The scans stopped and nothing else improved. Frames were lower than in the first test in both states; why is not known.
  - **Not done, so the task stays open:** repeated alternating runs of the whole app, ping and loss to the match server (needs administrator rights to trace), and temperatures. The capture and test scripts were one-off and are not in the repository.
  - **Seen, not acted on:** HP's `AppHelperCap` service keeps about 1.2 processor threads busy, with or without a game. The owner chose to leave it.

### GO-073 — Test crash/reboot/recovery matrix
- Kill UI, crash service, interrupt apply/restore, reboot mid-session.
- **Acceptance:** WFP and non-WFP restoration behave according to the recovery design.
- **Status:** Run on 25 December 2026 (ADR-045, `tools/recovery/Test-CrashRecovery.ps1`). Live, mid-session with the background throttle and update hold: the app killed (the session went on, the app reconnected), then the service killed. Its WFP filters went from 9 references to 0 at once, the service came back after 5.9 s, and startup recovery restored 23 changes in 9 ms. Windows Update values and every process priority were back as before. Every other row of the failure matrix has a test or an earlier live run, listed in ADR-045. Not run: a Windows restart or shutdown during a session (owner steps in ADR-045), and a forced ETW event loss. **25 December 2026, later:** on build d6e5b47 the service was killed mid-session with the full network block on. No filter of the product was left, 71 changes were restored, and the startup sweep put back a program that had inherited Below Normal.
- **Done (29 December 2026).** A restart during a session was run on 25 December (build 3e32e2e), which this entry had not recorded, and again on build 4d96bf0 with the Nagle and hard disk switches on: everything was put back (ADR-045). Limits: Shut down during a session is not tested, with or without Fast Startup, and a real process-event loss has never been forced.

### GO-074 — Test game and anti-cheat compatibility
- Test representative games/launchers/anti-cheat combinations.
- **Acceptance:** known issues and unsupported combinations are documented; no injection or bypass is used.
- **Status:** Documented in `docs/COMPATIBILITY.md` (25 December 2026) from the service log and live runs: Apex Legends under Easy Anti-Cheat (two sessions, followed and restored; the owner mentioned no anti-cheat message after playing), Fortnite under Easy Anti-Cheat and BattlEye (followed once listed), and the test games. Known issue found and fixed (ADR-046): a game not in the list could be throttled when not in front, as Fortnite was on 10 December, where Easy Anti-Cheat refused the priority change. Programs started by a game launcher are now protected. Not tested: kernel anti-cheats other than Easy Anti-Cheat and BattlEye, and PresentMon beside an anti-cheat.
- **Done (29 December 2026).** docs/COMPATIBILITY.md lists the games and anti-cheats run, the known issues and what is not tested, and the product injects nothing. Since the note above, Apex's anti-cheat was corrected to EA Anticheat, and Fortnite and Apex were run with the internet block on (26 December). Limit: only those two games' anti-cheats have been run.

### GO-075 — Installer and upgrade/uninstall
- Package UI, service, assets, config migration and uninstall cleanup.
- **Acceptance:** service install/upgrade/uninstall is clean; user settings policy is documented; product-owned filters are removed.
- **Status:** Done on the development PC, 25 December 2026. With administrator rights: an upgrade from the 19 December service, an uninstall and a reinstall, each with exit code 0. After each install the service and app matched the package hashes, the Start menu and Installed apps entries were there, and no staging folder was left. The uninstall removed the service, the files, the folder and both entries, and Windows listed no network filter of the product. The data folder and the app settings were kept; the 4 games in the game list were still there after the reinstall. The reinstalled service had SeChangeNotifyPrivilege only, delayed automatic start and restart after 5 s. The installed app started as the signed-in user and connected.
  - **Package:** `tools/installer/Build-Package.ps1` makes the package: the app, the service, `Install.ps1`, `Uninstall.ps1`, `Collect-Diagnostics.ps1`, `THIRD_PARTY_NOTICES.txt`, `VERSION.txt` and `SHA256SUMS.txt`, plus a zip (5.3 MB).
  - **Install:** checks the hashes and refuses during a game. It upgrades through the service's own installer, which restores any session first. It adds the app, a Start menu entry and an Installed apps entry, then starts the app without administrator rights.
  - **Uninstall:** removes the service through its own uninstaller, which refuses while the journal lists unrestored changes. It checks that Windows holds no network filter of the product, removes the app, the entries and the user's startup entry, and keeps the data unless asked.
  - **Settings policy:** in `docs/INSTALL.md`.
  - **Not done:** an MSI or MSIX package, and signing (GO-076). An upgrade during an active session (refused without -Force) was not tried.

### GO-076 — Code signing and release security review
- Sign binaries/installer and verify release artifacts.
- **Acceptance:** signature validation, dependency/license audit, and software bill of materials are complete.
- **Status:** Done for the private beta, 25 December 2026; signing waits for a public release. Done: bill of materials (CycloneDX, 269 crates with hashes, from Cargo's resolver for Windows), licence summary, third-party notices in the package, cargo-audit with no vulnerabilities, the yanked serde 1.0.229 replaced with 1.0.230, and the privilege and attack-surface review (docs/RELEASE_SECURITY_REVIEW.md, tools/release/New-ReleaseInventory.ps1). Slint: Royalty-free 2.0, chosen by the owner on 25 December, with the AboutSlint widget on a new About page (ADR-014). The owner decided the product is proprietary (ADR-014) and the first release is an unsigned private beta (ADR-047). Open: a certificate before a public release, and the channel for sending testers the zip's SHA-256. No native C or C++ code ships: Skia is not in the Windows build, which uses Slint's software renderer.

### GO-077 — Prepare v1 release documentation
- User guide, known issues, recovery instructions, privacy notes, support/diagnostic instructions.
- **Acceptance:** clean-machine install and first-session walkthrough succeeds.
- **29 December 2026:** a clean-install fault found and fixed. Both programs loaded `VCRUNTIME140.dll`, which Windows does not include, so on a PC without the Visual C++ redistributable neither would have started. The C runtime is now built in (`.cargo/config.toml`), `Build-Package.ps1` refuses a program that asks for it, and CI builds the package; that passed. The walkthrough on a clean PC is still the owner's step.
- **Status:** Documentation done, 25 December 2026; walkthrough pending. docs/USER_GUIDE.md covers the first session, each switch, the tray, how settings are put back, manual recovery, privacy, known issues and getting help. `Collect-Diagnostics.ps1` (tools/support) ships in the package and the install folder; it zips the log, game list, app settings, version and a system report without administrator rights, and was tried on the development PC. The clean-machine install and first-session walkthrough needs a second PC or a fresh Windows install, so it is an owner step.
- **27 December 2026:** not done. USER_GUIDE brought up to date: "Fix it by hand" now covers the Nagle values, the Wi-Fi power and hard disk settings and the GPU preference, which it did not; the privacy notes say the log keeps file names, not folders, and that the block reads other programs' network rules without changing them. The clean-machine walkthrough is still the owner's step.

## Milestone exit gates

- **M1:** UI can hide/restore from tray; service starts; secured IPC and session states work.
  - 27 December 2026: passed. All nine tasks done on review (GO-010 to GO-018).
- **M2:** game/process context is reliable enough for user-triggered sessions.
  - 27 December 2026: passed, with the limit that Windows can refuse the process trace at Start (seen once, with Apex Legends); the session then says it cannot follow its game. All six tasks done on review (GO-020 to GO-025).
- **M3:** reversible operation framework and crash recovery pass before broad system changes are added.
  - 25 December 2026: not passed in full. The framework is shown by tests. Crash recovery is partly shown: through the service's own list of restorers only process changes are proven by test, the new startup sweep has not run live, and a Windows restart during a session is not tried.
  - 25 December 2026, later: not passed in full. Tests now show that each of the four journaled changes has one restorer in the service's own list, that the service puts a power plan back at Stop and when it starts, and that the Windows Update pause is put back (against a test registry key). The startup sweep ran live on build d6e5b47. Only a Windows restart or shutdown during a session is not tried.
  - 25 December 2026, evening: passed. A Windows restart during a session was run live (GO-030). Recorded as untried: a shut down during a session and lost power.
  - 26 December 2026: all ten M3 tasks are Done, two of them with limits the owner accepted (GO-035, GO-039).
- **M4:** the computed block list of the allowlist design (ADR-031, Step 1) is reliable; strict mode remains disabled unless separately approved. Reworded on 25 December 2026: ADR-031 replaced Blocklist Mode.
  - 25 December 2026: not passed in full. The block list is partly shown: unit tests, and one lobby run of the older build. The code that builds the real filters has no test, and no match was tried. Strict mode is not built; that rests on reading the code.
  - 25 December 2026, later: not passed in full. The code that builds the real filters now has tests (one needs administrator rights and runs on CI), Start and the follow task are tested with fake rules, and a test holds the service's block rules to naming a program. Live on build d6e5b47, with no game: a full block was gone after Stop and after a killed service, and a blocked UDP program got no reply over IPv4. No match has been tried, IPv6 to a remote host is not shown, and a new program is online until it is seen (GO-044).
  - 26 December 2026: not passed in full. A full Fortnite match ran with the block on, with no lag or disconnects reported (GO-044). Blocking IPv6 to a remote host is still not shown (GO-043).
  - 27 December 2026: not passed in full. GO-049 is done. Open: GO-043 (IPv6 to a remote host, needs a network with IPv6) and GO-047 (other firewalls).
  - 29 December 2026: passed, with limits the owner accepted: IPv6 to a global address and real third-party firewalls are not tried (GO-043, GO-047).
- **M5:** telemetry is honest about unsupported sensors and has measured overhead.
  - 25 December 2026: not passed in full. Honesty about sensors is partly shown: "CPU temp" is not proven to be the CPU. Overhead was measured on an older build only.
  - 25 December 2026, later: not passed in full. "CPU temp" is still not proven to be the CPU. Overhead was measured on build d6e5b47: CPU was small, and the app's working set with its window open was 39.9 MB against the 30 MB budget (GO-056).
  - 27 December 2026: not passed in full. GO-057 is done. Open: GO-052 (whether "CPU temp" is the CPU) and GO-056 (memory with the window open).
  - 29 December 2026: not passed in full. GO-056 is done. Open: GO-052 (whether "CPU temp" is the CPU).
  - 29 December 2026, later: passed, with the limit that "CPU temp" matched OMEN Gaming Hub once, at light load (GO-052).
- **M6:** approved UI controls map to service-reported state.
  - 27 December 2026: passed. All six tasks done on review (GO-060 to GO-065); limits are in each task.
- **M7:** compatibility, performance, recovery, signing, and release checks pass.
  - 29 December 2026: not passed. GO-071, GO-073 and GO-074 are done. Open: GO-072 (game runs) and GO-077 (clean install). Signing waits for a public release (ADR-047).

## Later features (not scheduled)

### GO-080 — Improve input delay during a session
- Owner request, 15 December 2026: input delay has been bad lately and should be improved in a later feature.
- Evidence to start from: the 13 December diagnosis in memory (RAM nearly full, heavy page reads during Apex, Windows Update and Store installs busy, DPC time low).
- **Acceptance:** a measured before and after on the development PC for input-to-frame latency and page reads, in the same scenario; no claim of a gain that is not measured; every change journaled and restorable; no process killed, suspended or given Realtime priority.
- **Status:** Not started. Builds on the background throttle (ADR-032) and the memory trim idea in the 13 December discussion. Needs a measurement harness first (GO-070).
- **29 December 2026:** first step built, not measured. The owner chose a memory trim of background programs, as the switch "Improve input delay" under Background processes, off by default (ADR-049). Unit and live-process tests pass; it has not run in an installed build or a game. PresentMon cannot run beside Apex (GO-072), so input delay there cannot be measured by this project; page reads and available memory can, and the log records the memory each trim frees.
- **30 December 2026:** run in Fortnite with the other switches (GO-072). PC latency did not improve (19.0 ms off, 19.5 ms on). Page reads and free memory improved in that run, which was one stretch each way and changed several switches at once, so the trim's own effect is not known. Not marked Done: no gain in input delay.
