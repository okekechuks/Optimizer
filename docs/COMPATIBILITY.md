# Game and anti-cheat compatibility

What has been run with Game Optimizer, what happened, and what is not supported (GO-074). Every result below comes from the service log or a live run on the development PC: HP Victus 15, Ryzen 5 7535HS, RTX 2050, Windows 11 build 26200.

## How Game Optimizer stays out of the game

- It never injects into a game, never reads or writes a game's memory, never hooks its drawing, and never suspends or ends a process.
- It never changes a game or its anti-cheat. Both are protected categories (OPTIMIZATION_SAFETY §3.3). The classifier decides this before it opens any process for a change.
  - Anti-cheat programs are protected by name, by folder and by the `_eac` and `_be` client names, and nothing can lower that protection.
  - Games in the game list are protected, and so are the programs they start.
  - Since 25 December 2026, so is everything a game launcher starts (ADR-046). That covers a game not yet in the list.
- It follows the game by process events and the process list. It needs no handle on the game.
- Its network rules use Windows Filtering Platform rules that name program files. The game, its launcher and its anti-cheat keep the internet: they are protected, and every protected program keeps network access (ADR-039).

## Results

| Game | Anti-cheat | Sessions | Result |
|---|---|---|---|
| Apex Legends (`r5apex_dx12.exe`) | Easy Anti-Cheat | Session 12 (11 December), session 22 (19 December) | Followed the game. Restored itself 30 s after the game closed, both times. In session 22: 82 background apps given EcoQoS, 73 lowered in priority, Windows Update paused, 4 updaters cut off. No warning or error, and the owner mentioned no anti-cheat message after playing. |
| Fortnite (`FortniteClient-Win64-Shipping.exe`) | Easy Anti-Cheat, BattlEye | Sessions 7 and 11 (10 and 11 December) | Followed the game once it was in the game list. **Known issue, fixed:** see below. |
| Test games (`gotest`, "Test Game") | none | Sessions 1, 7 to 9 and others | Followed, restored after the grace period, and restored by startup recovery after the service was killed (ADR-034, ADR-045). |

## Known issues

1. **A game not in the game list could be throttled. Fixed on 25 December 2026 (ADR-046), not yet installed.**
   - **What happened:** on 10 December, before Fortnite was in the list, the background policy treated the Fortnite client as an ordinary program while it was not in front. It set EcoQoS on it. The priority change failed with "Access is denied", because Easy Anti-Cheat protects the process. The launcher and bootstrapper were throttled as well; both have been on the protected list since 11 December.
   - **What changed:** a program started by a known game launcher is now protected, as a program started by a listed game already was. The installed service gets this with the next install.
   - **Still true:** a game started some other way, for example from a desktop shortcut straight to its file, is protected only while it is in front or playing sound. Add your games to the game list.
2. **A game not in the game list loses the internet** when "Game-only internet isolation" is on and it was not started by a launcher. The list shown before Start names every program that will be cut off, and one click keeps it online (ADR-039).
3. **Process tracing needs administrator rights.** The service runs as SYSTEM, so this does not affect normal use. A service run by hand without rights falls back to reading the process list every 2 seconds, and says so in its log.

## Not supported, or not tested

- **Kernel anti-cheats** other than those above (Riot Vanguard, FACEIT, ESEA, nProtect GameGuard, Ricochet, ACE): protected by name and folder, but no session has been run with them. Expect them to work the same way, because Game Optimizer touches neither the game nor its anti-cheat. They are not tested.
- **Games that run in another Windows session or as administrator:** the service leaves other sessions alone, and an elevated game is not something it changes.
- **PresentMon during a benchmark** (docs/BENCHMARK.md) reads the game's frame events through event tracing, which is the method of common overlays. It has not been run beside these anti-cheats yet. Stop if a game warns about it.

## To add a game to this page

Run a session with the game in the list. Then record the following from `C:\ProgramData\GameOptimizer\logs\service.log`:
- the "following" line;
- the restore line;
- any WARN or ERROR line;
- any line that names the game or its anti-cheat outside "left protected programs alone".

Also record any message from the game or its anti-cheat.
