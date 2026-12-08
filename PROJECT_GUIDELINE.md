# Game Optimizer — Product and Engineering Guideline

**Version:** 0.1.0  
**Status:** Baseline specification  
**Date:** 7 December 2026

## 1. Product overview

Game Optimizer is a lightweight Windows desktop utility designed to prepare a computer for a gaming session. It should reduce avoidable competition for network bandwidth, CPU time, memory, and storage activity while preserving the Windows components and services a game needs to function correctly.

The product is not intended to be a generic “FPS unlocker” or a collection of undocumented registry tweaks. Its value should come from identifying unnecessary background activity, applying limited and reversible changes, and verifying whether those changes improve the user's actual experience.

### 1.1 Problem being addressed

During gameplay, other applications and system tasks may compete with the game for:

- Network bandwidth and connection capacity.
- CPU scheduling time and power budget.
- Physical memory and memory bandwidth.
- Disk I/O and background storage activity.
- GPU selection or power/performance policy.

The utility should reduce avoidable contention without breaking networking, audio, input, display composition, anti-cheat, security software, or normal Windows operation.

### 1.2 Product promise

The product prepares the PC for gaming by applying transparent, reversible policies. It does **not** promise a fixed FPS increase, lower ping, or a universal improvement on every machine. A system with little background contention may show little or no measurable change.

The preferred performance outcomes are:

- Fewer avoidable frame-time spikes and stutters.
- More consistent frame pacing and potentially improved 1% lows where background contention is a cause.
- Less unnecessary network activity during a gaming session.
- Lower avoidable background CPU, memory, and disk pressure.
- A clear report of what was changed and what was restored.

## 2. Product principles

1. **Lightweight first.** The utility must have very low idle CPU usage and restrained memory use. Avoid heavy web runtimes and continuous polling.
2. **Safe by default.** Never sacrifice system stability or security for a speculative performance gain.
3. **Reversible.** Every system modification must have a defined inverse operation and a recovery path.
4. **Transparent.** The user should be able to see which optimisation categories are enabled and what the application changed.
5. **Selective.** Optimise known nonessential activity; do not indiscriminately disable Windows services or terminate processes.
6. **Measurable.** Use repeatable tests and frame-time data rather than marketing claims or anecdotal FPS numbers.
7. **Hardware-aware.** Respect AC/battery state, thermal limits, hybrid graphics, driver ownership, and unavailable sensor data.
8. **Windows-native.** Prefer supported Windows APIs over kernel drivers, injection, global registry hacks, or undocumented tricks.

## 3. Scope

### 3.1 Core product scope

- Home screen with a main **Start Optimisation** action.
- Side navigation for optimisation categories.
- Live CPU/GPU/RAM indicators.
- Notification-area/tray lifecycle: X hides the window; tray menu can reopen or exit.
- Settings with theme selection and a launch-on-startup checkbox.
- Windows background service responsible for privileged operations.
- Manual optimisation session with clear active/idle/restoring states.
- Game/process awareness to associate the active session with a game and its required processes.
- Network activity controls using WFP.
- Selective background-process/resource management.
- Power and hardware-policy management where a safe supported API exists.
- Recovery journal and automatic restoration.
- Diagnostics and performance measurements.

### 3.2 Explicitly out of scope for the initial design

- Kernel-mode drivers.
- DLL injection, game hooking, or anti-cheat bypasses.
- Overclocking or voltage modification.
- “One-click” mass disabling of Windows services.
- Automatic termination or arbitrary suspension of user processes.
- Forced CPU minimum state of 100%, global core-parking changes, or forced affinity masks.
- Global Nagle, DNS, MTU, Wi-Fi power, or DSCP tweaks presented as universal latency fixes.
- Standby-list purging, pagefile disabling, RAM-disk creation, or generic NVMe/APST modifications.
- A permanent in-game overlay in the first design.
- A claim that the app can reserve all hardware resources exclusively for a game.

These can only be reconsidered through a documented technical review with evidence, a safety analysis, and an explicit decision.

**Under review (ADR-011):** Global Nagle changes, adapter power changes, standby-list purging, generic disk power changes, and the Ultimate Performance power plan were reopened on 8 December 2026. They remain prohibited in code until reviews GO-038 and GO-049 are approved.

## 4. Interface and user-visible behaviour

### 4.1 Home page

The home page contains:

- A prominent **Start Optimisation** button.
- Side buttons/navigation items for individual optimisation categories.
- A system-performance area with CPU, GPU, and RAM indicators.
- A visible overall state such as Idle, Preparing, Optimising, Restoring, or Attention Required.

The initial category grouping is:

1. **Network Optimisation** — reduce nonessential network activity during gameplay.
2. **Background Processes** — reduce avoidable background resource use.
3. **Hardware Optimisation** — apply supported power/GPU/resource policies.

These category names are working labels and may change after the visual UI draft is reviewed.

### 4.2 Monitoring indicators

- CPU: temperature when supported, utilisation, and optionally frequency/load context.
- GPU: temperature and utilisation when supported, with adapter identification for systems with multiple GPUs.
- RAM: memory used/available and utilisation percentage. RAM temperature may be displayed only when a reliable supported sensor is exposed; otherwise show “Not available” or omit the temperature field rather than inventing a reading.
- Sensor data must identify unavailable, stale, or unsupported values honestly.
- Monitoring must use a measured, adaptive sampling strategy and avoid high-frequency polling without a demonstrated need.

### 4.3 Window and tray behaviour

- Clicking the main window's **X** hides the window and leaves the UI/tray host running.
- The notification-area icon remains available, including in the Windows hidden-icons overflow.
- Selecting the tray icon or **Open** restores the window.
- The tray context menu includes **Open** and **Exit**.
- **Exit** is the deliberate full-exit command. It must not be confused with hiding the window.
- Ending the UI process from Task Manager also terminates the UI/tray host. The service must not depend on the UI process remaining alive to complete or restore an active optimisation session.
- Windows shutdown, sign-out, service stop, and unexpected process termination require defined lifecycle handling and recovery.

The Windows Service is distinct from the UI/tray host. The service owns system changes and session state. Hiding the UI must not interrupt optimisation or recovery.

### 4.4 Settings

Only two settings have been specified so far:

1. **Theme:** a theme selector. Light, Dark, and Follow Windows are sensible initial options, subject to confirmation in the final UI design.
2. **Open on startup:** a checkbox that registers or removes the UI/tray host from the current user's Windows sign-in startup sequence.

The startup checkbox controls launching the desktop UI/tray host. It does not automatically mean that optimisation begins at boot or that the main window opens visibly. Recommended default: launch quietly to the tray. Confirm this behaviour before implementation.

## 5. Optimisation model

Optimisation runs as a session with a clear beginning, active period, and restoration stage.

### 5.1 Session states

- **Idle:** no optimisation changes are active.
- **Preparing:** game/session context is being checked and requested changes are being validated.
- **Active:** selected optimisation policies are applied.
- **Restoring:** the service is reverting temporary changes.
- **Attention Required:** one or more changes could not be applied or restored; the UI must show a useful explanation and recovery action.

Transitions must be idempotent. Repeating Start must not create duplicate filters or apply the same temporary changes repeatedly. Repeating Restore must be safe.

### 5.2 Start flow

1. User clicks **Start Optimisation**.
2. UI sends a versioned request to the service over the secured IPC channel.
3. Service checks permissions, configuration, current session state, and supported operations.
4. Service identifies the active/selected game context where available.
5. Service records the current values of every setting it intends to change.
6. Service applies each selected optimisation module transactionally where possible.
7. Service reports applied, skipped, and failed operations to the UI.
8. UI presents the active state and relevant category status.

If a module fails, the service must either roll back that module or place the session into a clearly reported partial state. It must not silently claim that all optimisation succeeded.

### 5.3 End flow

1. A user stop action, game-session end, explicit Exit policy, or shutdown event initiates restoration.
2. The service removes temporary WFP filters/dynamic-session objects.
3. The service restores process priorities, QoS states, power scheme, and other temporary settings to their recorded previous values.
4. The recovery journal records each completed restoration.
5. The service verifies as much of the prior state as supported APIs allow.
6. The UI reports completion or any remaining issue.

The final UI should expose a clear way to stop optimisation and restore settings while a session is active. This is a necessary control for a reversible optimiser; exact placement and wording await the UI review.

## 6. Technical direction

### 6.1 Selected stack

| Area | Direction |
|---|---|
| Language | Rust 2024 edition |
| Windows APIs | Microsoft `windows` crate / Win32 APIs |
| Desktop interface | Slint UI (software renderer) and `tray-icon` notification-area integration (ADR-009) |
| Privileged engine | Windows Service |
| UI/service IPC | Secured Named Pipes with a versioned message protocol |
| Game/process events | ETW, process enumeration, foreground-window context |
| Network enforcement | WFP user-mode management APIs and ALE application identity filters |
| Background QoS | `SetProcessInformation`, EcoQoS and carefully scoped process APIs |
| Power management | Windows power APIs, including `PowerSetActiveScheme` when appropriate |
| Frame performance | PresentMon for controlled capture and benchmark analysis |
| Configuration | Versioned JSON configuration initially |
| Installer | Signed Windows installer; WiX Toolset is a candidate |

Rust 2024 is selected because the application is Windows-native, service-oriented, and sensitive to memory and runtime overhead. C#/.NET Native AOT remains a technically valid fallback if Rust implementation cost becomes a blocker. C++ may be used for a narrow interop component only if a required vendor SDK or API cannot be integrated cleanly from Rust; it is not the primary language.

### 6.2 Process model

The baseline runtime has two primary processes:

1. **Game Optimizer UI/tray host:** standard-user desktop process, Slint window, settings, tray icon, and IPC client. The main window can be hidden while the tray host remains alive.
2. **Game Optimizer Service:** privileged Windows Service that owns process detection, optimisation, telemetry requiring elevated access, system changes, and recovery.

The UI must not hold privileged WFP handles or independently make system-wide changes. It requests validated operations from the service.

### 6.3 Service privilege model

- Do not default to unrestricted `LocalSystem` without proving it is required.
- Evaluate a dedicated service identity/service SID and the narrowest required privileges.
- The installer may require elevation to install the service and configure components.
- The UI remains a standard-user process.
- Named Pipe ACLs must restrict access to the intended interactive user and administrators/service identity as appropriate.
- The service validates every IPC request; it must not accept arbitrary command lines, arbitrary executable paths, scripts, or unbounded data from the UI.

## 7. Three optimisation pillars

### 7.1 Network optimisation

Goal: reduce nonessential network traffic competing with the game and its required dependencies.

Implementation direction:

- Use Windows Filtering Platform (WFP) at suitable ALE layers for application-aware connection policy.
- Start with a conservative application-specific **Blocklist Mode** that blocks or pauses explicitly selected nonessential applications and known background downloaders.
- Consider a more restrictive **Strict Allowlist / Console Mode** only after extensive testing. It permits the game and explicitly approved dependencies while restricting other applications.
- Maintain explicit exceptions for game launchers, anti-cheat, authentication, voice chat, VPN, DNS/DHCP and other necessary connectivity as applicable.
- Use a dynamic WFP session for temporary filters so filters are removed when the owning engine handle/session is closed, including crash cleanup.
- Keep filter installation and removal transactional and use unique provider/sublayer identifiers.
- Preserve Windows Firewall and third-party security-product policy. Detect and report conflicts rather than silently overriding them.

Important limitations:

- “Only the game uses the internet” is an intended policy goal, not a guarantee that every dependency can be identified automatically. Windows services can share host processes and games may contact multiple services/CDNs.
- Strict mode can break login, launchers, anti-cheat, voice, cloud saves, updates, or Windows networking when an exception is missing. It must be opt-in, clearly explained, and easy to disable.
- The optimiser reduces local competition; it cannot remove ISP congestion, routing distance, server-side load, or radio interference, and must not promise a ping reduction.
- Do not change DNS, MTU, Nagle, DSCP, Wi-Fi channel, or adapter power settings globally as a default optimisation.

### 7.2 Background-process/resource management

Goal: reduce avoidable CPU, memory, and disk pressure while leaving essential components functional.

Implementation direction:

- Use ETW/process lifecycle awareness rather than an always-running rapid polling loop.
- Apply EcoQoS only to clearly nonessential background work where the benefit and side effects are understood.
- Lower process/I/O priority only for an explicit allowlisted set of safe targets.
- Prefer supported app-level pause/quiet mechanisms for sync clients and downloaders where available.
- Pause or stop services only where the service is optional, dependency-checked, and reliably restorable.
- Never arbitrarily suspend or terminate processes.
- Exclude security, audio, display compositor, input, networking, storage, driver, anti-cheat, and game dependency components unless a specific tested exception is documented.
- Do not claim EcoQoS forces work onto E-cores; Windows retains scheduling control.

### 7.3 Hardware and power optimisation

Goal: select safe Windows-supported policies that reduce avoidable performance bottlenecks.

Possible operations, subject to hardware/OS validation:

- Save and restore the active power scheme; optionally select an appropriate existing performance-oriented scheme while gaming.
- Respect AC/battery state and laptop thermal limits.
- Apply a selected game's Windows graphics preference only when supported and user-approved.
- Use optional NVIDIA NVAPI / AMD ADL integrations for extra hardware telemetry or settings only after licensing, compatibility, and maintenance evaluation.
- Display sensor availability accurately; do not invent readings.
- Monitor memory pressure and disk activity to inform the user and avoid unnecessary background operations.

Do not force a 100% minimum CPU state, disable core parking globally, force arbitrary CPU affinity, change pagefile configuration, purge the standby list, create a RAM disk, or disable NVMe power-management features globally.

## 8. Recovery, safety, and failure handling

Every temporary change must be paired with a recovery record. The journal should contain:

- Session ID and schema version.
- Operation identifier and category.
- Target identity (PID plus process creation identity where relevant; application path/version where appropriate).
- Original value/state.
- Requested value/state.
- Applied status and timestamp.
- Restoration status and error information.

Persist the recovery record **before** applying a change. Mark an operation complete only after the change is confirmed. Use atomic writes and corruption-tolerant parsing; never deserialize untrusted configuration into privileged operations without validation.

WFP dynamic sessions provide automatic cleanup for their WFP objects when the corresponding engine session ends. They do not replace the recovery journal for non-WFP changes.

On service startup, inspect any incomplete journal and perform safe restoration before accepting a new session. If a target process no longer exists, mark process-scoped restoration as no longer applicable. If restoration fails, keep a clear diagnostic record and present an actionable warning.

## 9. Performance and quality targets

The following are engineering targets, not verified claims or hard promises:

- Near-zero idle CPU use when no session is active.
- Service memory target: under 20 MB during ordinary idle/active operation, subject to measurement and realistic telemetry requirements.
- UI/tray host should remain small while hidden; the earlier “0 MB UI during gameplay” target is superseded because the tray host remains alive by design.
- No kernel driver.
- No continuously busy polling loop.
- No noticeable network throughput penalty from the optimiser's own filtering.
- Measurable reduction in avoidable overhead compared with a baseline build.

A feature that improves a benchmark but violates system stability, battery safety, anti-cheat compatibility, or recovery guarantees must not ship.

## 10. Benchmarking methodology

Measure before and after using the same machine, power state, driver version, game version, graphics settings, scene/route, and test duration where possible.

Record:

- Average FPS.
- 1% low and, where practical, 0.1% low.
- Frame-time distribution and variance/stutter indicators.
- CPU/GPU utilisation, clocks, temperatures, and power where available.
- RAM use and memory pressure.
- Disk and network activity.
- Optimiser service/UI memory and CPU overhead.

Run repeated trials and report median/variation rather than relying on one run. Keep a no-op or monitoring-only mode to measure the tool's own overhead. Do not attribute an improvement to the optimiser when run-to-run variance is larger than the observed change.

## 11. Repository and code organisation

Proposed Rust workspace:

```text
GameOptimizer/
├── Cargo.toml
├── Cargo.lock
├── crates/
│   ├── optimizer-core/
│   │   ├── session/
│   │   ├── profiles/
│   │   ├── configuration/
│   │   ├── recovery/
│   │   └── optimization/
│   ├── optimizer-service/
│   │   ├── service/
│   │   ├── ipc/
│   │   ├── watchdog/
│   │   └── lifecycle/
│   ├── game-detection/
│   │   ├── etw/
│   │   ├── process-tree/
│   │   └── foreground-window/
│   ├── network-engine/
│   │   ├── wfp/
│   │   ├── allowlist/
│   │   ├── blocklist/
│   │   └── recovery/
│   ├── process-engine/
│   │   ├── priority/
│   │   ├── ecoqos/
│   │   └── background-apps/
│   ├── hardware-engine/
│   │   ├── cpu/
│   │   ├── gpu/
│   │   ├── memory/
│   │   ├── storage/
│   │   └── power/
│   ├── performance-engine/
│   │   ├── telemetry/
│   │   └── benchmarking/
│   └── optimizer-ui/
│       ├── tray/
│       ├── windows/
│       ├── profiles/
│       └── settings/
├── assets/
├── installer/
├── tests/
│   ├── integration/
│   ├── recovery/
│   ├── network/
│   └── performance/
└── docs/
```

This is a logical starting point, not a requirement to create empty directories for every module on day one. Split crates when responsibilities and dependency boundaries are understood.

## 12. Development workflow

### 12.1 Before implementation

- Read the relevant product, UI, architecture, and safety documentation.
- Resolve any product ambiguity that blocks the task.
- Write acceptance criteria and identify failure/rollback cases.
- Identify whether the feature requires administrator/service privileges.
- Identify observable telemetry and how success will be measured.

### 12.2 During implementation

- Work in small vertical slices.
- Keep privileged operations inside the service.
- Use typed interfaces and versioned IPC messages.
- Log state transitions and errors without collecting unnecessary personal data.
- Make changes idempotent and reversible.
- Add unit and integration tests alongside the implementation.
- Avoid broad refactors mixed into sensitive system-integration tasks.

### 12.3 Before merging a task

- All acceptance criteria pass.
- Failure paths are tested.
- Restoration is tested, including abrupt process/service termination where relevant.
- Idle and active overhead are measured.
- Security and privilege implications are reviewed.
- Documentation and decision records are updated.
- The task is demonstrated on a clean test machine or VM when feasible.

### 12.4 Definition of Done

A feature is Done only when it is implemented, reviewed, tested, measured where relevant, documented, safe to disable, and has a known recovery path. “Works on the developer's machine” is not sufficient for system-level operations.

## 13. Development milestones

1. **M1 — Foundation:** Rust workspace, config, logging, UI shell, tray behaviour, Windows Service, secure IPC, session state.
2. **M2 — Game/process detection:** ETW process lifecycle, process identity, game configuration, foreground context.
3. **M3 — Safe resource management:** recovery journal, process QoS/priority, conservative background-app policies, power scheme save/restore.
4. **M4 — Network engine:** WFP provider/sublayer, dynamic session, Blocklist Mode, diagnostics, exception handling; strict mode only after separate safety gate.
5. **M5 — Hardware and telemetry:** CPU/GPU/RAM monitoring, sensor capability handling, optional GPU preference/vendor telemetry evaluation.
6. **M6 — UI integration:** category controls, settings persistence, live service status, user-facing explanations.
7. **M7 — Stabilisation and release:** performance benchmarks, compatibility/anti-cheat tests, crash recovery, installer, signing, documentation, release candidate.

The detailed task identifiers and acceptance criteria live in [`TASK_BACKLOG.md`](TASK_BACKLOG.md).

## 14. Open decisions

See [`docs/DECISIONS.md`](docs/DECISIONS.md). The most important unresolved items are Windows minimum version, final visuals, game auto-activation policy, startup presentation, exact user-selectable module granularity, and scope of strict network allowlisting in v1.

## 15. Technical references

These references support the architecture direction. Always recheck API contracts and supported OS versions when implementation begins.

- [Windows Filtering Platform overview](https://learn.microsoft.com/en-us/windows/win32/fwp/about-windows-filtering-platform)
- [WFP best practices](https://learn.microsoft.com/en-us/windows/win32/fwp/best-practices)
- [WFP Application Layer Enforcement (ALE)](https://learn.microsoft.com/en-us/windows/win32/fwp/application-layer-enforcement--ale-)
- [SetProcessInformation](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-setprocessinformation)
- [Windows Quality of Service](https://learn.microsoft.com/en-us/windows/win32/procthread/quality-of-service)
- [Multimedia Class Scheduler Service](https://learn.microsoft.com/en-us/windows/win32/procthread/multimedia-class-scheduler-service)
- [Configure Windows startup applications](https://support.microsoft.com/en-us/windows/experience/startup-boot/configure-startup-applications-in-windows)
- [Rust 2024 Edition Guide](https://doc.rust-lang.org/edition-guide/rust-2024/)
- [PresentMon project](https://github.com/GameTechDev/PresentMon)
