# Benchmarking Game Optimizer

How to measure whether Game Optimizer helps a game, with the app off and on, the same way every time (GO-070, GO-072). The scripts are in `tools/benchmark/`.

## 1. What you need

- **PresentMon 2.6.1**, Intel's open-source frame capture tool. Download `PresentMon-2.6.1-x64.exe` from the [v2.6.1 release](https://github.com/GameTechDev/PresentMon/releases/tag/v2.6.1) into `%LOCALAPPDATA%\GameOptimizerTools\PresentMon-2.6.1\`.
  - Check it before use. Its SHA-256 must be `809c339627136cb618b1c702a330045614d90bed42a9a4c74f0d817d8142845a`, and its signature must be valid and from Intel Corporation. The run script checks the signature every time and records the hash.
  - `gh release download v2.6.1 -R GameTechDev/PresentMon -p "PresentMon-2.6.1-x64.exe"` works where a plain download fails its certificate revocation check.
- **No administrator rights.** PresentMon reads the frames of programs running under your own account, which includes your games. It cannot see programs under another account, such as the Windows desktop compositor.
- **The Game Optimizer service installed and running.** The run script asks it whether a session is active, to check that each run is labelled correctly.
- **The game's server address**, if you want ping and packet loss. Read it from the game's network overlay or your router. The address of your own router is not a substitute.

## 2. What a run records

`Invoke-BenchmarkRun.ps1` writes three files per run to `%LOCALAPPDATA%\GameOptimizerBench\`, named `<time>_<game>_<off|on>`:

| File | Contents |
|---|---|
| `.csv` | Every frame PresentMon saw. |
| `.ping.csv` | One ping a second to the server address, when given. |
| `.temps.csv` | Temperatures about every 3 seconds: the thermal zone the app shows as "CPU temp" (not proven to be the CPU, ADR-040) and, with an NVIDIA GPU, `nvidia-smi`. |
| `.summary.json` | The conditions of the run and its results. |

**Conditions recorded with every run:**
- **Machine:** maker, model, CPU, memory.
- **Graphics:** every GPU with its driver version and date, plus the display resolution and refresh rate.
- **Windows build.**
- **Power:** source (plugged in or battery), battery level, active power plan.
- **Background load just before the run:** CPU use, memory in use, number of processes.
- **Game Optimizer:** whether a session is on, which game it follows, what each module did, and the hash of the installed service.
- **PresentMon:** its file, its hash, and how many events it lost. Lost events can mean missing frames, and the comparison warns about such runs.
- **The run itself:** the game, the scenario in your words, and your notes.

**Results:**

| Measure | Definition |
|---|---|
| Average fps | Frames divided by total frame time. |
| 1% low | 1000 divided by the mean of the slowest 1% of frame times. Needs at least 1000 frames. |
| 0.1% low | The same for the slowest 0.1%. Needs at least 10000 frames, about 2.5 minutes at 60 fps. |
| Frame-time percentiles | p50, p90, p95, p99 and p99.9, nearest rank, plus the maximum and the standard deviation. |
| Stutters | Frames longer than twice the median frame time. |
| Dropped | Frames presented but never shown. |
| Displayed fps | From the times between frames reaching the screen. |
| CPU and GPU busy | Median time per frame. |
| Input to photon | PresentMon's time from an input Windows saw to the frame that shows it. Taken from Windows events, not a hardware click-to-photon test. Only frames that followed an input have one. |
| PC latency | Only with `-TrackPcLatency` and a game that sends NVIDIA Reflex PC Latency events. |
| Ping | Median, 95th percentile, jitter (mean change from one ping to the next) and loss. ICMP echo, not the game's own UDP traffic, so a separate measure. |
| Temperatures | Median and maximum of the thermal zone and the NVIDIA GPU during the run. |

## 3. Protocol

Follow it exactly, or a difference may come from the conditions, not from the app.

1. **Fix the conditions.**
   - Same PC, plugged in, same power plan, same game settings, same display mode.
   - Close what you would not normally run. Leave running what you normally do, such as voice chat.
   - Note anything unusual in `-Notes`.
2. **Pick a scenario you can repeat.** The same map, route or replay, and the same length, at least 60 seconds. A firing range or benchmark mode is better than a live match. If you use live matches, play several on each side and expect a wide spread.
3. **Alternate off and on**, for example off, on, off, on, off, on, so that drift cannot favour one side: a warming laptop, a background update, a busier server. Run at least 3 of each, and 5 if you can.
4. **For an "off" run:** make sure Game Optimizer is stopped. The script refuses the run if a session is active. Then:

   ```powershell
   .\tools\benchmark\Invoke-BenchmarkRun.ps1 -Game r5apex_dx12.exe -Scenario 'Firing range, route A' -State off -Seconds 60 -PingTarget <server address>
   ```

5. **For an "on" run:** start optimisation in the app, wait until it says it is following the game, then run the same command with `-State on`. The script refuses the run if no session is active.
6. **Start the script at the start of the scenario.** It waits 3 seconds (`-Delay`) and then records for `-Seconds`. Play the scenario the same way each time.
7. **Compare:**

   ```powershell
   .\tools\benchmark\Compare-Benchmark.ps1
   ```

   This prints one row per measure and writes `comparison.md` next to the runs. For each measure it gives the median, lowest and highest run on each side, and the difference of the medians. It calls a difference real only when the two sides' ranges do not overlap and each side has at least 3 runs. Anything else reads "within run-to-run spread". It also warns when the driver, power source, power plan or display mode changed between runs.

### Without leaving the game

`Start-BenchmarkSession.ps1` does steps 3 to 7 for you:

```powershell
.\tools\benchmark\Start-BenchmarkSession.ps1 -Scenario 'Firing range, route A'
```

Start it before the game. At the start of the route press **Ctrl+Alt+F9**. A voice counts you in and says when the run is done; go back to the start and press the keys again. It alternates off and on, three of each, and starts and stops the session itself with the app's default switches. It compares at the end and leaves the session stopped.

- `-BlockInternet` also blocks the internet of other programs in the "on" runs.
- `-AutoGap 20` uses no hotkey: each run starts 20 seconds after the last. Use it if the game swallows the keys.
- It takes no ping, so ping and loss are not measured. Use single runs with `-PingTarget` for those.
- In "on" runs Game Optimizer may throttle PresentMon like any background program. Check the lost events the comparison warns about.

## 4. Reporting

- **Report what the comparison says,** including "within run-to-run spread". A null result is a result.
- **No percentage gain from a single run,** or from a difference within the spread (TESTING_RELEASE §5).
- **Keep the CSV files.** The summaries can be recomputed from them with `Get-FrameSummary.ps1`.

## 5. Checking the scripts

`tools/benchmark/Test-Benchmark.ps1` runs the summary and the comparison on made-up captures whose answers are known, and exits non-zero if any answer is wrong. It needs no game, no PresentMon and no service.

## 6. Anti-cheat

- **What PresentMon does:** it reads the frame events Windows already publishes through event tracing. It does not inject into the game or change it. The same method is used by widely available overlays.
- **What it may still do:** it may ask Windows for a process's name.
- **What the script does:** it reads only process names, and opens no handle on the game.
- **Before release:** whether a given anti-cheat accepts a running PresentMon is checked per game in GO-074. Stop a run if the game warns about it.
- **Apex Legends (EA Anticheat), 29 December 2026:** PresentMon could not be used. With Apex running, Windows refused its trace session twice ("access denied"). The same command had worked minutes earlier without Apex. The service, running as SYSTEM, was refused the same Windows call during an earlier Apex session, and no such refusal was logged in Fortnite sessions. EA Anticheat is the likely cause; this is not proven.
- **Do not work around a refusal,** for example by starting the capture before the game. It could put the player's account at risk.
