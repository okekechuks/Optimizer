# Testing, Benchmarking, and Release Guide

## 1. Testing strategy

Test at four levels:

1. **Unit tests:** state machines, configuration validation, policy compilation, PID-reuse handling, journal transitions.
2. **Integration tests:** Named Pipes, Windows Service lifecycle, ETW collection, WFP filter lifecycle, power APIs, sensor providers.
3. **Recovery tests:** interrupted apply/restore, UI termination, service crash, reboot, malformed journal, missing target process.
4. **System/performance tests:** game compatibility, network behaviour, frame-time measurements, CPU/memory overhead, battery/thermal behaviour.

Any feature that changes OS state needs a recovery test before it can be considered complete.

## 2. Test environment matrix

At minimum, test the selected Windows support matrix across:

- Desktop and laptop hardware.
- AC and battery power.
- Integrated-only and hybrid integrated/discrete GPU systems.
- IPv4 and IPv6 networking.
- Wi-Fi and Ethernet.
- Windows Defender Firewall and selected third-party firewall/security configurations.
- Standard user and administrator contexts.
- Game with launcher/anti-cheat and a game that runs directly.
- Sensor provider present and unavailable.

The exact matrix depends on GO-001 and should be kept in the repository.

## 3. Essential functional tests

### UI/tray

- X hides the window without ending the UI process.
- Tray Open restores the window.
- Tray Exit follows the approved active-session policy.
- Startup registration can be enabled/disabled and is reflected correctly.
- Theme persists across launches.
- Closing/hiding the UI does not stop the service.

### Session lifecycle

- Start from Idle enters Preparing and then Active or a specific failure state.
- Duplicate Start does not add duplicate changes.
- Stop enters Restoring and completes or reports Attention Required.
- A partial module failure is visible and does not become a false overall success.
- Service restart handles the active/incomplete journal safely.

### Network

- Only product-owned WFP filters are removed.
- Dynamic session cleanup is verified on normal close and crash.
- The network block (a computed list of program files, ADR-031 and ADR-039) does not block the game, its launcher or anti-cheat, or required system networking. (Reworded 25 December 2026: this replaced Blocklist Mode.)
- IPv4 and IPv6 behaviours are tested.
- Emergency restore returns product-managed policy to normal.
- Existing Windows Firewall/third-party rules are not overwritten.

### Process/hardware

- Protected processes are skipped.
- Process identity cannot be confused after PID reuse.
- QoS/priority/power state restores to its original value.
- Battery and thermal context is respected.
- Missing temperature sensors do not break the dashboard.

## 4. Failure injection matrix

| Injected failure | Expected outcome |
|---|---|
| UI is closed with X | Main window hides; tray host and service remain active |
| UI killed from Task Manager | Service retains session ownership and recovery responsibility |
| UI loses IPC connection | UI shows disconnected state; service does not duplicate operations |
| Service crashes during WFP apply | Dynamic WFP objects are cleaned up with the session; next startup checks journal |
| Service crashes after power change | Startup recovery restores the saved prior scheme |
| Journal write fails | Do not apply the corresponding system change |
| WFP transaction fails | No partial filter set is left active |
| ETW event loss | Process snapshot/resynchronisation rebuilds current state |
| Sensor provider unavailable | Metric shows unavailable; other metrics remain operational |
| Game exits unexpectedly | Session policy triggers restoration based on process/session state |
| Windows shutdown | Service attempts orderly stop/restore; journal protects against incomplete shutdown |

## 5. Benchmark protocol

### 5.1 Baseline capture

- Record CPU, GPU, RAM, storage, network adapter, driver, OS build, game version, power mode, and AC/battery state.
- Close/reopen the game consistently between trials.
- Use the same scene, route, replay, or built-in benchmark.
- Capture multiple runs with PresentMon or an equivalent validated capture method.

### 5.2 Optimised capture

- Repeat with exactly the same setup.
- Record which optimisation modules actually applied.
- Record any modules skipped or failed.
- Capture the same metrics and duration.

### 5.3 Compare

Compare:

- Average FPS.
- 1% low and 0.1% low where the sample size supports it.
- Frame-time percentile distribution and variance.
- Stutter/spike counts using a documented threshold.
- CPU/GPU utilisation, temperature, clocks and power where available.
- RAM usage and memory pressure.
- Disk/network traffic.
- Optimiser CPU/memory overhead.

Use repeated trials and report central tendency and variability. Do not publish a percentage gain based on a single run or a result within normal run-to-run variance.

## 6. Release gates

A release candidate must have:

- All core acceptance criteria passing.
- No unresolved critical security or recovery defects.
- Successful upgrade and uninstall tests.
- Verified removal of product-owned WFP objects on uninstall.
- Installer and binaries signed. This gate applies to a public release; the private beta ships unsigned (ADR-047).
- Dependency and licence audit.
- Software bill of materials.
- Privacy/data collection statement.
- Known-issues list and troubleshooting guide.
- Reproducible release build and checksums.

## 7. Installer and update expectations

- Installer installs the UI/tray host and Windows Service.
- Service installation requires appropriate elevation.
- UI startup registration is per user and controlled by the setting.
- Uninstall stops the service, restores active changes where possible, removes product-owned WFP objects, and removes binaries.
- User settings and diagnostics should follow a documented retain/delete policy.
- Updates must not overwrite an active recovery journal or interrupt an active optimisation without a safe transition.
- Installer failure must leave the machine in a recoverable state.

## 8. User-facing release documentation

Provide:

- Installation and uninstall steps.
- Minimum OS/hardware requirements.
- How to use Start/Stop Optimisation.
- How to restore normal networking.
- What each category changes.
- Tray behaviour and full exit instructions.
- Sensor availability limitations.
- Known game/anti-cheat compatibility issues.
- How to export diagnostics safely.
- Privacy and data-handling details.
