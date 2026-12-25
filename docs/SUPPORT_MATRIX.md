# Support Matrix

**Status:** Decided for v1 (ADR-012, GO-001)
**Last updated:** 25 December 2026

## Supported platform

| Item | v1 support |
|---|---|
| Operating system | Windows 11, version 24H2 or later (build 26100+). This includes 25H2 (build 26200), which shares the 24H2 platform. |
| Architecture | x64 only |
| Editions | Home, Pro, Enterprise, Education |
| Not supported in v1 | Windows 10, Windows 11 before 24H2, ARM64, Windows Server |

The UI/tray host starts on older builds, but nothing is tested there. The service refuses to start a session on a build below 26100 and gives that as the reason (updated 25 December 2026). This has not been run on an older build. It checks the build number only, so it does not refuse ARM64, or a Windows Server of build 26100 or later.

## Where it is tested

| Environment | OS / build | Used for |
|---|---|---|
| Development machine | Windows 11 Home 25H2, build 26200, x64 | Day-to-day builds; manual UI, tray and service tests |
| CI (`.github/workflows/ci.yml`) | GitHub `windows-2025` runner (Windows Server 2025, build 26100 platform) | Format, lint, unit tests, release build. No interactive desktop, so no UI or tray tests. |

The CI runner is Windows Server, which is not a supported edition. It matches the supported build platform (26100), so it is suitable for compiling and running unit tests. Anything that touches the desktop, the service or system state is tested on a Windows 11 client machine or VM.

## Hardware coverage still needed

Before release, TESTING_RELEASE.md §2 requires at least:

- One desktop and one laptop, including a laptop on battery.
- An integrated-GPU-only system and a hybrid integrated/discrete system.
- Wi-Fi and Ethernet, with IPv4 and IPv6.
- Windows Defender Firewall alone, and at least one third-party firewall or security suite.

Record each test machine here once it exists, with CPU, GPU, RAM, OS build and driver versions.

Note of 25 December 2026: the results below come from one machine, the development laptop (HP Victus 15, Ryzen 5 7535HS with integrated graphics, RTX 2050, Windows 11 build 26200). Windows Defender Firewall has one engine test. No third-party firewall has been tested.

## Network and sensor capabilities (25 December 2026)

- **Supported:** built, and shown on the development PC, live or by a test.
- **Untested:** built, or expected to work, and not shown.
- **Unsupported:** this version does not do it.

"Live" means a run of the installed product on the development PC. Unless a row says otherwise, it was the build of commit dcfac37 (protocol 10) on 25 December with Fortnite running. "Engine test" means the elevated tests of 13 December 2026.

### Network

| Capability | State | Evidence and limits |
|---|---|---|
| Block a program file's outbound TCP to another host over IPv4 | Supported | Engine test against 192.0.2.1. Live in the lobby, with a copy of `curl.exe` as the test program |
| Block outbound IPv6 to another host | Untested | Every blocked file gets an IPv6 rule; so far IPv6 was shown on loopback only, by port. A test against 2001:db8::1 is written and skips where there is no IPv6 route. It has not been run with administrator rights |
| Block outbound UDP | Untested | A test over IPv4 against 192.0.2.1 is written. UDP over IPv6 is asserted inside the IPv6 test, which skips where there is no IPv6 route. Neither has been run with administrator rights |
| Block ICMP | Untested | No test |
| Cut a TCP connection to another host that is already open | Untested | Shown on loopback only, by an engine test whose rule, unlike the product's, does not spare loopback. How fast is not recorded |
| Leave a program's loopback connections alone | Supported | Engine test |
| Keep DNS working | Supported | Live: DNS answered during the block |
| Keep the game online | Supported in the lobby | Live with Fortnite. Untested during a match |
| Keep chosen programs online | Supported | Live: a kept control program loaded a page |
| Block a program started during the session | Supported | Checked every 2 s; the one live timing was 3.5 s. A session that cannot follow processes does not block later programs |
| Cut app updaters by file name | Supported, with a stand-in | Live with a copy of `curl.exe` named `updater.exe`. No vendor's own updater was shown to be refused a connection. An updater that is not a service is blocked only when seen, every 2 s (3.5 s measured for a new program), so it has a short window |
| Stop Edge and Microsoft 365 updates that Delivery Optimization downloads | Unsupported | No rule names that Windows service, so the update hold does not promise it. From the repo's research, not observed |
| Block a program started through a junction | Untested | Not run (ADR-030) |
| Block a program on a network share | Untested | Not run (ADR-030) |
| Block a program file that is replaced or updated while its rule is active | Untested | Not run (ADR-030) |
| Pause Windows Update for the session | Supported | Live 13 and 25 December: paused, and the earlier values put back at Stop |
| Restore network during a session | Supported | Live, through the service command. No click on the button is recorded |
| Remove every rule at Stop and when the service dies | Supported | Stop: live with the update hold's rules only (13 and 19 December); with a full block, unit tests with fake rules only. Service killed: live on 25 December with the service of 19 December, updater rules only and no game, and an engine crash test. Neither was run live with the full block |
| Restore after a Windows shutdown or restart during a session | Untested | Not run |
| Leave Windows Defender Firewall's blocks in force | Supported | Engine test: a firewall block stayed, with our rules added and removed |
| Work beside third-party firewalls and VPNs | Untested | NetLimiter and Windscribe services were running live and the block still refused the test program. That is not a conflict test |
| Notice that Windows dropped the rules during a session | Untested | Checked every 30 s, only in a session that can follow programs. Unit tested with fake rules, except the timer and the real query of Windows; no real engine restart has been tried |
| Packaged (Store) apps | Untested | Matched by program file only |
| WSL and virtual machines | Untested | |
| Other signed-in users | Untested | A rule applies to every user who runs that file |
| Inbound connections and listening programs | Unsupported | Only outbound connects are filtered |
| Detect or report firewall conflicts | Unsupported | |
| Hold Store app updates | Unsupported | They download through shared Windows services |
| Cap Windows Update and Delivery Optimization bandwidth | Unsupported | Accepted on 9 December (D5), not built |
| Strict default-deny (allowlist step 2) | Unsupported | Not built |
| Turn off the Nagle delay | Unsupported | No-go on the reviewer's recommendation, not yet confirmed by the owner. The switch is removed in the source, not yet seen on screen |
| Change Wi-Fi adapter power saving | Unsupported | Conditional go, not yet confirmed by the owner, and not wired. The switch is locked as "Not available in this version" in the source, not yet seen on screen |

### Sensors

The app reads these as the signed-in user and installs no driver.

| Figure | Source | State | When there is no value | Evidence and limits |
|---|---|---|---|---|
| CPU usage | `GetSystemTimes` | Supported | "Measuring…" until the second sample, or "Could not read" | Live: roughly consistent at two readings during play, not read at the same instant |
| CPU tile temperature, labelled "CPU temp" | Thermal zone counter `_TZ.THRM` | Supported on this PC as a thermal zone reading. Not proven to be the CPU | "No sensor" or "Could not read" | Live: 89 and 87 °C, matching the counter. `_TZ.TZ01` stayed at 20.1 °C and is not the CPU. The load step test and the OMEN comparison are open |
| The same on a PC that has thermal zones but no `THRM` | Same | Untested | "No sensor" | Unit tested, and a live read of a zone name that does not exist passed when run by hand. Not tried on such a PC |
| GPU usage | "GPU Engine" counters, for the adapter with the most dedicated memory | Supported | "Measuring…", "Could not read", "No GPU found" or "GPU unavailable" | Live: 48% and 28%, close to the dedicated GPU's busiest 3D engine (49.8% and 26.4%) while the integrated GPU read 40.4% at the second |
| GPU temperature | The graphics kernel's adapter data | Supported | "Idle" while the GPU is idle, "No sensor" or "Could not read" | Live: 68 and 66 °C against `nvidia-smi` 69 and 66. Whether the laptop GPU still sleeps is not checked |
| GPU temperature when the usage counter fails, and an adapter that gets a new id | Same | Untested | | With the counter failed, the temperature is asked at each sample, so a sleeping GPU may be woken while the window is open. The failed counter and the check for a new id are unit tested; neither was tried live |
| RAM used and total | `GlobalMemoryStatusEx` | Supported | "Could not read" | Live: 14.8 GB (97%), being 14.77 of 15.21 GB, and 13.6 GB (89%) |
| No sampling while the window is minimised | App timer | Untested | | Built. No test, and not tried on screen |
| RAM module temperature | None | Unsupported | | Needs a kernel driver (ADR-040) |
| CPU's own sensor, CPU power, vendor GPU libraries | None | Unsupported | | ADR-040 |

Integrated-only systems, desktops and other CPU or GPU makers are untested.
