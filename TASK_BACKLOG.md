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
- Pin Rust 2024 toolchain; add format, lint, test, and Windows build checks.
- **Acceptance:** CI runs `cargo fmt --check`, Clippy, unit tests, and a Windows target build.

## M1 — Native application foundation

### GO-010 — Create Cargo workspace and crate boundaries
- Create only the crates needed for the first vertical slice.
- **Acceptance:** workspace builds on the selected Windows target; dependency direction is documented.

### GO-011 — Implement structured logging
- Add bounded structured logs with session/operation correlation.
- **Acceptance:** logs record errors and state transitions without high idle I/O or unnecessary personal data.

### GO-012 — Implement versioned configuration schema
- Add defaults, validation, schema version, and migrations.
- **Acceptance:** invalid settings are rejected safely; old schema migration is tested.

### GO-013 — Build UI window shell
- **Status:** Preview built (`crates/optimizer-ui`). All custom controls are keyboard-focusable, with a visible focus ring.
- Implement main window, layout containers, controls, and theme plumbing.
- **Acceptance:** UI opens, resizes as designed, and does not use Electron/WebView runtime.

### GO-014 — Implement notification-area icon and menu
- **Status:** Implemented. Hide on X, single instance and zero CPU while hidden verified. Exit restores a preview session before quitting. Windows shutdown/sign-out behaviour is not yet tested, and final tray icon art is pending.
- X hides the main window; tray Open restores it; tray Exit invokes deliberate shutdown.
- **Acceptance:** repeated hide/restore works; tray icon is cleaned up on exit; hiding does not stop the service.

### GO-015 — Implement Windows Service skeleton
- **Status:** Implemented (`crates/optimizer-service`, ADR-015): `install`, `uninstall` and `run` commands, plus SCM Stop and Pre-shutdown handling. Verified on 8 December 2026 under the real SCM: install, config (LocalSystem, only `SeChangeNotifyPrivilege`, service SID, delayed auto-start, crash restart), and Stop with an active session restoring it in about 0.3 s. Crash test passed: force-killing the service during an active session made the SCM restart it after about 6 s (event log: "terminated unexpectedly... Restart the service"), and it came back Idle. The service accepts Pre-shutdown with a 30 s timeout configured. Note: with no recovery journal yet (GO-030) the killed session is simply dropped; that is harmless today because no modules change the system. Not yet tested: a real Windows restart with an active session, and upgrade over a running install.
- Add install/start/stop handling and service status reporting.
- **Acceptance:** service starts/stops correctly and handles SCM shutdown callbacks.

### GO-016 — Implement secure Named Pipe IPC
- **Status:** Implemented. Restrictive ACL, remote clients rejected, first-instance check, versioned typed messages (`optimizer-core::protocol`), 64 KiB frame limit and request IDs. Verified against the installed service: a standard user can read/write the pipe but cannot create a competing instance (access denied), and the release UI accepts the real service's process. With the service stopped and a fake pipe server reporting an ACTIVE session, the release UI showed Offline; this was not confirmed against a control case proving the fake server was accepting connections, so treat it as likely rather than proven.
- Add ACLs, typed messages, protocol versioning, bounded frames, request IDs, and validation.
- **Acceptance:** authorised UI can connect; unauthorised clients and malformed commands are rejected.

### GO-017 — Implement service/UI reconnect and health state
- **Status:** Implemented. The UI shows Offline with controls disabled, reconnects with backoff (up to 10 s), and shows only service-reported state. Tested: UI killed and restarted mid-session, and service stopped.
- Handle service unavailable, restart, and UI reconnection.
- **Acceptance:** UI reports disconnected/reconnected states and does not falsely display successful operations.

### GO-018 — Implement optimisation session state machine
- **Status:** Implemented in `optimizer-core::session` and owned by the service. Duplicate Start and Stop are tested. No modules are applied yet.
- Add Idle, Preparing, Active, Restoring, and Attention Required states.
- **Acceptance:** duplicate Start/Restore requests are safe and state transitions are unit-tested.

## M2 — Game and process awareness

### GO-020 — Implement ETW process event collector
- **Status:** Implemented (`game-detection::sys::ProcessTrace`, ADR-016). Tested elevated: start and stop events carry (PID, creation time, parent, session, NT image path). Events arrive 1.0 to 2.7 s after the process starts or exits. A session left by a killed run is replaced. An external `logman stop` is reported as the trace ending. Without admin it fails cleanly with access denied and leaves no session. Also works in the installed service with only SeChangeNotifyPrivilege. There a listed game was seen about 2.9 s after it started, and its exit about 1.8 s after it ended. Tracing runs only during a session (ADR-017).
- Subscribe to process start/stop events and handle session shutdown.
- **Acceptance:** events include a validated process identity; ETW failure is reported cleanly.

### GO-021 — Implement process snapshot/resynchronisation
- **Status:** Implemented (`sys::snapshot`, `ProcessTracker::reconcile`). Resync triggers: RT_LostEvent records, and the session's lost counters polled every 5 s. Tested elevated: 287 processes tracked, all with readable creation times. ETW creation time equals `GetProcessTimes`, so snapshot entries match later stop events. Real event loss has not been forced in a test.
- Enumerate existing processes at service startup and after ETW event loss.
- **Acceptance:** tracking state reconciles with the current process list.

### GO-022 — Implement process identity and PID-reuse protection
- **Status:** Implemented (`identity`, `tracker`). Unit tests: a stale stop is ignored, a reused PID reports the old process stopped and the new one started, an old key never resolves to the new process, and a reused parent PID is not a parent.
- Track PID together with creation identity/time and executable identity.
- **Acceptance:** a reused PID cannot inherit the previous process's optimisation state.

### GO-023 — Implement game profile model
- **Status:** Implemented.
  - Model, validation and matching: `profile` (ADR-016), with unit tests and an elevated `watch` test.
  - Storage: `profiles.json` in the service's secured data folder, `%ProgramData%\GameOptimizer` (ADR-017).
  - Editing: Settings → **Add game…** opens the Windows file picker; the service validates and saves the game. Tested through the release UI: add, duplicate refused with the reason shown, and remove.
  - Not yet: editing dependencies and renaming games in the UI.
- Store game executable identity and optional launcher/anti-cheat/dependency associations.
- **Acceptance:** profiles are versioned and validated; unknown dependencies are not automatically trusted.

### GO-024 — Add foreground game context
- **Status:** Implemented (ADR-018). The UI reports the foreground process through an event hook during sessions. The service checks it against its process list and the UI's Windows session, uses it to choose between several running games, and marks whether the followed game is in the foreground. It never ends a session. Tested on the installed service with the release UI on a real desktop.
- Use foreground window/process information as a supporting detection signal.
- **Acceptance:** foreground context does not replace ETW lifecycle tracking and handles access failures.

### GO-025 — Implement manual Start Optimisation request flow
- **Status:**
  - Start and Stop work end to end through the service.
  - A session follows a game from the game list, and Home shows which one. The session restores itself 30 s after the game closes (ADR-017).
  - Tested on the installed service: follow and restore, a returning game cancelling the restore, Stop during the wait, upgrade with an active session, and 20 rapid start/stop cycles.
  - With several listed games running, the session follows the one brought to the foreground (GO-024, ADR-018).
- Connect home-page button to service session creation.
- **Acceptance:** user action produces service-confirmed Preparing/Active/Failure states.

## M3 — Recovery and safe resource controls

Note, 25 December 2026, for M3 to M5: the Fortnite runs and telemetry readings of that day used the installed build (commit dcfac37, service protocol 10). The crash recovery run of ADR-045, earlier that day, used the service of 19 December. The uncommitted source changes of 25 December are in neither, and they move the protocol to 11. TEST-PENDING

### GO-030 — Implement durable recovery journal
- Persist original state before every temporary change.
- **Acceptance:** crash/restart tests recover incomplete records; writes are atomic and schema-versioned.
- **Status:** Implemented (`optimizer-service::journal`, ADR-019). The journal is a versioned file in a private folder, replaced atomically on every save (the mark to Applied is saved with the next save, and a restore saves once, ADR-034). Incomplete records are restored at service start, before any session, and again by Stop. A journal that cannot be read is never overwritten and blocks sessions. Tested with unit tests, crash tests that kill a child process at six points of an operation and inside a batch restore, and on the installed service (recovery, damaged and newer files, session numbering across restarts, folder access as a standard user).
- **Review:** a six-lens review of the first version found 13 issues, all fixed (compact file with limits that fit together, checked numbers, unknown modules kept, save retry, file owner check, non-blocking Start, uninstall guard, clearer UI messages, protocol 5). Re-tested on the installed service (ADR-019).
- **Not yet covered:** power loss on real hardware and a real Windows restart with an incomplete record are untested.
- **25 December 2026:** the acceptance is met for a killed process and a restarted service. Live: the installed service was killed mid-session, and startup recovery restored 23 changes (ADR-045). Still needs the owner: a Windows restart or shutdown during a session (steps in ADR-045). Power loss stays a recorded limit unless it is tested on hardware.
- **Changed in source (25 December 2026):** a service that starts after a crash also restores programs that inherited Below Normal from ones the journal still lists as lowered (ADR-033 update). TEST-PENDING
- **Limit:** a child of a program whose record had already been closed, or that had exited before the service started again, is not found. ADR-033 lists one narrower case too. TEST-PENDING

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
- **Status:** Done as a prototype (`optimizer-service::ecoqos`, ADR-023). It sets EcoQoS on an approved, unprotected process whose execution speed Windows decides, and nothing else, changing only the execution-speed bit and keeping the process's other throttling policies. Recorded in the journal by state name and restored by Stop, shutdown or recovery. The approval, identity and protection gates are now shared with the priority module (`process_target`). 7 tests, 6 on real child processes, with the state read back from Windows. Docs and code make no core-placement claim. Wired into sessions by GO-035.
- **25 December 2026:** both acceptance criteria are met. Live: the installed service, running as SYSTEM, set and restored EcoQoS on processes of the signed-in user (ADR-024, ADR-034, ADR-045, and the run under GO-035).

### GO-035 — Implement background-app policy model
- Add allowlisted app actions and skip explanations.
- **Acceptance:** no arbitrary process kill/suspend; every action is reversible or app-supported.
- **Status:** Implemented (`optimizer-service::background`, ADR-024). A fixed list of background helpers (sync clients, updaters, helpers), each allowing EcoQoS and Below Normal priority, the only two actions, both reversible with registered restorers. Applied during a session to listed processes as they appear, once the foreground is confirmed, behind the shared gates; every skip is logged and counted. The UI's "Throttle idle apps (EcoQoS)" toggle is sent with Start (protocol 6) and the UI reports what was changed. Tested live on the installed service, including restore by Stop and recovery after the service was killed mid-session.
- **Changed 9 December 2026 (ADR-032):** the owner replaced the fixed list with a blanket throttle. Every program in the user's session that the classifier does not protect gets EcoQoS and Below Normal. Every process of the foreground program and of programs with an audio session is skipped. A throttled program the user switches to, or that starts sound, gets its changes back at once. Changes of a process that exits are closed in the journal. At most 384 processes at a time; the journal holds 1024 open records. Unit tests pass. Run live on the installed service since: 10 December (ADR-033), 11 December (ADR-034, ADR-037), 19 December (docs/COMPATIBILITY.md) and 25 December.
- **25 December 2026:**
  - **Live** (installed build, Fortnite in the lobby): the first pass looked at 113 programs and changed 35. In all, 30 programs were newly Below Normal and 35 newly in efficiency mode, and Fortnite stayed at Normal. Stop restored 66 changes; 2 could not be restored because the stand-in updater of GO-039 had exited. No process differed from before the session.
  - **Acceptance:** no service or app code outside tests ends or suspends a process, and both actions are reversible. One gap: in the installed build, a program that inherited Below Normal and that no pass had recorded can keep it after Stop.
  - **Changed in source:** Stop now looks for such programs and puts back those it can trace to a lowered program, and at the limit of 384 they are put back too. TEST-PENDING
  - **Not marked done** until these source changes pass. TEST-PENDING
  - **Also changed in source:** a service that starts after a crash restores such programs too, working from what the journal still lists as lowered (ADR-033). TEST-PENDING
  - **Gaps these changes do not close:** at Stop or after a crash, what an inheriting program started is not recognised if that program ended before any pass or sweep reached it. After a crash, a child of a program whose record had already been closed, or that had exited before the service started again, is not found either. Such a process keeps Below Normal until it exits. ADR-033 lists one narrower case too. TEST-PENDING
  - **Still needs the owner:** whether switching to a throttled program feels immediate during a game (ADR-032).

### GO-036 — Implement power-scheme discovery and restore
- Read current scheme, select approved alternative, and restore exact prior scheme.
- **Acceptance:** scheme restoration works after normal stop and service restart; AC/battery context is considered.
- **Status:** Implemented (`optimizer-service::power`, ADR-025). Switches to the built-in High performance plan only if it exists, only on AC, and not when a performance plan is already active; never selects Ultimate Performance. The user's plan is journaled first and restored by Stop, shutdown or recovery, unless the user picked another plan meanwhile. Off by default behind a new Hardware toggle, sent with Start. 8 tests, 7 on the real machine with temporary plans, including restore from a fresh journal as after a crash, a copy of a performance plan left alone, and a deleted original plan reported as not restorable instead of retried. This PC has modern standby and no High performance plan, so the real switch has not been run as the service.
- **25 December 2026:** not marked done. The acceptance is met in tests only: they use temporary plans, and a fresh journal stands in for a restarted service. The real High performance switch has never run through the installed service. It needs a PC that offers the plan, or the owner accepting the tests. ADR-026's question about the plan's minimum processor state had no recommendation. ADR-025 was left as it is, so a built-in plan's own values are taken as acceptable. That is an interpretation of the owner's answer, not a separate answer.

### GO-038 — Safety review: standby purge, Ultimate Performance plan, disk sleep
- Reopened by ADR-011. For each item, document what changes, the measured benefit, risks (battery, thermals, stability), the saved state and the restore path, then decide go or no-go.
- **Acceptance:** written decision per item in docs/DECISIONS.md; no code path enabled before approval.
- **Dependency:** GO-030, GO-031, GO-036.
- **Status:** Done (25 December 2026). The review was written on 9 December (ADR-026). The owner answered "yes for m3", read as accepting its recommendations: standby purge no-go (it cannot be undone); no creating the Ultimate Performance plan, with the GO-036 High performance toggle in its place; disk sleep conditional go, narrowed to "Turn off hard disk after" on AC for rotating disks. That condition is not met: this PC has only NVMe and USB storage and no benchmark has shown a pause, so nothing is wired. Benefit was not measured. No code path is enabled, and the power module refuses Ultimate Performance.
  - The standby purge and Ultimate Performance switches are removed from the screen. TEST-PENDING The disk switch is renamed "Keep hard disks spinning during play" and marked "Not available in this version". TEST-PENDING

### GO-037 — Add active-session Stop/Restore UI control
- Add a visible action while optimisation is active.
- **Acceptance:** Stop initiates service restoration and UI remains in Restoring until confirmation.
- **Status:** Done. While a session is active the main button reads "STOP OPTIMISATION" and sends `StopSession`; in Attention Required it reads "RESTORE SETTINGS" and retries the restore. Tray Exit also restores first. The button shows the state the service reports, never its own guess, and is disabled while Preparing or Restoring. Fixed: the service did not send status updates to a client while that client's own request ran, so the UI that pressed Stop jumped from Active to Idle without showing Restoring. Status changes now reach every client during its request, covered by a test over a real pipe that holds the restore and checks that Restoring arrives before the answer.
- **25 December 2026:** checked against the code, the acceptance is met. A session was ended with Stop from the UI on 11 December (ADR-034). In source, Stop now also puts back inherited priorities before it reports Idle. TEST-PENDING

### GO-039 — Hold Windows and app updates during a session
- Added 13 December 2026 at the owner's request: no update the user did not start runs during play, from Windows or from apps Windows does not need.
- **Acceptance:** Windows Update is paused for the session and the user's own pause values come back at Stop and after a crash; app updaters cannot download during the session; nothing is stopped or disabled (D7); what was not held is said.
- **Status:** Implemented and tested live on 13 December 2026 (ADR-041). The toggle "Hold Windows & app updates", on by default, is sent with Start (protocol 9). Windows Update gets the Settings app's pause, at most 12 hours, through the journal. Known updater files lose the internet, services at Start from their image paths and the rest as they start, looked for every 2 s (a live block run of 25 December took 3.5 s for a new program, ADR-039); the keep-online list can keep any of them. Store app updates are not covered. An updater whose folder Windows does not give is kept online, as no rule can name it. Live: Windows took the pause (Settings showed "Updates paused until"), four updaters were blocked at Start, and Stop put the old values back exactly.
- **25 December 2026:**
  - **Live** (installed build, Fortnite in the lobby): a stand-in updater (a copy of curl.exe named updater.exe, not any vendor's updater), started during the session, was refused a connection (the try failed after 30 ms) while an ordinary control program loaded a page. The stand-in's one try before the session timed out, just after the return to the lobby; repeat tries with fresh copies connected in about 0.15 s. The Windows Update pause was put back exactly at Stop, and also after a service kill in the recovery run (ADR-045).
  - **Acceptance, one by one:** Windows Update paused and put back at Stop and after a crash: met. Nothing stopped or disabled: met. App updaters cannot download: shown with a stand-in for one listed name only, and Store app updates are not held, so not met in full. What was not held is said: the user guide says Store app updates are not held. The installed app does not say it. In source, the line under the switch now does. TEST-PENDING
  - **Also not promised:** Edge and Microsoft 365 updates can be downloaded by the Windows Delivery Optimization service, which no rule names, so the hold does not promise that those are stopped (ADR-041). This is from the repo's research and was not observed.
  - **Not done.** Needs the owner: accept Store app updates as a limit, or have the Delivery Optimization cap (D5) built, which could at most slow their automatic downloads and would not hold them. Whether automatic Store updates count for that cap is not documented. The cap was accepted on 9 December and never built. It should be built only after an elevated probe shows that the Windows setting takes effect on Windows 11 Home without a restart, and that resetting it returns the exact earlier state. The probe has not run.

## M4 — Network engine

### GO-040 — Create WFP provider/sublayer wrapper
- **Status:** Done (`network-engine::wfp`, ADR-027). A dynamic WFP session with the product's own provider and sublayer. Listing, adding and removing go through ownership checks. A filter owned by another provider is never listed, never removed, and was shown to survive `remove_all_filters`. 5 elevated tests passed. They skip when not administrator unless `NETWORK_ENGINE_REQUIRE_ELEVATED=1`. Used by the service since GO-044. **25 December 2026:** the acceptance is met (elevated tests of 9 and 13 December).
- Implement lifecycle and product-owned object identification.
- **Acceptance:** only product-owned objects can be enumerated/removed by the module.

### GO-041 — Implement WFP dynamic session manager
- **Status:** Done (`network-engine::session`, ADR-028). `NetworkSession` holds one dynamic engine, always releases it on stop, and checks afterwards that nothing of the product is left. Start failures are named, including a stopped Base Filtering Engine. A real crash test kills a process holding a session and a filter and sees both removed. 14 tests, 8 of them elevated, all passed. Wired into the service by GO-044. **25 December 2026:** the acceptance is met. Live: with the installed service killed mid-session, its filters were gone within half a second (ADR-045).
- Use dynamic session objects for temporary rules.
- **Acceptance:** closing the session releases test filters; crash tests verify cleanup.

### GO-042 — Implement transactional filter application
- **Status:** Done (`Engine::add_filters` and `delete_filters`, ADR-029). Sets of filters are added or removed in one transaction, all or none, and an added set is read back. A set that fails part way was shown to leave none of it. 3 new elevated tests passed. The service uses it since GO-044. **25 December 2026:** the acceptance is met. The case where the read-back finds a filter missing is not tested (ADR-029).
- Add/remove related rules in explicit transactions.
- **Acceptance:** failed transaction leaves no partial active rule set.

### GO-043 — Implement ALE application-identity matching
- **Status:** Implemented (`Condition::App`, ADR-030). A filter can name one program file through its Windows app ID. Live test as administrator: a copied helper was blocked on IPv4 and IPv6 loopback, while the same file at another path and the test process were not, and it connected again once the rule was removed.
- **25 December 2026:** not done. Shown: outbound TCP over loopback, IPv4 and IPv6 (elevated test), and to a remote IPv4 address (elevated test of 13 December to 192.0.2.1, and the live block run under GO-044). Not shown: UDP, and IPv6 to a remote host. Elevated tests for both are in the source; they need a UAC prompt, and the IPv6 one skips when there is no IPv6 route. TEST-PENDING The IPv6 one also asserts that UDP over IPv6 is refused. TEST-PENDING Also not covered: a program on a network share or behind a junction, or one replaced while a rule is active (ADR-030).
- Build/test application-specific rules using supported identity data.
- **Acceptance:** correct process identity is matched for IPv4/IPv6 connection scenarios in the supported matrix.

### GO-044 — Implement Network Allowlist Mode, step 1 (computed block list)
- **Changed 9 December 2026 (ADR-031):** the owner chose an allowlist over a block list. Design and open decisions: docs/REVIEW_NETWORK_ALLOWLIST.md. Earlier input: docs/RESEARCH_NETWORK_BLOCKING.md.
- **Ready:** the owner accepted D1 to D7 on 9 December 2026 (ADR-031). This step comes first (D1). The foreground program and programs playing sound are blocked like any other (D3). WebView2 stays online and Widgets is blocked (D4). No service is stopped (D7).
- Decide each program file of the user: kept online (Windows folder, critical classifier category, game list and programs a running game started, launcher, keep-online list, unverified) or blocked. Add one Block per IP version for each blocked file at Start, and for each program that starts during the session. Wire `NetworkSession` into Start, Stop, shutdown and recovery. Add a network option to `StartSession`.
- **Acceptance:** programs that are not kept online cannot connect out during a session; services, the game, its launcher and anti-cheat are unaffected in test profiles; every Block is gone after Stop and after a killed service; failures are visible.
- **Status:** Implemented; the elevated engine tests pass (13 December 2026), and a live run with the block on was made on 25 December (below). Part 1 (ADR-038) works out the plan. Part 2: the service blocks each file with one Block per IP version, connections that leave the PC only, behind the off-by-default option; programs that start during a session are looked for every 2 s; Stop, shutdown and crashes remove every rule; the UI lists the running programs it will cut before Start. Protocol 9.
- **25 December 2026:**
  - **Live** (installed build, Fortnite in the lobby): the list before Start held 12 programs to block and 111 kept, nothing game-related. A blocked probe was refused, a kept control program loaded a page, and a program started during the session was blocked after 3.5 s. DNS answered, and Fortnite kept 12 to 14 TCP connections. Restore network gave the programs their internet back, and Windows listed no rule of the product. Stop then ended the session with no issues.
  - **Acceptance, one by one:** programs not kept online cannot connect out: shown live for TCP, with the delay above for a new program and the lifted block below; UDP is not shown (GO-043). Services, the game, its launcher and anti-cheat unaffected: unit tests and the lobby run; not shown in a match, and the launcher's and anti-cheat's own traffic was not checked. Every Block gone after Stop and after a killed service: not yet shown live with the full block, because in this run Restore network had removed the rules before Stop. Both were shown live with the update hold's rules (ADR-043, ADR-045); Stop with a block is covered by unit tests with fake rules, and a killed holder by the engine crash test. Failures are visible: met in code and unit tests.
  - **Found in the run:** the service lifted one program's block when a short-lived copy that had exited read as "could not be verified", then blocked it again at once.
  - **Changed in source:** a process that could not be read lifts a block only if it is unread again on the next update and a fresh list of the processes still has it; a reason that was read still lifts it at once. TEST-PENDING
  - **Added in source** (protocol 11): about every 30 s, in a session that can follow processes, the service checks that Windows still lists its rules. TEST-PENDING If one is gone, it removes the rest, reports `NetworkRulesLost` and blocks nothing more; the session stays Active, not Attention Required as the review (section 4) proposed. TEST-PENDING The filtering engine has not been restarted to try this.
  - **Changed in source (app text):** the warning under the switch names app updaters as cut off. TEST-PENDING In a session that has cut programs off and has no game detection, the card also says that no further programs will be cut off. TEST-PENDING The card cuts off a text that is too long, and whether this one fits has not been seen on screen. TEST-PENDING
  - **Not marked done:** the block has not been tried in a match, which needs the owner. The source changes above must also pass their tests. TEST-PENDING

### GO-045 — Implement exceptions and dependency profiles
- With ADR-031 this is the keep-online list: voice chat by default (D2, accepted), VPN programs the classifier does not already protect as networking software, programs the user adds (D6, accepted), and the list shown before Start of the running programs that will lose network access. DNS and DHCP need no exception: they are services under service accounts and are not expected to match (test T3 confirms it).
- Add user-approved launcher, anti-cheat, DNS/DHCP, voice/VPN, and game service exceptions as applicable.
- **Acceptance:** unknown dependencies are surfaced rather than silently blocked.
- **Status:** Implemented (ADR-039). Built-in names: voice chat and WebView2 (ADR-038). The user's list is kept in `ui-settings.json`, sent with Start, added to with one click from the list before Start or during a session, and edited in Settings. The service checks each name.
- **25 December 2026:** the acceptance is met in code and unit tests: before Start the running programs that would lose the internet are listed, each with Keep online (at most 128 names, any others only counted). A program that starts later is not in that list; if it is blocked, it appears in the list shown during the session. In the live run under GO-044 the preview listed 12 programs, and a kept control program kept its access. No on-screen check of the list is recorded.

### GO-046 — Implement emergency network restore
- Release the current product WFP dynamic session/rules.
- **Acceptance:** one action restores normal product-managed network policy; unrelated firewall rules remain untouched.
- **Status:** Done (ADR-039): "Restore network" in the Network card and the list lifts every rule of the session and blocks nothing more in it; the session goes on. Windows is asked afterwards what is left.
- **25 December 2026:** both acceptance criteria are met. The command behind the button (`release_network`) was used in two live runs and the programs had their internet back; a click on the button itself is not recorded. Only the product's own rules can be removed, and a Windows Firewall rule stays (elevated test, 13 December).

### GO-047 — Test WFP conflicts and third-party firewall coexistence
- Exercise Windows Firewall and representative third-party products.
- **Acceptance:** conflicts are detected/reported; the app does not disable another firewall.
- **Status:** Windows Firewall test written (ADR-039): a firewall block on a test program is not undone by this product's Permit, and removing this product's rules leaves the firewall's rule in place. Passed as administrator on 13 December 2026, with no firewall rule left afterwards. Third-party firewalls are not tested yet; the engine can only list and remove the product's own objects (GO-040).
- **25 December 2026:** not done. The NetLimiter and Windscribe services were running during the live block run, and there the blocked probe was refused and the kept control loaded a page. Their settings were not examined, so this is not a coexistence test. "Conflicts are detected/reported" is not met: the product does not detect or report them. "Does not disable another firewall" is met, as it removes only its own objects. Needs the owner: accept the lack of detection as a documented limit or ask for it, and choose a third-party product to test.

### GO-048 — Strict Allowlist feasibility and safety review
- **Status:** Done. Review written (docs/REVIEW_NETWORK_ALLOWLIST.md, 9 December 2026): conditional go. The owner accepted all of section 8, so Step 1 (GO-044) may be built. Step 2 (strict default-deny) also needs the wrapper changes of section 4 and tests T1 to T10 of section 7. **25 December 2026:** the acceptance is met: the written decision exists, and Step 2, the strict mode, is not built.
- Also covers the "Game-only internet isolation" toggle (ADR-011).
- Evaluate shared service hosts, DNS/DHCP, launchers, anti-cheat, and failure modes.
- **Acceptance:** written go/no-go decision; no strict mode ships without passing the review.

### GO-049 — Safety review: Nagle and adapter power toggles
- Reopened by ADR-011. Prefer per-application or per-session scope over global changes. Measure latency and throughput effects and document restoration, then decide go or no-go.
- **Acceptance:** written decision in docs/DECISIONS.md; no code path enabled before approval.
- **Status:** Review written (ADR-042, 13 December 2026). Recommendations: Nagle no-go, because the only documented per-adapter value is delayed ACK, no benefit was found on Windows 10 or 11, and there is no per-program scope. Adapter power conditional go, narrowed to the Wi-Fi power saving value in the active power plan, plugged in, behind a live link check and an M7 benchmark; on this PC it would change nothing, as the plugged-in value is already at maximum performance. Driver property writes are no-go because they restart the adapter and cut the connection. The review also found six dead switches in the UI that look live; it recommends locking and labelling them. **Done 19 December 2026 at the owner's request** after the Apex Legends test showed three of them ON: all six are off, locked and marked "Under review, not available", with no property behind them.
- **25 December 2026:** not done. Both outcomes were taken on the review's recommendations, and the owner has not confirmed them: Nagle no-go, and adapter power a conditional go that is not wired. The Nagle switch is removed. TEST-PENDING The adapter switch is renamed "Wi-Fi max performance while plugged in" and marked "Not available in this version". TEST-PENDING No code path is enabled. No latency or throughput was measured. Wiring waits for a live link check and a benchmark on a PC where the value is not already 0.

## M5 — Monitoring and hardware

### GO-050 — Implement system RAM telemetry
- Read used/available/total memory.
- **Acceptance:** values and units are verified; stale/unavailable status is handled.
- **Status:** Done (ADR-040). **25 December 2026,** installed app during gameplay: the RAM tile read 14.8 GB and 97% against a direct reading of 14.77 of 15.21 GB. It was not compared with Task Manager on screen. The stale and unavailable states are covered by the tile tests (GO-060).

### GO-051 — Implement CPU utilisation telemetry
- Add low-overhead CPU utilisation provider.
- **Acceptance:** sample correctness and overhead are measured.
- **Status:** Implemented (ADR-040); unit tests cover the arithmetic. Overhead was measured: 2.7 ms for one sample of the tiles as they were on 13 December, before the CPU temperature, GPU idle (GO-056), and the whole app's CPU within its budget on 24 December (ADR-044).
- **25 December 2026:** not done. CPU use was roughly consistent with a separate reading, but the two were not read at the same instant, so sample correctness is not measured. It needs a comparison at the same moment, for example with Task Manager.

### GO-052 — Evaluate CPU temperature providers
- Test supported sensor methods on target hardware.
- **Acceptance:** provider capability matrix and limitations are documented; unsupported sensors are handled honestly.
- **Status:** Evaluated (ADR-040), and updated 13 December 2026 after the owner asked for a CPU temperature. No driverless source is the CPU's own sensor, but the Windows thermal zone `_TZ.THRM` is readable without a driver or administrator rights and moves with load on the development PC. Recommendation for the owner: show it as "System temp (thermal zone THRM)", never as "CPU temp", after one comparison with OMEN's CPU reading. **Owner's go, 19 December 2026:** built as "CPU temp" anyway (`thermal.rs`, ADR-040 update). The reading is the counter's value, checked against the plain Temperature counter and against the live read. Whether `THRM` is the CPU or the chassis is still unproven; the OMEN comparison at idle and under load is open.
- **25 December 2026:** not marked done. The capability table and limits are now in docs/SUPPORT_MATRIX.md and ADR-040. During gameplay the app showed 89 °C while `_TZ.THRM` read 89.05, and 87 °C while it read 87.05. So the app shows the zone faithfully, which does not show that the zone is the CPU. Over a 20 minute recording the zone read 85 to 93 °C (median 86) while `_TZ.TZ01` stayed at 20.1 °C. A load step test is still to run. The OMEN comparison needs the owner, or the owner accepting the label as it is. A PC without the `THRM` zone is to read "No sensor", not a failed read. TEST-PENDING

### GO-053 — Implement GPU adapter discovery and utilisation
- Support integrated and discrete adapter identification.
- **Acceptance:** correct adapter attribution on hybrid graphics systems.
- **Status:** Done (`optimizer-ui/src/gpu.rs`, ADR-040): DXGI adapters, the one with most dedicated memory shown, usage from the GPU Engine counters.
- **25 December 2026:** the acceptance is met on one hybrid PC. During gameplay the tile read 48% while the dedicated GPU's busiest 3D engine read 49.8%, and later 28% against 26.4% while the integrated GPU read 40.4%. So the tile followed the dedicated GPU. Added in source: the adapters are listed again when Windows says they changed. TEST-PENDING

### GO-054 — Evaluate GPU temperature providers
- Select supported methods and document driver/vendor restrictions.
- **Acceptance:** no false value when unavailable; provider failure does not affect other metrics.
- **Status:** Implemented (ADR-040): the graphics kernel's adapter performance data, asked only while the GPU is active; none shown when the driver has no sensor.
- **25 December 2026:** during gameplay the tile read 68 °C against 69 from nvidia-smi, and later 66 against 66. In the installed build a failed usage counter also hides the temperature, against "provider failure does not affect other metrics". Changed in source so that it is still read. TEST-PENDING Not marked done until that passes. TEST-PENDING Not checked: that asking only while the GPU is active lets a laptop GPU sleep (ADR-040).

### GO-055 — Evaluate RAM temperature support
- Determine if DIMM/module temperature can be read on supported hardware.
- **Acceptance:** display only when a reliable supported sensor exists; otherwise show unavailable/omit.
- **Status:** Done (ADR-013, ADR-040). No RAM temperature is shown: the RAM tile gives used memory and its share only. Module sensors need a kernel driver, which this product does not install.

### GO-056 — Implement telemetry sampling coordinator
- Coordinate sampling and stop unnecessary polling while idle.
- **Acceptance:** CPU/memory overhead is measured and meets the agreed budget.
- **Status:** Done. The 2 s timer runs only while the window is shown; the GPU sources are opened once. Measured 13 December 2026, GPU idle: 355 ms to open once, then 2.7 ms per sample (3 ms at worst, 3.1 ms of CPU time), about 0.15% of one core at one sample per 2 s.
- **25 December 2026:** the acceptance is met by the 24 December measurement against the accepted budgets (ADR-044): 0.14% of one core and 29.9 MB with the window open, 0.013% and 2.6 MB hidden. One caveat: the PC was short of memory in that run, so the open-window figure may be low against the 30 MB budget (an earlier run read 37.6 MB with the window open), and ADR-044 asks for another measurement before release. Added in source: no sampling while the window is minimised, and no second read within 1 s of the last. TEST-PENDING The overhead of the new build has not been measured. A measurement with a game running belongs to GO-071.

### GO-057 — Evaluate optional GPU preference/vendor APIs
- Review Windows graphics preference, NVAPI, ADL, license and packaging requirements.
- **Acceptance:** written support decision; no overclocking/voltage control included.
- **Status:** Evaluated (ADR-040). Recommendation for the owner: no vendor API in v1.
- **25 December 2026:** not marked done, because the owner has not confirmed a decision. The product follows the recommendation of no vendor API in v1, and the Windows per-game GPU preference is deferred on the reviewer's recommendation (ADR-040). Its switch reads "Not available in this version". TEST-PENDING No overclocking or voltage control is in the code.
- **Review written (25 December 2026):** ADR-040 now covers the Windows graphics preference, NVAPI and ADL, with mechanism, scope, restore path, licences, packaging and what was not verified. It comes from reading published pages only; nothing was run. Its recommendations are not confirmed by the owner.

## M6 — UI integration and polish

### GO-060 — Implement home-page status cards
- Wire CPU/GPU/RAM telemetry and sensor availability.
- **Acceptance:** loading, unavailable, stale and error states are readable.
- **Status:** Met in code and unit tests (18 December 2026); not yet looked at on screen. The 13 December review found six gaps; five are fixed. Loading shows "Measuring…". Unavailable shows "N/A" with "Not supported" (CPU temperature, ADR-040) or "No sensor" (a GPU with no temperature sensor). Error shows "Could not read" (CPU, RAM, GPU counter or GPU sensor) or "GPU unavailable" (DXGI failed), which no longer reads as "No GPU found". Stale is new: when a read fails, the last real figure stays for 6 seconds, dimmed, with "Last read Ns ago", then the tile shows the error. A gap of more than 5 seconds in sampling (a hidden window or a blocked UI) starts every rate over, so the first figure after Show no longer averages the hidden time. Seven new tests cover the GPU reasons, the sensor difference, the RAM failure, the CPU measuring, reading and failing steps, the stale timing and the gap reset. Clippy is clean and the workspace tests pass. Left as is on purpose: a missing GPU counter instance in an otherwise non-empty counter set still counts as 0% and Idle (rare, the stale-LUID case). Still to do: look at the stale dimming and the new texts on screen, and compare the GPU tile with Task Manager under load. The CPU temperature stays N/A; the owner wants it shown (see GO-052). **25 December 2026:** that is out of date. Since 19 December the CPU tile shows the thermal zone reading as "CPU temp" (GO-052), and no tile says "Not supported" now. A PC without that zone is to read "No sensor". TEST-PENDING

### GO-061 — Implement category side navigation
- Add Network, Background Processes, and Hardware pages/sections.
- **Acceptance:** navigation is keyboard accessible and consistent with approved mock-up.
- **Status:** Built as the approved draft lays it out (ADR-010, UI_SPEC §2.2): three category cards in the right rail, one open at a time, each opening its switches below it. Each card is a `Pressable`, so it can be reached with Tab and opened with Space or Enter, with a focus ring. Checked on 19 December 2026 through Windows UI Automation on the running app, with no clicks or key presses: every card and switch is listed with its name and type, opening each card through its accessible action shows its switches, and the locked switches report off and disabled. Fixed: the cards now tell a screen reader whether they are open (`accessible-expandable`, which Slint needs before it reports the expanded state), and the power plan switch no longer pushes its switch onto the card border ("(plugged in)" moved to a second line, "Only while plugged in"). Not yet tested: the Tab order and Space/Enter by keyboard, which need key presses in the owner's window; the expanded state on screen after the next rebuild.

### GO-062 — Implement theme selector
- **Status:** Implemented. Light/Dark/System are persisted to `%APPDATA%`. System mode re-reads the Windows setting each time the window is shown.
- Add approved theme options and persistence.
- **Acceptance:** theme applies without restarting service.

### GO-063 — Implement launch-on-startup checkbox
- **Status:** Implemented using the per-user Run key with `--minimized`. Registry errors are shown under the checkbox.
- Register/remove UI startup entry for current user.
- **Acceptance:** setting accurately reflects Windows registration; startup does not begin optimisation.

### GO-064 — Implement tray startup behaviour
- **Status:** Implemented. `--minimized` starts in the tray, and a named mutex prevents duplicate instances. A second launch signals the running instance to show and focus its window, then exits.
- Start visible or silently in tray according to recorded decision.
- **Acceptance:** repeated login/start does not create duplicate UI instances.

### GO-065 — Implement user-facing optimisation report
- Show applied, skipped, failed, and restored operations.
- **Acceptance:** user can distinguish full success from partial success.
- **Status:** Mostly met in code and unit tests (18 December 2026, ADR-043, protocol version 10), and run live against the installed service on 19 December 2026: one start and stop, the status carried `restore` and the app's text code rendered it correctly from the service's own frames. Not yet seen on screen. Fixed from the 13 December review: a per-session verdict (full, partial, failed) from the modules, shown in the title, the status pill and the card border, so a partial start is no longer green; counts for what was left alone (background apps, programs kept online) and for what failed, each failure saying the change was left as it was; Windows Update "left as it is" is no longer silent; the "nothing needed changing" opener is used only when nothing failed; and a restore report on the status, so that after Stop the app says how many changes were put back, how many were left because their setting had moved, and after a failed Stop how many are still to do. Tests: 5 in the UI, 3 in the service, 1 in the protocol. Not done: a per-module list. The text stays one compact paragraph because the home card is a fixed 220 px, so a list needs its own place on the screen and the owner's call. `ModuleOutcome::Restored` is still never produced. The network line cannot say that the cut programs are updaters, because the status does not carry the block's scope; that needs a new field and protocol version 11. Still to do: look at the three states on screen, and run a session with a game to read the verdict and counts with the background throttle actually acting.

## M7 — Verification and release

### GO-070 — Build benchmark harness
- Integrate PresentMon capture/analysis workflow for repeatable game tests.
- **Acceptance:** benchmark instructions record machine, game, driver, power state, and test scenario.
- **Status:** Done (25 December 2026). `docs/BENCHMARK.md` gives the setup, the protocol and the definitions. `tools/benchmark/Invoke-BenchmarkRun.ps1` records, with every run, the machine, each GPU with its driver version and date, the display mode, the Windows build, the power source, battery and plan, the background load, Game Optimizer's state and modules, the game, the scenario and notes. It then captures with PresentMon 2.6.1 (Intel-signed; hash checked), with optional ping to the game server and temperatures during the run. `Get-FrameSummary.ps1` computes average fps, 1% and 0.1% lows (only with enough frames), frame-time percentiles, stutters, dropped frames, displayed fps and latency. `Compare-Benchmark.ps1` compares off and on. `Test-Benchmark.ps1` checks the maths on made-up captures (21 checks pass). Tried on the development PC on an animated test window, not a game: 143.5 fps on the 144 Hz screen, conditions and temperatures recorded. PresentMon works without administrator rights for programs under the user's account. Not yet tried on a game.

### GO-071 — Measure application overhead
- Measure idle/active service and hidden UI/tray CPU/memory.
- **Acceptance:** measured results and budgets are published; regression tests are repeatable.
- **Status:** Measured on 24 December 2026 (ADR-044) with `tools/measure-overhead.ps1`: window open, hidden, and one session with the background throttle and update hold, no game. Both programs stay under 0.5% of one core in every state. The service holds about 2 MB of its own memory, the app about 10 MB. The app's working set is 37.6 MB after its window has been shown, above the 30 MB accepted in ADR-009. The owner accepted the proposed budgets on 24 December 2026, with the trim on hide. The app now gives its own memory back two seconds after it hides: 2.6 MB hidden instead of 37.6 MB, 29.9 MB with the window open, and the window draws normally when opened again. Not yet measured: a session with a game, the network block on, the service by cycle count (needs an elevated run), longer runs. **25 December 2026:** the live runs in a Fortnite lobby have since read the service with a game running, and once with the block on (0.14 s of CPU in 60 s, ADR-039). They were not runs of the script, and not in a match.

### GO-072 — Test optimisation benefit and regressions
- Run repeated baseline/optimised trials.
- **Owner request, 15 December 2026:** once production is done, compare the app active and inactive side by side, to see whether it actually helps: input latency, ping and packet loss, frame rate and smoothness.
- **Protocol to use:** the same game, scenario, map or route and time of day for both states. Alternate off and on runs so drift cannot favour one side. Several runs each, with medians and spread reported. The app's state, power source and background load are recorded for each run.
- **Measures:** frame rate and 1% lows, and frame-time distribution, from PresentMon. Input latency from a measured source such as the NVIDIA overlay's PC latency, or a measurement tool, and never from an estimate. Ping and packet loss to the game server, recorded for the same route. ICMP to the gateway is not a substitute for the game's own UDP traffic and is reported as a different measure.
- **Acceptance:** report median FPS, 1% lows, frame-time distribution, latency, ping and packet loss, temperatures and variance for both states; no unsupported performance claim. A null result is reported as a null result.
- **Dependency:** GO-070 harness and GO-071 overhead. Live game runs need the owner's go and the dev PC checks (idle, no foreground surprise, no build running).
- **Status:** Ready, waiting on the owner's game runs (25 December 2026). The tools follow the protocol above: each run is labelled off or on and checked against the service, the comparison reports medians and ranges per state, and calls a difference real only when the ranges do not overlap with at least 3 runs a side. It also warns when the driver, power or display mode changed between runs. The runs themselves need the owner to play the same scenario at least 3 times each way (docs/BENCHMARK.md §3). Latency: PresentMon's input-to-photon comes from Windows input events, and PC latency needs a Reflex game; neither is a hardware click-to-photon test, and the report says which one it is.

### GO-073 — Test crash/reboot/recovery matrix
- Kill UI, crash service, interrupt apply/restore, reboot mid-session.
- **Acceptance:** WFP and non-WFP restoration behave according to the recovery design.
- **Status:** Run on 25 December 2026 (ADR-045, `tools/recovery/Test-CrashRecovery.ps1`). Live, mid-session with the background throttle and update hold: the app killed (the session went on, the app reconnected), then the service killed. Its WFP filters went from 9 references to 0 at once, the service came back after 5.9 s, and startup recovery restored 23 changes in 9 ms. Windows Update values and every process priority were back as before. Every other row of the failure matrix has a test or an earlier live run, listed in ADR-045. Not run: a Windows restart or shutdown during a session (owner steps in ADR-045), and a forced ETW event loss.

### GO-074 — Test game and anti-cheat compatibility
- Test representative games/launchers/anti-cheat combinations.
- **Acceptance:** known issues and unsupported combinations are documented; no injection or bypass is used.
- **Status:** Documented in `docs/COMPATIBILITY.md` (25 December 2026) from the service log and live runs: Apex Legends under Easy Anti-Cheat (two sessions, followed and restored; the owner mentioned no anti-cheat message after playing), Fortnite under Easy Anti-Cheat and BattlEye (followed once listed), and the test games. Known issue found and fixed (ADR-046): a game not in the list could be throttled when not in front, as Fortnite was on 10 December, where Easy Anti-Cheat refused the priority change. Programs started by a game launcher are now protected. Not tested: kernel anti-cheats other than Easy Anti-Cheat and BattlEye, and PresentMon beside an anti-cheat.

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
- **Status:** Documentation done, 25 December 2026; walkthrough pending. docs/USER_GUIDE.md covers the first session, each switch, the tray, how settings are put back, manual recovery, privacy, known issues and getting help. `Collect-Diagnostics.ps1` (tools/support) ships in the package and the install folder; it zips the log, game list, app settings, version and a system report without administrator rights, and was tried on the development PC. The clean-machine install and first-session walkthrough needs a second PC or a fresh Windows install, so it is an owner step.

## Milestone exit gates

- **M1:** UI can hide/restore from tray; service starts; secured IPC and session states work.
- **M2:** game/process context is reliable enough for user-triggered sessions.
- **M3:** reversible operation framework and crash recovery pass before broad system changes are added.
- **M4:** the computed block list of the allowlist design (ADR-031, Step 1) is reliable; strict mode remains disabled unless separately approved. Reworded on 25 December 2026: ADR-031 replaced Blocklist Mode.
- **M5:** telemetry is honest about unsupported sensors and has measured overhead.
- **M6:** approved UI controls map to service-reported state.
- **M7:** compatibility, performance, recovery, signing, and release checks pass.

## Later features (not scheduled)

### GO-080 — Improve input delay during a session
- Owner request, 15 December 2026: input delay has been bad lately and should be improved in a later feature.
- Evidence to start from: the 13 December diagnosis in memory (RAM nearly full, heavy page reads during Apex, Windows Update and Store installs busy, DPC time low).
- **Acceptance:** a measured before and after on the development PC for input-to-frame latency and page reads, in the same scenario; no claim of a gain that is not measured; every change journaled and restorable; no process killed, suspended or given Realtime priority.
- **Status:** Not started. Builds on the background throttle (ADR-032) and the memory trim idea in the 13 December discussion. Needs a measurement harness first (GO-070).
