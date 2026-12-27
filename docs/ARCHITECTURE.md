# Technical Architecture

**Status:** Selected direction; implementation details require prototypes

## 1. Architecture overview

The baseline design uses two main processes and a set of logical Rust modules:

```text
┌─────────────────────────────────────┐
│ Game Optimizer UI / Tray Host       │
│ Slint + tray-icon                   │
│ Home • Categories • Settings • Tray │
└──────────────────┬──────────────────┘
                   │ Secured Named Pipe
                   │ Versioned requests/events
┌──────────────────▼──────────────────┐
│ Game Optimizer Windows Service      │
│                                     │
│ Session Manager • Game Detection    │
│ Network Engine • Process Engine     │
│ Hardware/Power Engine • Telemetry   │
│ Recovery Journal • Watchdog         │
└──────────────┬──────────────────────┘
               │
      Windows APIs / ETW / WFP
      Power APIs / vendor telemetry
```

The UI process may hide its main window, but the small tray host remains alive. The service is independent and owns privileged operations and recovery. A future separation of telemetry into another process is not required unless profiling justifies it.

## 2. Technology choices

### 2.1 Rust 2024

Use the Rust 2024 edition and pin the toolchain in `rust-toolchain.toml`. Pin dependencies in `Cargo.lock`. Adopt `windows` crate features narrowly; avoid importing large API surfaces that are not used.

C#/.NET Native AOT is the fallback path if Rust's Windows interop complexity materially slows delivery. Do not mix languages simply for preference; introduce a C++ component only for a concrete interop/SDK requirement.

### 2.2 Slint UI

Use Slint with the winit backend and software renderer, plus the `tray-icon` crate for the notification area (ADR-009). This keeps runtime overhead low, avoids an OpenGL context, and avoids a browser-based rendering engine. Measure memory again whenever UI dependencies or renderer features change. The UI owns presentation and user preferences only. Do not put WFP or other privileged system mutation logic in the UI.

### 2.3 Windows Service

The service owns:

- Session lifecycle and state machine.
- Game/process detection.
- Privileged WFP operations.
- Temporary process/QoS/power changes.
- Recovery journal and boot-time recovery.
- Telemetry requiring privileges.
- Diagnostics and structured logging.

The service should be demand-start or auto-start according to measured requirements and the final startup experience. This is still a deployment decision. The UI startup checkbox is separate from service start type.

## 3. Module boundaries

**Dependency direction** (GO-010). A crate may use only the crates listed after it; a test in `optimizer-service/src/source_scan.rs` fails on any other workspace dependency.

| Crate | May depend on |
|---|---|
| `optimizer-core` | none |
| `game-detection` | none |
| `network-engine` | none |
| `process-engine` | `game-detection` |
| `optimizer-ui` | `optimizer-core`, `process-engine` |
| `optimizer-service` | `optimizer-core`, `game-detection`, `process-engine`, `network-engine` |

The UI never depends on `network-engine`: WFP changes belong to the service (§2.2). No library crate depends on the UI or the service.

### 3.1 `optimizer-core`

Platform-independent or platform-light business logic:

- Session state machine.
- User profile and configuration schema.
- Optimisation plan validation.
- Operation result types.
- Recovery journal model.
- Policy and exception models.

### 3.2 `optimizer-service`

Windows Service host, IPC server, lifecycle management, health/watchdog behaviour, and orchestration. Keep the service entry point thin; move business logic into testable modules.

### 3.3 `game-detection`

- ETW process-start/process-stop event consumption.
- Initial process enumeration when service starts or event loss occurs.
- Process identity tracking, including PID reuse protection through creation identity/timestamp.
- Parent/child process relationship tracking.
- Foreground-window context as a supporting signal.
- Configured game executable/profile matching.

Do not assume every game dependency is a child process. Some launchers, anti-cheat services, update helpers, and authentication processes run separately and need explicit profile associations.

### 3.4 `network-engine`

- WFP engine/session wrapper.
- Provider and sublayer registration/management.
- ALE application identity filters.
- Blocklist and allowlist policy compilation.
- Dynamic session lifetime.
- Rule conflict detection and diagnostics.
- Restore/cleanup handling.

Use WFP dynamic sessions for temporary filter objects. Use explicit transactions for related add/remove operations. Filter weights and sublayer priorities must be deliberately chosen and tested alongside Windows Firewall and third-party endpoint security products.

### 3.5 `process-engine`

- Process identity and classification.
- Priority/QoS changes.
- Background-app policies.
- Protected-process exclusions.
- Save/restore of process-scoped state.

Do not blindly set every background process to EcoQoS or low priority. Start with a narrow policy and validate the effect.

### 3.6 `hardware-engine`

- Power scheme discovery and save/restore.
- CPU/GPU/memory sensor abstraction.
- Optional Windows graphics-preference handling.
- Optional vendor SDK adapters (NVAPI/ADL) behind interfaces.
- AC/battery and thermal context.

Keep vendor-specific dependencies optional and isolated so a missing SDK/driver does not break the base application.

### 3.7 `performance-engine`

- Telemetry sampling coordination.
- Frame-time benchmark capture/analysis integration.
- Baseline/after-run summaries.
- Optimiser overhead measurement.

PresentMon should initially be an external benchmark/integration dependency, not a reason to build a permanent overlay. Review version, license, packaging, privileges, and telemetry-provider dependencies before redistribution or embedding.

### 3.8 `optimizer-ui`

- Home screen and category navigation.
- Theme/startup settings.
- Tray icon and menu.
- IPC client and event subscription.
- Rendering and state presentation.

The UI must not independently infer that an optimisation succeeded; it should display service-reported results.

## 4. IPC contract

Use a local Windows Named Pipe with restrictive ACLs. Define a versioned protocol, framed messages, bounded message sizes, and typed payloads.

Example request shape (illustrative only):

```json
{
  "protocol_version": 1,
  "request_id": "unique-id",
  "command": "start_optimization",
  "profile_id": "default"
}
```

Example event shape (illustrative only):

```json
{
  "protocol_version": 1,
  "event": "session_state_changed",
  "session_id": "session-id",
  "state": "active",
  "applied": ["network.blocklist", "process.ecoqos"]
}
```

Protocol requirements:

- Validate protocol version, message length, enum values, and identifiers.
- Reject unknown privileged commands.
- Use request IDs for correlation and duplicate protection.
- Do not accept arbitrary process paths or shell commands as instructions from the UI.
- Authenticate/authorise the client from the pipe security context.
- Log malformed or unauthorised requests without leaking sensitive data.
- Support service restarts and UI reconnection.

**Protocol version (25 December 2026).** The examples above are illustrative only. The source (`crates/optimizer-core/src/protocol.rs`) is at version 11, and the service installed on the development PC is still at version 10. *Later on 25 December:* build d6e5b47, at version 11, was installed there.

- Version 11 adds one status issue, `NetworkRulesLost`: the session's network block ended without being asked to (§6).
- An older UI cannot read an issue it does not know, so the version was raised, and a UI and a service of different versions say so instead.
- The UI then says first that the block ended, and does not show the session as a full success.
- Version 11 is unit tested, and has not been run live or seen on screen. *Later:* build d6e5b47 ran live with it. A `NetworkRulesLost` report has not happened live or been seen on screen.

## 5. Game detection

Use ETW to observe process lifecycle rather than relying only on a tight polling timer. Combine event-based tracking with:

- A process enumeration snapshot when the service starts.
- A controlled resynchronisation after ETW session loss or event-buffer loss.
- Foreground-window information to help determine the active game.
- User-managed game profiles for executable names/paths and known dependencies.

Handle process IDs being reused. Never assume the process with the same PID after a stop event is the same process instance.

Game detection is intended to establish session context. Automatic optimisation activation is not yet confirmed. The manual Start Optimisation button remains the approved entry point until an automatic-start policy is explicitly decided.

## 6. WFP design

- Use WFP user-mode management APIs.
- Use ALE layers for application identity where suitable.
- Use dynamic sessions for temporary rules.
- Use transactions to group changes and avoid partial filter sets.
- Maintain application exceptions and system networking protections.
- Keep a diagnostic record of filters/rules owned by the product.
- Remove only the product's own filters/provider objects.
- Detect BFE unavailable state and WFP conflicts.
- Provide an emergency “disable this session's network restrictions” path.

Strict allowlisting must be separately gated. Do not treat the entire Windows networking stack as a simple list of application executable paths. Shared service-host processes and system networking components require careful policy analysis.

As built (note of 25 December 2026): the network block is a computed list, one Block per IP version for each program file that is not kept online (ADR-031, ADR-039). Strict default-deny is not built. Conflicts with other firewalls or VPNs are not detected or reported.

**Rule check during a session (25 December 2026).** A restart of the Base Filtering Engine removes every dynamic filter without telling the service.

- While a session has network rules (the block or the update hold) and follows processes, the service asks Windows every 30 s which of the product's filters it lists, through a new engine handle, as the session's own is expected to be dead after an engine restart.
- If one of those filters is missing, or the engine is not running, the service releases what is left, reports `NetworkRulesLost` and does not block again in that session.
- The session stays Active, the other modules go on, and Stop and Start block anew.
- If Windows cannot be asked for any other reason, the service logs a warning and changes nothing.
- The tests for this use fake rules as a stand-in for the engine, the timer at a shorter interval. An elevated test has Windows list the real rules; it runs on CI and returns early without administrator rights. No real engine restart has been tried.

## 7. QoS and process management

`SetProcessInformation` exposes process power-throttling controls, including EcoQoS classification. EcoQoS is suitable for work not contributing to the foreground user experience; it is not a guarantee of E-core placement. Windows makes scheduling decisions.

Use process priority changes conservatively. If a game's priority is adjusted, High may be evaluated; Realtime is prohibited. Do not override MMCSS thread registration for external game threads. MMCSS is designed for multimedia applications to associate their own time-sensitive threads with tasks.

**Inherited priority (ADR-033).** Windows gives a new process its creator's priority class when that class is Below Normal. A process started by one the session lowered, an heir, is therefore at Below Normal because of the session. A pass records it, so Stop puts it back to Normal, and puts it back at once if it is protected or in use.

The heir sweep and the cap rule (added 25 December 2026):

- At the cap of 384 throttled processes, a pass still looks at heirs and puts them back to Normal instead of throttling them.
- When a session is restored (Stop, the restore after the game exits, or service shutdown), the service restores the journal first, then reads the process list up to three times and puts back the heirs that no pass had recorded, whatever their age, protected programs included.
- Each of them gets a journal record before it is changed, so one whose put-back fails stays listed for Restore.
- A heir that is put back is remembered, so what it started is recognised too.
- What a heir started is not recognised if that heir ended before any pass or sweep reached it, at Stop as after a crash.
- When a service starts after one that did not stop its session, it notes from the journal what had been lowered, restores the journal, and then makes the same sweep.
- That start can find less than a Stop, because the full list of lowered processes is held in memory. A child of a program whose journal record had already been closed is not found.
- A child of a program that had exited before the service started again is not found either, nor is a process a heir had started before that heir was recorded, if it has no record of its own.
- The sweep is unit tested on real processes. It ran live on 25 December (build d6e5b47), at Stop and after the service was killed. No test uses a protected heir or makes a heir's put-back fail. Of the limits above, a test shows the exited program; the others come from reading the code.

## 8. Power management

- Read and record the current active power scheme.
- Only switch to an available, supported scheme selected by product policy/user settings.
- Restore the exact prior scheme after the session.
- Account for laptops on battery and thermal/power limits.
- Do not force maximum CPU state or global core parking settings.
- Handle scheme deletion/unavailability gracefully.

## 9. Sensor and performance telemetry

Define a provider abstraction per metric, with metadata:

- Metric ID and unit.
- Hardware adapter/component identity.
- Source/provider.
- Timestamp and age.
- Availability state (available, unsupported, permission denied, transient failure, stale).
- Sampling cost/interval.

Do not make CPU/GPU temperature a mandatory capability of the entire app. RAM capacity/usage is available through standard Windows memory APIs, while RAM module temperature depends on sensor/firmware/vendor support.

Do not run high-frequency telemetry loops continuously when the app is idle. Use event-driven wakeups where possible and measure the cost of each sensor provider.

## 10. Configuration and storage

- Store per-user UI settings separately from service-owned privileged state.
- Use versioned configuration schemas and migration routines.
- Validate config paths and values.
- Store recovery journal in a service-owned location with restrictive ACLs.
- Use atomic file replacement and bounded journal size/rotation.
- Avoid storing game credentials, user content, or unrelated activity history.

## 11. Logging and diagnostics

- Structured logs with timestamps, module, severity, session ID, operation ID, and Windows error code.
- Do not log full user documents or unrelated process command lines.
- Record what operation was attempted, whether it was applied, and how it was restored.
- Provide an exportable diagnostic bundle with user consent; scrub usernames and paths where practical.
- Ensure the logging pipeline does not become a continuous disk-I/O source during gameplay.

## 12. Failure domains

| Failure | Required response |
|---|---|
| UI closes/hides | Service continues; tray host remains after X-hide |
| UI killed by Task Manager | Service owns session and recovery independently |
| Service crashes | WFP dynamic objects are released with engine session; journal supports later recovery of other changes. The next start also puts back programs that inherited the lower priority, within the limits in §7 (25 December 2026; unit tested, and run live on build d6e5b47) |
| Windows restarts | Service startup recovery checks incomplete journal before new optimisation |
| ETW events lost | Re-enumerate processes and rebuild state |
| WFP/BFE unavailable | Fail closed for the optimiser feature: do not claim network rules are active; preserve normal network operation |
| Network rules disappear during a session (BFE restart) | Report `NetworkRulesLost`, release what is left and do not block again; the session stays Active (25 December 2026; unit tested with fake rules, no real engine restart) |
| One module fails | Roll back that module or report partial optimisation explicitly |
| Sensor unavailable | Show unsupported/unavailable without blocking other features |
| IPC disconnect | UI reports disconnected; service continues safe lifecycle management |

## 13. Dependency and toolchain discipline

- Pin Rust toolchain and crates.
- Audit crate licensing and maintenance.
- Avoid dependencies that start background services or add telemetry without approval.
- Keep release builds reproducible.
- Maintain a software bill of materials for releases.
- Review third-party SDK redistribution terms, especially vendor GPU interfaces and PresentMon components.
