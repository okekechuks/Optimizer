# Game and anti-cheat compatibility

What has been run with Game Optimizer, what happened, and what is not supported (GO-074). Every result below comes from the service log or a live run on the development PC: HP Victus 15, Ryzen 5 7535HS, RTX 2050, Windows 11 build 26200.

## How Game Optimizer stays out of the game

- It never injects into a game, never reads or writes a game's memory, never hooks its drawing, and never suspends or ends a process.
- It does not change a game it recognises, or its anti-cheat. Both are protected categories (OPTIMIZATION_SAFETY §3.3). The classifier decides this before it opens any process for a change. A game it does not recognise is the exception (known issue 1).
  - Anti-cheat programs are protected by name, by folder and by the `_eac` and `_be` client names, and nothing can lower that protection.
  - Games in the game list are protected, and so are the programs they start.
  - Since 25 December 2026, so is what a game launcher starts (ADR-046). That covers a game not yet in the list. It does not reach through a browser or Wallpaper Engine, or across a process whose creation time is not known.
- It follows the game by process events and the process list. It needs no handle on the game.
- Its network rules use Windows Filtering Platform rules that name program files. The game, its launcher and its anti-cheat keep the internet: they are protected, and every protected program keeps network access (ADR-039). The one exception is a file with a known app updater's name, such as `update.exe` or `updater.exe`: it is cut even when protected, unless you put that name on the keep-online list (ADR-041).

## Results

| Game | Anti-cheat | Sessions | Result |
|---|---|---|---|
| Apex Legends (`r5apex_dx12.exe`) | Easy Anti-Cheat | Session 12 (11 December), session 22 (19 December) | Followed the game. Restored itself 30 s after the game closed, both times. In session 22: 82 background apps given EcoQoS, 73 lowered in priority, Windows Update paused, 4 updaters cut off. No warning or error, and the owner mentioned no anti-cheat message after playing. |
| Fortnite (`FortniteClient-Win64-Shipping.exe`) | Easy Anti-Cheat, BattlEye | Sessions 7 and 11 (10 and 11 December), sessions 25 and 26 (25 December, lobby only) | Followed the game once it was in the game list. On 25 December, in the lobby only, it stayed at Normal priority under the throttle and stayed connected with the internet block on (see below). **Known issue, fixed:** see below. |
| Test games (`gotest`, "Test Game") | none | Sessions 1, 7 to 9 and others | Followed, restored after the grace period, and restored by startup recovery after the service was killed (ADR-034, ADR-045). |

## Live runs of 25 December 2026 (Fortnite, lobby only)

The installed build was commit dcfac37, service protocol 10. Neither run was tried during a match.

**Throttle and update hold (session 25): passed.**

- The service followed `FortniteClient-Win64-Shipping`. Fortnite stayed at Normal and had 12 to 15 established TCP connections.
- The first pass looked at 113 programs and changed 35, with 66 journal saves that took 275 ms in all. 30 programs were newly at Below Normal and 35 newly in efficiency mode. They included Claude, VS Code, Codex, msedgewebview2 and OmenCommandCenterBackground. A test control program was lowered too.
- Windows Update was paused for 12 hours and restored exactly at Stop.
- A stand-in updater was started during the session. It was a copy of `curl.exe` named `updater.exe`, not any vendor's own updater. It was refused while an ordinary control program loaded a page. Its one try before the session had timed out, just after the return to the lobby; repeat tries with fresh copies connected in about 0.15 s.
- Restore network was accepted, and the stand-in then loaded the page.
- Stop: 66 restored, 2 not restorable (both the stand-in updater, which had exited), 0 remaining. No process differed from before, no program was newly at Below Normal, and the power plan was unchanged.
- The game log had 2 harmless "LiveTrace" warnings.
- Service: 0.02 s to 0.56 s of CPU time, and at most 2.9 MB of private memory.

**Internet block (session 26): passed, and one bug found (known issue 4).**

- The NetLimiter service and the Windscribe service were running. The block still refused the test program. This is not a conflict test: their settings were not examined, and the product does not detect or report conflicts.
- The preview listed 12 programs to block and 111 to keep. None of the 12 was game-related: `copilot-runtime`, `go-netprobe` (the test program, a copy of `curl.exe`), `microsoftstartfeedprovider`, `officeclicktorun`, `omencommandcenterbackground`, `omeninstallmonitor`, `openconsole`, `overlayhelper`, `pet`, `systemoptimizer`, `widgetboard` and `widgetservice`. The keep-online list held `claude.exe`, `code.exe`, `codex.exe` and a test control.
- The test program was refused. A connect to 192.0.2.1 was refused in 1 ms; unblocked, it ran to its 5 s timeout. A kept control program loaded a page during the block, and DNS still answered.
- A program started during the session was blocked after 3.5 s.
- Start took 24 ms. Fortnite had 12 to 14 established TCP connections.
- Restore network gave the programs their internet back, and the service log read "released; 13 program file(s) have their internet back; Windows lists no rule of this product". After the Stop that followed, the service was idle with no issues. So Stop itself removed no block rules in this run.
- The game log had 2 "ClientAdjustPosition" movement warnings at 13:12:56 UTC, during the block (3 in the whole 21-minute log, 1 of them outside the block). They did not fall at a moment a rule changed.
- With the block on, the service used 0.14 s of CPU time in 60 s and 3.0 MB of private memory.

## Later runs of 25 December 2026 (build d6e5b47, no game)

Build d6e5b47 (protocol 11) was installed later that day. No game was running, so these runs add nothing to the game results above.

- With the block on, Stop without Restore network left no rule of the product, and so did killing the service.
- A blocked program got no UDP reply over IPv4, and its sends reported success.
- A program that started during the session and ran for only 0.3 s was not blocked: it is online until it is seen.

## 26 December 2026 (build 3e32e2e, Fortnite with the network block on)

- A 20 minute session. The owner reported no lag and no disconnects. The owner confirmed it was a full match.
- No program file of the game, its launcher or an anti-cheat was among the 19 blocked, and no rule was left after Stop.
- One Office helper had its block lifted because its account could not be read, and kept its internet (ADR-039).

## Known issues

1. **A game not in the game list could be throttled. Fixed and installed on 25 December 2026 (ADR-046).**
   - **What happened:** on 10 December, before Fortnite was in the list, the background policy treated the Fortnite client as an ordinary program while it was not in front. It set EcoQoS on it. The priority change failed with "Access is denied", because Easy Anti-Cheat protects the process. The launcher and bootstrapper were throttled as well; both have been on the protected list since 11 December.
   - **What changed:** a program started by a known game launcher is now protected, as a program started by a listed game already was. Narrowed the same day so that it does not reach through a browser or Wallpaper Engine. Installed on the development PC on 25 December.
   - **Still true:** a game started some other way, for example from a desktop shortcut straight to its file, is protected only while it is in front or playing sound. Add your games to the game list.
2. **A game not in the game list loses the internet** when "Game-only internet isolation" is on and it was not started by a launcher. The list shown before Start names the programs then running that will be cut off. One started later is cut too, and shows in the list during the session. One click keeps a program online (ADR-039).
3. **Process tracing needs administrator rights.** The service runs as SYSTEM, so this does not affect normal use. A service run by hand without rights falls back to reading the process list every 2 seconds, and says so in its log.
4. **A blocked program could get the internet back for a moment. Found 25 December 2026.**
   - **What happened:** in session 26, a short-lived second copy of a blocked program exited while it was being read. It read as "could not be verified", so the service lifted the block on the file (`go-netprobe2.exe`), then blocked it again at once.
   - **What changed:** in the source, one unread process no longer lifts a block. This is unit tested with fake rules and not yet run live.
   - **When it is still lifted:** the same process is unread again on the next update and a fresh list of the processes still has it, or a reason that was read keeps the file online.
   - **Still true:** the build installed during the run (commit dcfac37) has the bug.
   - **Later on 25 December:** build d6e5b47, installed that day, has the change. The case has not been tried live.

## Not supported, or not tested

- **Kernel anti-cheats** other than those above (Riot Vanguard, FACEIT, ESEA, nProtect GameGuard, Ricochet, ACE): protected by name and folder, but no session has been run with them. Expect them to work the same way, because Game Optimizer touches neither the game nor its anti-cheat. They are not tested.
- **Games that run in another Windows session or as administrator:** the service leaves other sessions alone, and an elevated game is not something it changes.
- **The internet block during a match:** run through one full Fortnite match on 26 December 2026, with no lag or disconnects reported. Other games have not been tried with it.
- **Third-party firewalls and VPNs:** not tested. Conflicts with them are not detected or reported.
- **A vendor's own updater** being cut off while it downloads: only the stand-in above was tried.
- **PresentMon during a benchmark** (docs/BENCHMARK.md) reads the game's frame events through event tracing, which is the method of common overlays. It has not been run beside these anti-cheats yet. Stop if a game warns about it.

## To add a game to this page

Run a session with the game in the list. Then record the following from `C:\ProgramData\GameOptimizer\logs\service.log`:
- the "following" line;
- the restore line;
- any WARN or ERROR line;
- any line that names the game or its anti-cheat outside "left protected programs alone".

Also record any message from the game or its anti-cheat.
