# Review: network allowlist mode (GO-048)

**Date:** 9 December 2026
**Status:** Conditional go for the design (9 December 2026). On that day the product owner accepted every recommendation in section 8. Updated 25 December 2026: Step 1 (GO-044) is built and wired into the service, and is off unless the user turns it on. Step 2 is not built and still needs the tests in section 7. Section 10 gives the state of each item.
**Audience:** the product owner, and the engineers who build GO-044 and GO-045.
**Inputs:** the owner's direction of 9 December 2026; "Game Optimizer — Protected Windows Processes & Services Whitelist.md" (the whitelist file); docs/RESEARCH_NETWORK_BLOCKING.md; a read-only dry run on the development PC; Microsoft's Windows Filtering Platform (WFP) documentation, listed in section 9.

## 1. Short answer

- **What the owner asked.** While a session runs, the game and the programs Windows needs keep network access. Other programs lose it. The owner chose this over a block list, which they judged too complex to maintain.
- **It can be built without listing Windows services.** No rule names a Windows program or a service. Step 2's rules match only programs that run as the signed-in user. Windows services run under their own accounts (SYSTEM, LOCAL SERVICE, NETWORK SERVICE) and do not carry the user's SID, so DNS, DHCP, time sync, the firewall and Windows Update are not expected to match (claim c4, to be confirmed by test T3). Step 1's rules name only program files that no service or other user is using. The rules only have to know about the user's own programs.
- **Two things to know before deciding:**
  1. It does not reduce Windows Update or Delivery Optimization downloads, because they are services. In the dry run, the traffic that competes with a game was all kept: Windows Update, Delivery Optimization and the game launcher. What would have been cut was mainly the user's own programs (the browser, chat, the editor, two coding assistants, Node.js, Git and a download manager), plus Microsoft components outside the Windows folder such as the WebView2 runtime and Widgets (decision D4). The supported way to limit update traffic is a Delivery Optimization cap (research section 6.4).
  2. Voice chat is cut unless it is kept online. Discord is not on any list today. VPN clients the classifier already knows are kept online (section 3).
- **The whitelist file is a good safety list but not an allowlist.** "Protected" means "do not slow this process down". It does not mean "this program needs the internet". Its process list is already covered by the product's classifier (ADR-021), and a test now checks every entry. Its service list is not needed for network rules, for the reason above. Its Rust helper is not adopted (appendix A).
- **Recommendation: two steps.**
  - **Step 1, a computed block list.** At Start, and whenever a program starts during the session, block each program file of the user that is not kept online (section 3). This uses the WFP code that exists and was tested (GO-040 to GO-043). A program the product has not seen yet keeps working, and no rule ever names a Windows program or a service, so Step 1 cannot cut off the whole PC.
  - **Step 2, strict default-deny.** One rule blocks everything of the user, and Permit rules let the kept programs through. It catches programs the product missed. It is opt-in and comes after tests T1 to T10.
- **Gates that still apply.** ADR-011 and ADR-013 still hold: "Game-only internet isolation" stays off by default, is opt-in with a warning, and has a fast restore. No network code is wired into the service until the owner answers section 8. (Note of 25 December 2026: the owner answered on 9 December, and Step 1 is now wired, ADR-039.)

## 2. What the whitelist file contributes

| Part of the file | Finding | What was done |
| --- | --- | --- |
| Process list (section 1 and `PROTECTED_PROCESSES`) | Every entry is already protected by the classifier, by name, folder or Windows folder, in a critical category that has no override. The classifier also covers what the file misses, such as Defender's platform folder, packaged Xbox components and the kernel pseudo-processes. | Test `the_owners_protected_list_is_covered` checks every entry at its real path. The ACE anti-cheat folder, a gap found by the service check, was added. HP OMEN utilities, found by the dry run, were added and then removed at the owner's direction: OMEN Gaming Hub is the optimiser this product replaces. |
| Service list (section 2 and `PROTECTED_SERVICES`) | Not used by network rules (section 1). No feature stops services (research section 6.5). About ten descriptions are wrong, two entries are drivers rather than services, and more than fifty relevant services are missing. | Corrected and extended in appendix B, kept as the reference for any future service feature. No code. |
| Rust helper (`is_process_protected`, `is_service_protected`) | Fails open when the path is unknown. Hardcodes `C:\Windows`, misses device-path forms, matches names in any folder, misses per-user services. | Not adopted. The classifier does this correctly and fails closed (ADR-021). |
| "Throttle unknown apps with EcoQoS and Idle priority" (section 4) | A blanket throttle of every program outside the list. OPTIMIZATION_SAFETY §3.2 forbids that ("no blanket EcoQoS application to all non-game processes"), and Idle priority with EcoQoS can starve a program. | Not adopted at first. The owner then chose the blanket throttle, with EcoQoS and Below Normal only, never Idle (ADR-032). |

## 3. Which programs keep network access

A WFP rule names a program **file**, not a process. One file often runs as several processes: a browser runs a separate network process, and a chat app a separate audio process. So the decision is made per file. A file keeps network access if any of its processes does.

**Kept online:**

- Everything that does not run as the signed-in user: services, other users, the kernel. Step 2 does this by matching the user. Step 1 does it by never blocking a file that any service-account or other-session process uses.
- Programs in the Windows folder that run as the user: the shell, search, per-user service hosts (`svchost.exe`) and system tools. This also keeps Windows' own `curl.exe`, `ssh.exe` and PowerShell online, while Git's copies of the same tools are blocked. The rule is simple, but that difference will surprise some users.
- Every critical category of the classifier: security, audio, display, input, networking and VPN software, storage, drivers and vendor utilities, anti-cheat, and Game Optimizer.
- The game list: games, their listed dependencies, and programs a running game started. Also known launchers.
- VPN clients the classifier knows (its critical Networking category).
- The user's keep-online list: voice chat, VPN clients the classifier does not know, and anything else the user adds (GO-045, decisions D2 and D6).

**Blocked:** every other program file of the user, including the program in the foreground and programs playing sound (decision D3). The foreground and audio protections of ADR-021 exist to stop slowing down what the user is using. They do not carry over to network access.

**Not known:** a process the classifier marks `Unverified` keeps network access. Blocking on missing facts would turn a read failure into a network outage.

## 4. How it works

### Step 1: computed block list

- At Start the service lists the user's processes and works out the file decisions above. It adds one Block filter per IP version for each blocked file, all in one transaction (ADR-029), and reads them back.
- When a new process starts (the ETW feed of ADR-016), the service decides its file and adds a Block if needed. The first connection a new program makes can get out before the rule lands. Adding a rule makes Windows re-check existing outbound connections at their next packet (claim c5), so such a connection should be cut then. Test T4 has to confirm this on this build.
- Stop, shutdown, recovery and a crash all close the dynamic session, which removes every rule (ADR-028).
- No new WFP feature is needed. Scoping each Block to the user as well (below) needs test T2 first. Until then a Block of a file also applies to other signed-in users who run that file.

### Step 2: strict default-deny

All filters are in the product's existing dynamic session and sublayer, at outbound connect for IPv4 and IPv6, with **explicit weights**:

| Weight tier | Filters |
| --- | --- |
| 9 | Permit loopback and local network addresses for everyone. Permit each kept program file, and packaged apps by package ID. |
| 3 | One Block per IP version whose only condition is the user: `FWPM_CONDITION_ALE_USER_ID` against a security descriptor that grants match access (`FWP_ACTRL_MATCH_FILTER`, SDDL `CC`) to the user's own SID, plus the two app-package SIDs (claim c6). |

- **Why this is safe for Windows.** Inside one sublayer, the highest-weight matching filter decides (claim c1), so a Permit at tier 9 lets a kept program through the tier-3 Block. Across sublayers a hard Block, which includes every plain filter Block such as Windows Firewall's, always beats our Permit, because our Permits are soft (no `CLEAR_ACTION_RIGHT`). So a Permit of ours can never undo a Windows Firewall block (claim c2). Service traffic does not carry the user's SID and does not match the Block (claim c4, to be proven by T3).
- **Never a group SID.** Everyone, Authenticated Users and Administrators also appear in service tokens. The SID is read from the token of the UI that asked for the session.
- **One transaction.** Permits and the Block are added together and replaced together, so there is never a Block without its Permits.
- **After commit,** a probe from the service side checks that service traffic still gets out. If it does not, the session is closed at once.
- **Dead-man.** If the UI stops reporting for longer than a set time, the service closes the network session.

### Wrapper changes needed (Step 2, some for Step 1)

1. An explicit weight on every filter (`FilterSpec`). Today Windows picks the weight from the conditions, and the order of a Permit against a Block is then undocumented (claim c8).
2. `Condition::User(sid)`: an ALE user-ID condition with a self-relative security descriptor. It refuses group and service SIDs.
3. A new rule: a Block must name a program or a user. The rule that every filter needs a condition (ADR-027) stays.
4. Loopback, address range and protocol conditions, and packaged-app IDs.
5. Fix the `FilterSpec` comment. Windows ORs consecutive conditions on the same field, so "all conditions must match" is wrong for two `App` or two `RemotePort` conditions (claim c8).
6. Add and delete in one transaction, to replace a policy atomically.
7. A periodic check. If the Base Filtering Engine restarted, the rules are gone. The session then moves to Attention Required and is not re-applied (restore never guesses).
8. Optional: list the connections the product blocked from WFP's drop events, so the UI can offer "keep this online".

## 5. What it does not do

- **Service traffic.** Windows Update, Delivery Optimization, Store downloads and anti-cheat services all keep going.
- **Inbound connections and listening programs.** Only outbound connects are filtered.
- **Kernel connections.** Shares on other computers (SMB) and other kernel traffic are probably not the user's (unverified), so they keep working.
- **Established connections.** They are cut at their next packet, not at once. A test must measure this on this Windows build (T4).
- **WSL and virtual machines.** Their traffic probably does not show as a user program (unverified).
- **Other signed-in users.** Step 2 restricts only the user who started the session. Step 1 blocks a file for every user who runs it until its Blocks are scoped to the user (test T2).

## 6. Risks

| Risk | Severity | Safeguard |
| --- | --- | --- |
| The Block matches service traffic (a group SID, a bug), and the PC goes offline. | High | Group and service SIDs are refused. Tests T2 and T3. Probe after commit with automatic rollback. Dynamic session, so killing the service removes everything. |
| The list is too tight: a game helper, launcher update, sign-in broker or anti-cheat launcher is blocked. The game fails while Windows looks online. | High | Opt-in. A list before Start of the programs that will lose access. Refuse to start if the game, launcher or anti-cheat rules could not be resolved. One-click "keep online". |
| The user's own tools are cut, including a remote helper or the tools to repair the PC. | High | The warning names them. Emergency stop always visible. Meant for a gaming session, not left on. |
| Packaged apps are not matched by a user-only rule, or are cut without a package Permit. | Medium | App-package SIDs in the rule and package Permits. Test T6. No claim about packaged apps until T6 passes. |
| The Base Filtering Engine restarts or the service crashes, and isolation silently ends while the UI says Active. | Medium | Periodic check. Attention Required. No automatic re-apply. |
| A third-party firewall or VPN kill switch interacts with the rules. | Medium | GO-047. Soft Permits only. VPN clients the classifier knows are kept online. Any other VPN program is kept online only if the user names it (OPTIMIZATION_SAFETY §2.2). |
| Program paths change during the session (launcher self-update, versioned folders). | Medium | Paths are resolved before the transaction. Missing optional files are reported and dropped. Missing required files refuse the start. |
| The owner expects update traffic to drop. | Medium | Say exactly what was restricted, from the service's report (ADR-011). Keep the Delivery Optimization cap as its own setting. |

## 7. Tests before Step 2 ships

Tests T1 to T8 use filters that name a temporary copy of the test program and a loopback address and port, so none of them can cut off the PC's real internet access, including a coding session running on it. T9 is scoped to a throwaway local account and T10 applies full default-deny, so both run only in a disposable VM or Windows Sandbox.

| Test | What it proves | Where |
| --- | --- | --- |
| T1 | Weight order: a tier-9 Permit beats a tier-3 Block in one sublayer, in both orders of adding. | This PC, elevated |
| T2 | User matching: a rule for the test process's own SID matches, one for SYSTEM or another SID does not, a group SID is refused. | This PC, elevated |
| T3 | A process with a SYSTEM token is not matched. Settles whether impersonation changes the identity. | This PC, elevated, no service is created or changed |
| T4 | UDP, ICMP, and how fast an established connection is cut when rules change. | This PC, elevated |
| T5 | Dual-stack sockets: which layer sees IPv4 traffic of an IPv6 socket. | This PC, elevated |
| T6 | Packaged-app (AppContainer) processes are matched with the app-package SIDs. | This PC, elevated |
| T7 | A Block in another sublayer beats our Permit. | This PC, elevated, test sublayer only |
| T8 | Kill the holder: rules gone, and the dead-man closes the session. | This PC, elevated |
| T9 | Full default-deny scoped to a throwaway local account, with the service probe. | Disposable VM or Windows Sandbox |
| T10 | Full default-deny for a real user session, with emergency stop. | Disposable VM only |

Step 1 needs tests of its own when it is built: the service applies, re-checks and removes per-program Blocks for real background programs, and recovery after a killed service leaves nothing.

## 8. Decisions needed from the product owner

**Answered 9 December 2026: every recommendation below was accepted** (recorded in ADR-031). For D5 the toggle becomes "Limit Windows & app updates".

- **D1.** Build Step 1 (computed block list) first, and Step 2 (strict default-deny) later as opt-in? Recommended: yes.
- **D2.** Should voice chat (Discord, TeamSpeak, Mumble) be kept online by default, or only when the user adds it? Recommended: by default.
- **D3.** Should the program in the foreground and programs playing sound be blocked like any other? Your rule says yes. Recommended: yes, and list them before Start with a one-click "keep online".
- **D4.** Should Microsoft programs outside the Windows folder be kept online? These are the WebView2 runtime that many apps embed, Widgets and Store apps. Recommended: keep WebView2 online, block Widgets.
- **D5.** Accept that update traffic is not reduced, and limit it with the Delivery Optimization cap through the "Pause Windows & app updates" toggle, renamed "Limit"? This repeats research section 7.
- **D6.** May users add their own programs to the keep-online list in v1? Recommended: yes. OPTIMIZATION_SAFETY §2.2 expects voice and VPN programs the user names.
- **D7.** Confirm that no service is stopped in v1. The whitelist file assumes services are paused during a session. Recommended: none stopped (research section 6.5). Appendix B keeps the corrected list if that changes.

## 9. What was verified

The design rests on eight claims about WFP. Two independent reviewers checked each against Microsoft's documentation: one looked for confirming text, the other for counterexamples.

| Claim | Result |
| --- | --- |
| c1. In one sublayer the highest-weight matching filter decides, and equal weights have no documented order. | Confirmed by both |
| c2. Across sublayers a hard Block beats a soft Permit. Our Permits are soft, so they cannot undo a Windows Firewall block. | Confirmed by both. A callout can also make a hard permit, which this product does not use. |
| c3. The user condition is a security descriptor matched by an access check for `FWP_ACTRL_MATCH_FILTER`. A grant makes the condition true; it does not permit traffic. | Confirmed by both |
| c4. Service connections do not carry the user's SID, so the Block does not match them. | Unclear. True for the process token. Not documented for a service thread that impersonates the user, or for kernel SMB connections. Per-user services and services that log on as the user do carry the SID and are matched. Test T3 decides. |
| c5. Outbound connect covers TCP, the first UDP packet to each remote address and the first ICMP message. Changing rules re-checks existing connections at their next packet. | Confirmed by both. Not yet measured on this build (T4). |
| c6. Packaged-app processes need both the user part and the package part of the descriptor to match. | Documented model confirmed. That WFP applies it the same way is not documented (T6). |
| c7. Dynamic filters disappear when the session ends, including a crash, and when the Base Filtering Engine stops. Nothing re-adds them. | One reviewer confirmed it. The other refuted it as written, because persistent and boot-time filters survive a crash or an engine restart. Narrowed to dynamic and static filters, which are the only kind this product uses, both agree. That the PC is then fail-open is an inference that Microsoft does not document. |
| c8. Weights: empty means automatic and undocumented; a value 0 to 15 picks a tier. Consecutive conditions on the same field are ORed. A folder prefix cannot match a program path. | Confirmed by both |

Main sources (Microsoft Learn): [Filter Arbitration](https://learn.microsoft.com/en-us/windows/win32/fwp/filter-arbitration), [Filter Weight Assignment](https://learn.microsoft.com/en-us/windows/win32/fwp/filter-weight-assignment), [Permitting and Blocking Applications and Users](https://learn.microsoft.com/en-us/windows/win32/fwp/permitting-and-blocking-applications-and-users), [ALE Layers](https://learn.microsoft.com/en-us/windows/win32/fwp/ale-layers), [ALE Re-authorization](https://learn.microsoft.com/en-us/windows/win32/fwp/ale-re-authorization), [Object Management](https://learn.microsoft.com/en-us/windows/win32/fwp/object-management), [FWPM_FILTER0](https://learn.microsoft.com/en-us/windows/win32/api/fwpmtypes/ns-fwpmtypes-fwpm_filter0), [Launch an AppContainer](https://learn.microsoft.com/en-us/windows/win32/secauthz/implementing-an-appcontainer), [Troubleshooting UWP App Connectivity Issues](https://learn.microsoft.com/en-us/windows/security/operating-system-security/network-security/windows-firewall/troubleshooting-uwp-firewall), [Per-user services](https://learn.microsoft.com/en-us/windows/application-management/per-user-services-in-windows).

**The dry run** was read-only and unelevated, on the development PC (Windows 11 build 26200). It joined the connection table with the classifier's verdict per process, and created no rule. Of 26 established internet connections, 7 belonged to programs that would be kept online, and 19 to programs that would be blocked. The kept ones were the game launcher and its overlay, and two Windows services carrying update downloads. The blocked ones were the two coding assistants, chat and the editor. No service was touched.

**Not verified:** anything that needs a rule in WFP (tests T1 to T10); packaged-app matching; WSL traffic; how other firewalls and VPNs interact (GO-047). (This was written on 9 December. Section 10 says what has been shown since.)

## 10. State of each item (25 December 2026)

The live runs named here used the installed build of commit dcfac37, with Fortnite in the lobby (docs/COMPATIBILITY.md). The exceptions are the service kill (ADR-045), which used the service of 19 December with updater rules only and no game, and the runs a row dates 13 or 19 December.

**Update, later on 25 December:** build d6e5b47 (protocol 11) was installed and run live with no game. What a row says after "*Later:*" comes from that build, its source, or the tests added after it. Changes made after d6e5b47 were installed at the end of that day as build 3e32e2e and have not been run live, so "not installed" in a row means not in d6e5b47.

### Decisions (section 8)

| Item | State |
| --- | --- |
| D1 | Step 1 is built and wired (GO-044, ADR-039). Step 2 is not built. |
| D2 | Built: the voice chat names are kept online (ADR-038). Unit tests only; not checked live with a voice call. |
| D3 | Built: the list before Start and one-click keep online. The preview ran live. No live click on Keep online is recorded. *Later:* headless tests show that Start asks for the list first and that nothing can be confirmed before it is there. A greyed-out confirm button could be activated from the keyboard or a screen reader before the list was shown; fixed in source, not installed. With the panel open, Tab can still reach the controls behind it. |
| D4 | Built. The live preview listed Widgets to be blocked. That WebView2 stays online is covered by unit tests. |
| D5 | Not built: there is no Delivery Optimization cap. The toggle is now "Hold Windows & app updates", which pauses Windows Update and cuts app updaters (ADR-041). A cap waits on an elevated probe on Windows 11 Home: it must take effect without a restart, and a reset must give back the exact earlier state. The probe has not run. *Later:* it ran. The background limit took effect without a restart, and a reset gave back the earlier values. Whether it slows a running download or Store updates is not tested. The cap is still not built, which is the owner's choice. |
| D6 | Built (GO-045). |
| D7 | Holds: no service is stopped. |

### Step 1 (sections 3 and 4)

| Design | State |
| --- | --- |
| One Block per IP version for each blocked file | Built. Each file's two filters go in one transaction and are read back. The files are not all in one transaction. |
| Rules leave loopback and the PC's own addresses alone (added after the design) | Built. An engine test showed loopback spared (13 December). |
| Who is kept online | Built. Added since: crash reporters and installers by name (ADR-038), and what a game launcher starts, except through browsers and Wallpaper Engine (ADR-046). |
| A new program is decided when it starts | Built as a check every 2 s. A program started during the live run was blocked after 3.5 s. *Later:* one that ran for 0.3 s was not blocked. In source, not installed, the tick is reset after each pass so that none is skipped (not measured). |
| Stop, crash and recovery remove every rule | Stop: live with the update hold's rules only (13 and 19 December, ADR-041 and ADR-043), and Windows listed no rule after. In the run with the full block, Restore network had removed the rules before Stop; unit tests with fake rules cover Stop there. Killed service: live with the updater rules only (ADR-045). Shutdown or restart during a session: not run. *Later:* with a full block, Stop without Restore network left no rule, and a killed service left none after the kill or after the restart. |
| A process that cannot be read keeps its file online | Built. Live, a short-lived copy that had exited lifted a block for a moment. |
| The fix for that | One unread process lifts a block only if it is unread again on the next update and a fresh list of the processes still has it. Unit tested with fake rules, not run live. *Later:* it is in build d6e5b47; the case has not been tried live. |
| Blocks scoped to the user (test T2) | Not built. A Block applies to every user who runs the file. |

Section 5 still describes what Step 1's rules do not reach, with two changes that came with ADR-041: app updaters are cut by file name even where a service runs them, and Windows Update is paused for the session, so its downloads no longer simply keep going. The pause is not a network rule.

### Wrapper changes (section 4)

| Change | State |
| --- | --- |
| 1. Explicit weights | Not built. Windows assigns the weight. |
| 2. User condition | Not built. |
| 3. A Block must name a program or a user | Not built. Only a filter with no conditions is refused. |
| 4. Loopback, address range, protocol and package conditions | Loopback only, as "not loopback". The rest is not built. |
| 5. The `FilterSpec` comment | Not fixed. |
| 6. Replace a policy in one transaction | Not built. |
| 7. Periodic check | Added 25 December: every 30 s, only in a session that can follow programs. It differs from the design: the session stays Active and reports `NetworkRulesLost` instead of moving to Attention Required. The block is not applied again. Unit tested with fake rules; the 30 s timer and the real query of Windows are not tested and have not run. *Later:* the timer is tested with fake rules at a shorter interval, and an elevated test has Windows list the real rules (it runs on CI). |
| 8. List of blocked connections | Not built. |

### Risks (section 6)

| Risk | State of the safeguard |
| --- | --- |
| The Block matches service traffic | A Step 2 risk. Step 1 has no user condition, and apart from updaters it blocks no file that a service or another Windows session runs. The probe after commit is not built. |
| The list is too tight | Opt-in, the list before Start and keep online are built. Refusing to start when a game's rules cannot be resolved is not built; Step 1 has no required rules. |
| The user's own tools are cut | The list before Start names them. The command behind Restore network ran live; no click on the button is recorded. *Later:* a headless test shows that both buttons send that command. |
| Packaged apps | T6 not run. No claim is made. |
| The service crashes | The rules go with the dynamic session, shown by test and by a live kill. *Later:* also live with the full block. |
| The filtering engine restarts | The 30 s check is built to report that the block ended. It is unit tested with fake rules; a real engine restart has not been tried. |
| A third-party firewall or VPN | Not tested (GO-047), not detected and not reported. NetLimiter and Windscribe services were running live and the block still refused the test program; that is not a conflict test. |
| Program paths change | A new path is decided when its program is seen. Not tested. A file that cannot be blocked is counted as failed and shown. *Later:* a program started through a short 8.3 path is named by its long names, in source only; an elevated test on CI showed that Windows did not apply a rule with the short names, and did apply the long-named one. |
| Update traffic is expected to drop | The report says what was restricted. The cap is not built (D5). |

### Tests (section 7)

| Test | State |
| --- | --- |
| T1 | Not run: the wrapper sets no weights. |
| T2 | Not run: there is no user condition. |
| T3 | Not run. |
| T4 | Partly. A rule added later cut an open TCP connection on loopback (13 December). ICMP has no test, and no figure for how fast is recorded. *Later:* live, a test program that held a connection open could not use it again or reconnect once blocked; whether the block itself ended the connection was not told apart. |
| T4, UDP | A test against 192.0.2.1 was written on 25 December. Not run: it needs administrator rights. *Later:* it ran and failed, because Windows reported the blocked send as a success, and it was removed. Live, over IPv4, a blocked program got no reply from a DNS server on the local network, on a socket opened before the rules and on new ones, while its sends reported success. |
| T5 | Not run. |
| T6 | Not run. |
| T7 | Passed on 13 December with a Windows Firewall rule, not a test sublayer. |
| T8 | Rules gone when the holder dies: passed (the crash test of GO-041, and the installed service killed on 25 December). The dead-man is not built. *Later:* the installed service was also killed with the full block on. |
| T9, T10 | Not run. Step 2 is not built. |
| Step 1's own tests | Applied and removed live (Restore network did the removing). A killed service was tried with the updater rules, not with the full block. *Later:* Stop removed a full block, and a killed service with the full block left no rule. *26 December:* one full Fortnite match, with no lag or disconnects reported. |
| Remote hosts (GO-043) | IPv4 to 192.0.2.1 was refused (13 December). |
| Remote IPv6 (GO-043) | A test against 2001:db8::1 was written on 25 December; it skips where there is no IPv6 route. It also asserts that UDP over IPv6 is refused. Not run: it needs administrator rights. *Later:* it ran as administrator and skipped itself, as this PC has no IPv6 route. The UDP assertion was removed. Remote IPv6 is not shown. |

Of the claims in section 9: c5 is shown for TCP only, its re-check of an open connection only on loopback, and c7 for a crash only, not for a stopped engine. c4 and c6 are not measured. *Later:* c5 is also shown live for UDP over IPv4, on a socket opened before the rules and on new ones. ICMP is not shown.

## Appendix A. Corrections to the whitelist file

- **Descriptions.**
  - `SystemEventsBroker` coordinates background work for Windows apps, not power or hardware events.
  - `hidserv` handles hot buttons and multimedia keys. Basic mice, keyboards and controllers use class drivers.
  - `Netman` manages the Network Connections folder, not adapters.
  - `NlaSvc` is not what reports internet connectivity on Windows 11; the Network List Service `netprofm` does.
  - `VaultSvc` has no documented role for launcher tokens.
  - `KeyIso` is private-key isolation in the LSA, not TLS handshakes.
  - `CryptSvc` also updates root certificates.
  - `BDESVC` handles unlock and recovery, not the encryption itself.
  - `camsvc` controls capability access for Windows apps in general, not microphone access for voice chat.
  - `Power` manages power policy, not CPU P-states.
  - `EventLog` has no documented anti-cheat role.
- **Not services.** `MMCSS` is a kernel driver on this build, and `vgk` is Riot Vanguard's kernel driver. A service-name lookup never finds either.
- **Section 1.**
  - Only `System` is PID 4. `Registry` is its own process.
  - `SecurityHealthService.exe` has no UI; the tray icon is `SecurityHealthSystray.exe`.
  - The impact claims for `ctfmon`, `conhost`, `WmiPrvSE` and `MsMpEng` have no source.
  - The file says `lsass.exe` causes a bugcheck in one place and a forced reboot in another.
- **svchost.** Most services have their own `svchost.exe` on PCs with more than 3.5 GB of RAM, but key groups still share one: `netsvcs` holds 17 services here, and `DcomLaunch` holds 7. The rule "never touch svchost.exe" is right for that reason.
- **Section 4.** EcoQoS is a scheduling hint, not a pin to efficiency cores. The product has two programs, `game-optimizer.exe` and `game-optimizer-service.exe`.
- **Rust helper.**
  - It returns "not protected" when the path is unknown. Unelevated, 39 of 46 `svchost.exe` processes had no readable path.
  - It hardcodes `C:\Windows`.
  - It misses `\Device\HarddiskVolumeN\…` and `\\?\` paths.
  - It accepts `..` segments.
  - It protects any file named like a Windows program in any folder.
  - It misses per-user services, which are named `Name_<LUID>`.
  - Its two lists disagree with the file's text.
  - It gives no reason for a skip.

## Appendix B. Protected services, corrected (reference only)

No feature stops services. If one is ever approved, it must skip every service below, plus everything research section 6.5 names. Per-user services are matched by the name before `_<LUID>`. Vendor services are matched by their binary's folder or signer, not only by name, because names carry versions.

- **Core.** `RpcSs`, `RpcEptMapper`, `DcomLaunch`, `LSM`, `PlugPlay`, `DeviceInstall`, `Power`, `BrokerInfrastructure`, `SystemEventsBroker`, `TimeBrokerSvc`, `CoreMessagingRegistrar`, `StateRepository`, `Appinfo`, `UserManager`, `ProfSvc`, `EventLog`, `EventSystem`, `SENS`, `Schedule`, `Winmgmt`, `gpsvc`, `FontCache`, `WpnService`.
- **Network.** `BFE`, `mpssvc`, `nsi`, `Dhcp`, `Dnscache`, `netprofm`, `NlaSvc`, `Netman`, `Wcmsvc`, `WlanSvc`, `dot3svc`, `EapHost`, `iphlpsvc` (Teredo for Xbox Live), `WinHttpAutoProxySvc`, `DusmSvc`, `LanmanWorkstation`, `W32Time` (TLS needs a correct clock).
- **VPN and IPsec.** `RasMan`, `SstpSvc`, `IKEEXT`, `PolicyAgent`.
- **Updates.** Never stopped: `wuauserv`, `UsoSvc`, `BITS`, `DoSvc`, `WaaSMedicSvc`.
- **Xbox, Store and Game Pass.** `XblAuthManager`, `XblGameSave`, `XboxNetApiSvc`, `XboxGipSvc`, `GamingServices`, `GamingServicesNet`, `TokenBroker`, `wlidsvc`, `ClipSVC`, `InstallService`, `LicenseManager`, `AppXSvc`, `NcbService`, `camsvc` (capability access for Windows apps), `XboxService`, `GameInputRedistService`.
- **Audio, display and input.** `Audiosrv`, `AudioEndpointBuilder`, `DispBrokerDesktopSvc`, `DisplayEnhancementService`, `hidserv`, `DeviceAssociationService`, `bthserv` with `BthAvctpSvc` and `BTAGService`.
- **Security.** `SamSs`, `VaultSvc`, `KeyIso`, `CryptSvc`, `WinDefend`, `WdNisSvc`, `SecurityHealthService`, `wscsvc`, `BDESVC`, `CertPropSvc`.
- **Per-user services.** `UserDataSvc`, `CDPUserSvc`, `WpnUserService`, `cbdhsvc`, `OneSyncSvc`, `UnistoreSvc`, `BluetoothUserService`, each with its `_<LUID>` suffix.
- **Vendor and anti-cheat.** Names marked "seen" exist on the development PC. The others come from the owner's file and are kept because the file's names are plausible for other PCs. Their exact names are unverified.
  - GPU: `NVDisplay.ContainerLocalSystem` (seen), `NvContainerLocalSystem` (seen), `AMD External Events Utility` (seen), `AMD Crash Defender Service` (seen), `igfxCUIService2.0.0.0` and `IntelGraphicsSoftware` (unverified).
  - Audio and input: `RtkAudioUniversalService` (seen), `ETDService` (seen), `HidHideWatchdog.exe` (seen).
  - Anti-cheat: `EasyAntiCheat_EOS` (per-game names vary), `EasyAntiCheat`, `BEService`, `vgc` (unverified), `EAAntiCheatService` (seen), `AntiCheatExpert Protection` (seen). `vgk` is a kernel driver, not a service.
  - Launchers: `Steam Client Service`, `EpicOnlineServices` (unverified), `EpicGamesUpdater` (seen).
  - VPN and bandwidth tools: `WindscribeService` (seen), `nlsvc` (seen).
