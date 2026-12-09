# **Game Optimizer — Protected Windows Processes & Services Whitelist**

# **Overview & Architecture Rule**

Building around a protected whitelist rather than a blacklist prevents Blue Screens of Death (BSOD), forced user sign-offs, and dropped network, audio, or display connectivity. Protection rules are separated into two distinct operational layers: Processes (.exe) and Windows Services (ServiceName).Important Rule — Never Terminate svchost.exe Directly: Dozens of separate Windows services share svchost.exe host processes. Killing a `svchost.exe` instance by process name crashes unrelated critical subsystems simultaneously. Always manage services through the Windows Service Control Manager (OpenSCManager / ControlService) using exact ServiceName identifiers, and treat `svchost.exe` as strictly untouchable in the process scanner.

# **1\. Core Windows Processes Whitelist (.exe)**

Never terminate, suspend, or throttle these executables. Terminating `csrss.exe`, `wininit.exe`, `lsass.exe`, or `services.exe` causes an immediate kernel bugcheck (BSOD).

| Executable | Subsystem Role | Impact if Ended or Throttled |
| :---- | :---- | :---- |
| `System` / `Registry` | Windows kernel & hive manager (PID 4\) | Instant BSOD |
| `smss.exe` | Session Manager Subsystem | Instant BSOD |
| `csrss.exe` | Client/Server Runtime (Win32 console & threads) | Instant BSOD |
| `wininit.exe` | Windows Initialization Process | Instant BSOD |
| `services.exe` | Service Control Manager (SCM) | Instant BSOD |
| `lsass.exe` / `lsaiso.exe` | Local Security Authority & Credential Guard | Forced reboot / authentication failure |
| `winlogon.exe` / `logonui.exe` | User session logon & lock screen | Immediate session sign-out |
| `svchost.exe` | Shared host for DLL-based Windows services | Drops networking, audio, RPC, or desktop UI |
| `dwm.exe` | Desktop Window Manager (GPU compositor) | Screen freezes, black screen, or game crash |
| `fontdrvhost.exe` | User-mode Font Driver Host | Text rendering corruption or session crash |
| `explorer.exe` | Windows Shell, taskbar, & file explorer | Taskbar and desktop disappear |
| `sihost.exe` | Shell Infrastructure Host (Start menu & action center) | Breaks Windows shell UI responsiveness |
| `RuntimeBroker.exe` | UWP / Windows permission & app broker | Stalls Store/Xbox apps and system dialogs |
| `ctfmon.exe` | Text Services Framework (keyboard & input language) | Breaks keyboard input in games and search |
| `audiodg.exe` | Windows Audio Device Graph Isolation (DSP/effects) | Audio crackles, cuts out, or stops completely |
| `conhost.exe` | Console Window Host | Breaks command-line tools and anti-cheat helpers |
| `WmiPrvSE.exe` | WMI Provider Host | Breaks hardware telemetry & game detection |
| `taskhostw.exe` | Host process for scheduled Windows tasks | Breaks background system maintenance triggers |
| `SecurityHealthService.exe` | Windows Security / Defender core UI & health | Triggers security alerts and protection gaps |
| `MsMpEng.exe` | Microsoft Defender Antivirus engine | Protected process; attempting to kill fails or degrades I/O |
| `Taskmgr.exe` | Windows Task Manager | Prevents user recovery if a game hangs |

# **2\. Critical Windows Services Whitelist (ServiceName)**

When pausing services during a game session, query the service's short **ServiceName** (not its display name) and skip everything listed below.

## **A. Kernel, RPC, & System Infrastructure**

Stopping these breaks inter-process communication, device initialization, and Windows app launching:

* `RpcSs` — Remote Procedure Call (core backbone for Windows APIs and COM)  
* `RpcEptMapper` — RPC Endpoint Mapper (required by `RpcSs`)  
* `DcomLaunch` — DCOM Server Process Launcher (required by `RpcSs` and device drivers)  
* `LSM` — Local Session Manager (manages active desktop user sessions)  
* `PlugPlay` — Plug and Play (detects USB controllers, headsets, mice, and GPUs)  
* `Power` — Power Management Service (controls CPU P-states and power schemes)  
* `BrokerInfrastructure` — Background Tasks Infrastructure Service  
* `SystemEventsBroker` — Coordinates system-wide power and hardware events  
* `CoreMessagingRegistrar` — CoreMessaging (manages IPC between UI components)  
* `StateRepository` — State Repository Service (required for modern Windows app state)  
* `Appinfo` — Application Information (handles UAC administrator elevation prompts)  
* `UserManager` — User Manager (maintains active user profile state)  
* `ProfSvc` — User Profile Service (loads and unloads user registry hives)  
* `EventLog` — Windows Event Log (required by system diagnostics and anti-cheat checks)  
* `Schedule` — Task Scheduler (required by core OS subsystems)

## **B. Networking, DNS, & Firewall (Required for Online & Launcher Auth)**

Stopping these disconnects Ethernet/Wi-Fi, breaks DNS resolution, or crashes your WFP network filter:

* `BFE` — Base Filtering Engine (your Windows Filtering Platform rules depend on this)  
* `mpssvc` — Windows Defender Firewall (depends on `BFE` and `nsi`)  
* `nsi` — Network Store Interface Service (routes network state notifications)  
* `Dhcp` — DHCP Client (maintains your local IP lease)  
* `Dnscache` — DNS Client (resolves game servers and launcher domains)  
* `NlaSvc` — Network Location Awareness (tracks active internet connectivity)  
* `netprofm` — Network List Service (identifies Private/Public network profiles)  
* `Netman` — Network Connections (manages network adapters)  
* `Wcmsvc` — Windows Connection Manager (manages Ethernet/Wi-Fi switching)  
* `WlanSvc` — WLAN AutoConfig (required for Wi-Fi connections; skip only if strictly wired)  
* `dot3svc` — Wired AutoConfig (handles wired Ethernet 802.1X authentication)

## **C. Audio, Graphics, & Input Peripherals**

Stopping these mutes game audio, disables controllers, or breaks high-FPS thread scheduling:

* `Audiosrv` — Windows Audio (manages all game sound output and voice chat)  
* `AudioEndpointBuilder` — Windows Audio Endpoint Builder (detects headphones/speakers)  
* `MMCSS` — Multimedia Class Scheduler Service (boosts thread priority for audio and gaming)  
* `DispBrokerDesktopSvc` — Display Policy Service (manages multi-monitor and refresh rate configs)  
* `hidserv` — Human Interface Device Service (required for gaming mouse buttons, keyboards, and controllers)  
* `DeviceAssociationService` — Device Association Service (pairs controllers and peripherals)  
* `camsvc` — Capability Access Manager Service (controls microphone permissions for in-game voice chat)

## **D. Security, Credentials, & Storage**

Stopping these locks out saved launcher logins, breaks SSL/TLS handshakes, or interrupts drive encryption:

* `SamSs` — Security Accounts Manager  
* `VaultSvc` — Credential Manager (stores Steam/Epic/Xbox login tokens)  
* `KeyIso` — CNG Key Isolation (handles cryptographic keys for TLS/HTTPS connections)  
* `CryptSvc` — Cryptographic Services (verifies driver and game executable signatures)  
* `WinDefend` — Microsoft Defender Antivirus Service  
* `SecurityHealthService` — Windows Security Service  
* `BDESVC` — BitLocker Drive Encryption Service (if using encrypted game drives)

## **E. GPU Drivers, Game Launchers, & Anti-Cheat Services**

Always whitelist GPU vendor services and kernel anti-cheat services so games do not fail launch integrity checks:

* **GPU Services:** `NVDisplay.ContainerLocalSystem` (NVIDIA), `AMD External Events Utility` (AMD), `igfxCUIService2.0.0.0` / `IntelGraphicsSoftware` (Intel)  
* **Anti-Cheat & Runtimes:** `EasyAntiCheat`, `EasyAntiCheat_EOS`, `BEService` (BattlEye), `vgc` / `vgk` (Riot Vanguard), `Steam Client Service`, `EpicOnlineServices`

# **3\. Drop-In Rust Whitelist Module (`src/whitelist.rs`)**

```
/// Core Windows and hardware executables that must NEVER be killed, suspended, or throttled.
pub const PROTECTED_PROCESSES: &[&str] = &[
    // Kernel & Session Core
    "system",
    "registry",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "winlogon.exe",
    "logonui.exe",
    "svchost.exe",
    // Desktop, Graphics & Audio
    "dwm.exe",
    "fontdrvhost.exe",
    "explorer.exe",
    "sihost.exe",
    "runtimebroker.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "ctfmon.exe",
    "audiodg.exe",
    "conhost.exe",
    "wmiprvse.exe",
    "taskhostw.exe",
    "taskmgr.exe",
    // Security & Defender
    "securityhealthservice.exe",
    "securityhealthsystray.exe",
    "msmpeng.exe",
    "nissrv.exe",
    // GPU Control & Overlay Daemons
    "nvcontainer.exe",
    "nvdisplay.container.exe",
    "amdrsserv.exe",
    "atieclxx.exe",
    "igfxem.exe",
    // Anti-Cheat Engines
    "easyanticheat.exe",
    "easyanticheat_eos.exe",
    "beservice.exe",
    "vgc.exe",
];

/// Windows SCM ServiceNames that must NEVER be stopped or paused during optimisation.
pub const PROTECTED_SERVICES: &[&str] = &[
    // Core RPC, Session & Hardware
    "RpcSs",
    "RpcEptMapper",
    "DcomLaunch",
    "LSM",
    "PlugPlay",
    "Power",
    "BrokerInfrastructure",
    "SystemEventsBroker",
    "CoreMessagingRegistrar",
    "StateRepository",
    "Appinfo",
    "UserManager",
    "ProfSvc",
    "EventLog",
    "Schedule",
    // Networking & Firewall
    "BFE",
    "mpssvc",
    "nsi",
    "Dhcp",
    "Dnscache",
    "NlaSvc",
    "netprofm",
    "Netman",
    "Wcmsvc",
    "WlanSvc",
    "dot3svc",
    // Audio, Display & Input
    "Audiosrv",
    "AudioEndpointBuilder",
    "MMCSS",
    "DispBrokerDesktopSvc",
    "hidserv",
    "DeviceAssociationService",
    "camsvc",
    // Security & Cryptography
    "SamSs",
    "VaultSvc",
    "KeyIso",
    "CryptSvc",
    "WinDefend",
    "SecurityHealthService",
    "BDESVC",
    // GPU & Anti-Cheat Services
    "NVDisplay.ContainerLocalSystem",
    "AMD External Events Utility",
    "EasyAntiCheat",
    "EasyAntiCheat_EOS",
    "BEService",
    "vgc",
    "vgk",
    "Steam Client Service",
];

pub fn is_process_protected(exe_name: &str, full_path: Option<&str>) -> bool {
    let lower_name = exe_name.to_ascii_lowercase();
    if PROTECTED_PROCESSES.iter().any(|&p| p == lower_name) {
        return true;
    }

    // Automatically protect anything running directly out of System32 or SysWOW64
    if let Some(path) = full_path {
        let lower_path = path.to_ascii_lowercase();
        if lower_path.starts_with(r"c:\windows\system32\")
            || lower_path.starts_with(r"c:\windows\syswow64\")
        {
            return true;
        }
    }

    false
}

pub fn is_service_protected(service_name: &str) -> bool {
    PROTECTED_SERVICES
        .iter()
        .any(|&s| s.eq_ignore_ascii_case(service_name))
}
```

# **4\. Handling Non-Whitelisted Items Safely**

* **Dynamic Game & Launcher Exclusion:** At runtime, merge `PROTECTED_PROCESSES` with your own optimizer executable (`game-optimizer.exe`), the active game `.exe`, any child processes spawned by that game, and the active game launcher (`steam.exe`, `EpicGamesLauncher.exe`, `EADesktop.exe`, etc.) so DRM and cloud saves do not break.  
* **Throttle Instead of Force-Killing Unknown Apps:** For any remaining user-space `.exe` not in the whitelist (e.g., browsers, OneDrive, Discord, updaters), apply **EcoQoS Efficiency Mode** (`SetProcessInformation` with `PROCESS_POWER_THROTTLING_EXECUTION_SPEED`) and `IDLE_PRIORITY_CLASS` rather than `TerminateProcess`. That pins background apps to low-clock efficiency cores while keeping open browser tabs and unsaved documents intact.

