# Research: how game boosters limit network use, and which services are safe to stop

**Date:** 9 December 2026
**Status:** Research input for GO-044 and GO-045. Nothing here is a decision. On 9 December 2026 the product owner chose an allowlist instead of the block list recommended in section 6 (ADR-031). The service, Windows Update and Delivery Optimization findings still apply. See docs/REVIEW_NETWORK_ALLOWLIST.md.
**Audience:** the product owner and the engineers who build Blocklist Mode.

## 1. Short answer

- Game boosters mostly end processes and, in some products, stop services. The pages I could read do not show them restricting network use at all.
- The tools that do restrict network use per program are firewalls and bandwidth managers. They use per-application blocks or caps, not service stops.
- Microsoft's own service guidance sorts services into "OK to disable", "No guidance" and "Don't disable". Its "OK to disable" list is written for locked-down device images, not for gaming PCs. None of the sources I read report a blue screen from stopping a service. The documented failures are dependent features breaking and, for a few core services, system instability.
- On this PC most of the "OK to disable" services are already stopped or set to Manual start. The few that run are mostly update and store services.
- Recommendation: Blocklist Mode blocks named background programs with WFP rules (done, GO-040 to GO-043). It does not stop services. Windows Update and Delivery Optimization are limited with Microsoft's own settings, not by stopping their services.

## 2. How the boosters work

What the sources say:

- **Razer Cortex.** Ends "non-essential processes/apps" when a game starts, to free RAM and resources, and restores them when the game exits. That is why Discord, Edge or Game Bar reopen by themselves after a boost. Users keep programs running through a Processes list in the booster. Sources: [Razer Insider reply, Dec 2023](https://insider.razer.com/razer-cortex-39/razer-cortex-keeps-opening-apps-54263), [Razer Insider thread, Feb 2023](https://insider.razer.com/razer-support-45/how-to-make-game-booster-background-program-exceptions-43308).
- **Wise Game Booster.** Described as suspending or shutting down background tasks and services, working through system, processes and services in turn. Source: search summaries of [The Windows Club](https://www.thewindowsclub.com/optimize-gameplay-wise-game-booster) and [SourceForge](https://sourceforge.net/app/wise-game-booster/). The pages themselves returned HTTP 403, so I could not read them.
- **Effect.** One 2026 analysis says boosters gave lower frame rates than baseline in some tests, because the booster used CPU and RAM itself. Gains show mainly on PCs short of RAM. Source: [ExitLag](https://www.exitlag.com/blog/tech-does-game-booster-really-work/), a vendor blog that I could only see through a search summary.
- **Network.** Neither readable Razer page mentions firewall rules, bandwidth limits or routing. I found no source showing that a mainstream booster restricts network use. Treat that as not shown, not as proven absent.

Complaints seen: stopped programs come back on their own, and users cannot easily keep one running. No readable source reports crashes. I did not find booster-specific crash reports, so I cannot say they never happen.

## 3. How network use is actually restricted

| Approach | Used by | Effect | Source |
| --- | --- | --- | --- |
| Per-application block rule in the firewall | GlassWire, SoftPerfect, Windows Defender Firewall by hand | Cuts a program's access completely. Can break multiplayer or a launcher if the wrong program is named. | [GlassWire](https://glasswire.com/blog/?p=1291), [SoftPerfect](https://www.softperfect.com/products/firewall/), [Microsoft Q&A](https://learn.microsoft.com/en-us/answers/questions/2816659/creating-firewall-rules-for-windows-apps) |
| Per-application bandwidth cap | SoftPerfect NetGenius | Slows a program without cutting it off. | [SoftPerfect](https://softperfect.com/products/netgenius) |
| QoS priority for the game | Windows QoS policy, Intel Killer | Raises the game's traffic over bulk downloads. Does not stop anything. | [Intel Killer](https://intel.com/content/www/us/en/support/articles/000059083.html), [usekudu](https://usekudu.com/guides/gaming/prioritize-game-traffic-with-qos-settings-on-windows) |
| Metered connection | Windows setting | Delivery Optimization stops using the connection for peer transfers. It does not block data completely. | [Microsoft](https://support.microsoft.com/en-US/Windows/privacy/windows-update-delivery-optimization-and-privacy) |
| Delivery Optimization limits | Windows settings and policy | Caps background and foreground update downloads. | [Microsoft reference](https://learn.microsoft.com/en-us/windows/deployment/do/waas-delivery-optimization-reference) |

SoftPerfect's firewall being built on WFP comes from a search summary, not from a page I read.

Delivery Optimization settings the Microsoft reference lists, by exact name:

- `DOMaxBackgroundDownloadBandwidth` and `DOMaxForegroundDownloadBandwidth`, in KB/s, from Windows version 2004. Microsoft recommends these over the percentage settings.
- `DOSetHoursToLimitBackgroundDownloadBandwidth` and the foreground equivalent, which take precedence over the percentage settings.
- `DODownloadMode` 0 turns off peer-to-peer and still allows downloads from Microsoft. Mode 99 turns Delivery Optimization's cloud services off. Mode 100 sends downloads through BITS and is deprecated from Windows 11.
- The page describes no setting that limits bandwidth because a game is running. Delivery Optimization only separates interactive downloads from background ones.
- Delivery Optimization also serves Microsoft Store apps, Defender definitions, Microsoft 365 apps, Edge updates and Xbox Game Pass on PC, so one limit covers all of them.

The page that explains how to pause Windows Update by a supported route was not among the pages I read.

## 4. What Microsoft says about stopping services

Source: [Windows IoT Enterprise services guidance](https://learn.microsoft.com/en-us/windows/iot/iot-enterprise/optimize/services), updated 2026-06-25, and the [Windows Server 2016 guidance](https://learn.microsoft.com/en-us/windows-server/security/windows-services/security-guidelines-for-disabling-system-services-in-windows-server). Both are for managed device images, and the first says device makers may reconfigure startup values "to increase the security posture or reduce resource overhead". It is the closest Microsoft source to a client PC, but it is not gaming advice. Part of each page was read by a summarising model, so entries marked as summarised may be inexact.

**Marked "Don't disable", network-related:**

- Base Filtering Engine (`BFE`): stopping it "reduces the security of the system", with unpredictable behaviour in firewall and IPsec software. This product's own rules depend on it.
- DHCP Client (`Dhcp`): no dynamic addresses or DNS updates.
- DNS Client (`Dnscache`): name resolution.
- Network Connections (`Netman`), Remote Procedure Call (`RpcSs`), DCOM Server Process Launcher (`DcomLaunch`), IPsec Policy Agent (`PolicyAgent`), IKE and AuthIP IPsec Keying Modules (`IKEEXT`).
- Delivery Optimization (`DoSvc`) and Data Usage (`DusmSvc`).
- Microsoft Edge Update (`edgeupdate`, `edgeupdatem`): software stops updating.
- Defender, Cryptographic Services (`CryptSvc`), Device Install Service (`DeviceInstall`, "system instability"), Local Session Manager (`LSM`, "system instability"), Plug and Play (`PlugPlay`, "system instability", summarised).

**Marked "OK to disable", network-related or background:**

- Connected User Experiences and Telemetry (`DiagTrack`), Downloaded Maps Manager (`MapsBroker`), Geolocation Service (`lfsvc`), Internet Connection Sharing (`SharedAccess`), IP Helper (`iphlpsvc`), Background Intelligent Transfer Service (`BITS`), BranchCache (`PeerDistSvc`), peer networking services, Network Connection Broker (`NcbService`), Network Location Awareness (`NlaSvc`), Microsoft Store Install Service (`InstallService`), Windows Update (`wuauserv`, summarised, with the caveat that Windows Update stops working).
- Per-user: Connected Devices Platform User Service (`CDPUserSvc`), Sync Host (`OneSyncSvc`, mail and apps that depend on it stop working), Clipboard User Service (`cbdhsvc`).
- Xbox services (`XblAuthManager`, `XblGameSave`, `XboxGipSvc`, `XboxNetApiSvc`) are in a "Should be disabled" group, and the server page recommends disabling the first two.

**Caveats on that list:**

- The two Microsoft pages disagree on a few services, for example Hyper-V guest services and the iSCSI initiator.
- "OK to disable" there means a fixed-purpose device does not need the feature. It does not mean a gaming PC loses nothing. Microsoft Store and Game Pass games depend on Gaming Services, which needs other Windows services, and community pages show Xbox-related services failing in ways that stop games launching. I did not find a page that says which of them. So the Xbox group is not safe to stop on a PC that runs Store or Game Pass games.
- Microsoft's own advice: "We don't recommend applying policies that disable services that aren't by default by Microsoft", and to understand each service's dependencies before changing it.

**How stopping a service goes wrong.**

- Raymond Chen's [2018 post](https://devblogs.microsoft.com/oldnewthing/20181002-00/) describes a customer who turned off Task Scheduler. The Start menu then hung for several minutes and search stopped working. His reply: "a bad idea is a bad idea."
- Stopping a service makes dependent services unable to start. The Microsoft pages say this repeatedly.
- The crash-level warnings are on core services only: `PlugPlay`, `DeviceInstall`, `LSM`, `DcomLaunch`, `RpcSs`, `CryptSvc`, `BFE`. A third-party firewall or security product also needs `BFE` ([Bitdefender](https://www.bitdefender.com/consumer/support/answer/2818/)).
- Anti-cheat services are not Windows services to stop. Their failures come from security software blocking them or from leftover copies from other games ([Epic on BattlEye](https://www.epicgames.com/help/technical-support-c-36624475/c-Trending_0/battleye-launcher-stuck-at-starting-battleye-service-a22151729), [Helldivers 2 wiki on EAC](https://helldivers.wiki.gg/wiki/EAC_Troubleshooting)). A network block that cuts an anti-cheat component would break the game the same way, which is why ADR-021 protects them.

## 5. What this PC looks like

Read with `Get-Service`, no changes made. Windows build 26200.

- Already stopped: `DiagTrack`, `MapsBroker`, the four Xbox services, `NlaSvc`, `Netman`, both Edge update services, `SysMain` (disabled).
- Not present: `PeerDistSvc`, `p2psvc`, `PNRPsvc`.
- Running at the time of the check and network-capable: `BITS`, `wuauserv`, `iphlpsvc` and the Gaming Services pair (Automatic start), and `DoSvc`, `UsoSvc`, `InstallService`, `CDPSvc`, `SharedAccess` and `lfsvc` (Manual start).
- `CDPSvc` has `NcbService` running above it, so stopping it takes that too.
- `Dhcp` and `Dnscache` each have several running dependents, including Wi-Fi.

So the network-capable Windows services running here are mostly update and store services. I did not measure how much traffic any of them made, or whether Windows restarts one after it is stopped, so the saving from stopping them is unknown.

## 6. Recommendations for GO-044 and GO-045

1. **Block programs, not services.** Blocklist Mode adds WFP block rules for named background programs. This is reversible by closing the session (ADR-028), needs no dependency analysis, and does not stop anything. It is the gentler approach and the one the sources rank as most direct for cutting background bandwidth.
2. **Start from the list that already exists.** *(Superseded: ADR-031 chose an allowlist, and ADR-032 removed this list.)* `background::ENTRIES` (ADR-024) names sync clients, updaters and helpers. Use it, filtered by the classifier (ADR-021), as the only source of blockable programs. Add nothing by default that is not on it.
3. **Never block by path:** programs the classifier protects, anything in the Windows folder, `svchost.exe` and other shared hosts (a path rule would cut every service in the host), the game and its listed dependencies, launchers, anti-cheat, and voice and VPN programs the user has named. DNS, DHCP and BFE are Windows services, so a path rule does not reach them, and they must not be stopped.
4. **Windows Update and Delivery Optimization by supported settings.** Do not stop `wuauserv`, `UsoSvc`, `DoSvc` or `BITS`. Microsoft marks `DoSvc` as "Don't disable", and stopping update services leaves the PC unpatched. The supported route is a Delivery Optimization bandwidth cap for the session. It would go through the journal like the power plan (ADR-025): record, set, verify, restore. How to set it needs checking first: Microsoft documents it as Group Policy and MDM settings, and a search result describes the same limit under Settings, Windows Update, Advanced options, Delivery Optimization. This PC runs Windows 11 Home, which has no Group Policy editor, and I did not verify that the policy values are honoured there. This is the natural meaning of the unwired "Pause Windows & app updates" toggle, and I recommend renaming it to say "limit" because a cap does not pause anything. It needs its own ADR and a test that the value comes back.
5. **No service stopping in v1.** Little is gained here (section 5), the failure cases are real (section 4), and OPTIMIZATION_SAFETY §3.1 already ranks service pausing last. If it is ever added, all of these should hold: Microsoft lists the service as "OK to disable", it has no running dependents, it is not a security, update, networking, Xbox or Gaming Services component, the user confirms it, the original start type and run state go in the journal before the change, restore is tested after a killed service, and it is blocked on any PC where the same check would stop a running dependent.
6. **Use QoS for the game only if blocking is not enough.** It raises the game over bulk traffic without stopping anything. That is a separate feature and needs its own review.
7. **Say so in the UI.** Wording should say the product blocks named background programs while a game runs and puts the settings back after. It should not promise lower ping (OPTIMIZATION_SAFETY §2.4).

## 7. Decisions needed from the product owner

- Confirm that v1 Blocklist Mode blocks programs only, with no service stopping.
- Confirm the Delivery Optimization bandwidth cap as the meaning of "Pause Windows & app updates", and the rename to "Limit".
- Decide whether the user may add programs to the block list in v1, or only the fixed list.

## 8. What I could not verify

- Three booster pages returned HTTP 403: The Windows Club, ghacks and ExitLag. What I know of them is from search summaries.
- How Razer Cortex, Wise Game Booster and similar products treat the network is not shown by any page I could read.
- The Microsoft service pages were read in part by a summarising model, and two of them disagree on a few services.
- Whether Delivery Optimization policy values take effect on Windows 11 Home, and which setting path a service can write safely.
- No source gave a tested list of services that are safe to stop on a gaming PC. The lists above are Microsoft's device-image guidance plus my reading of this PC. They have not been tested here.
- Vanguard anti-cheat results were thin. Riot's own support pages were not searched.
