# Optimisation Policy, Safety, and Recovery

**Status:** Mandatory engineering guardrails

## 1. Governing rule

Every optimisation must have a demonstrated purpose, a safe target, a saved pre-change state, an inverse operation, and a test proving restoration. A speculative tweak is not justified merely because it is common in online “FPS boost” guides.

Some prohibited items have been reopened for review (ADR-011). A reopened item stays prohibited in code until its review is approved and recorded in docs/DECISIONS.md.

## 2. Network policy

### 2.1 Modes

**Mode A — Blocklist (replaced as the v1 mode on 9 December 2026, ADR-031)**

- Restrict explicitly selected nonessential applications and background downloaders.
- Preserve normal Windows networking and known game dependencies.
- Keep app-level exceptions visible and editable.
- Report rules that could not be installed or verified.

**Mode B — Allowlist / Console Mode (the v1 mode, opt-in)**

- Permit the selected game and its approved dependencies.
- Restrict other application network connections during the session.
- Require a clear warning and explicit opt-in.
- Provide a fast emergency disable/restore command.
- Require a tested dependency profile and fallback when a dependency is unknown.

Strict default-deny is not automatically part of the first release. It is a separate security-sensitive milestone with a go/no-go review.

On 9 December 2026 the product owner made the allowlist the v1 network mode (ADR-031). Every Mode B condition above still applies to it. The review is docs/REVIEW_NETWORK_ALLOWLIST.md.

State on 25 December 2026: step 1 of the review, a computed block list of program files, is built and wired into the service (ADR-039). Strict default-deny (step 2) is not built. Step 1 is opt-in, lists the running programs it will cut before Start, cuts outbound connections only and has a Restore network action. For an unknown dependency the fallback is that list and one click to keep a program online; a program that cannot be verified also stays online, app updaters aside (ADR-041). There is no tested per-game dependency profile. Separately, "Hold Windows & app updates", on by default, cuts app updaters off with the same kind of rule, without a list before Start (ADR-041).

### 2.2 Allowlist dependencies

A game profile may need:

- Game executable(s).
- Launcher/update/authentication components required to start or maintain the session.
- Anti-cheat components.
- Voice/chat applications explicitly allowed by the user.
- VPN applications explicitly allowed by the user.
- Windows DNS/DHCP and required network services.
- Cloud save or platform services where the game requires them.

The list varies by game, region, launcher, and update. Do not assume a single executable represents every required connection. Where Windows services share a host process, do not block the whole host process based on a simplistic executable name.

### 2.3 WFP safeguards

- Use dynamic sessions for temporary objects.
- Use explicit transactions for related filter changes.
- Assign a unique provider/sublayer and identify only product-owned objects.
- Never delete or replace unrelated firewall filters.
- Test alongside Windows Defender Firewall and common third-party endpoint security products.
- If the Base Filtering Engine is unavailable, do not pretend restrictions are active.
- Include IPv4 and IPv6 policy coverage where required.
- Verify the policy after applying it.
- Provide an emergency path that closes the product's dynamic session and releases its filters.

### 2.4 Network claims

The product may reduce local competing traffic. It cannot guarantee lower ping, higher ISP throughput, or improved routing. Avoid global DNS, MTU, Nagle, DSCP, Wi-Fi channel, or adapter power changes as default optimisations.

## 3. Background process policy

### 3.1 Preferred actions

In order of preference:

1. Use an app's supported pause/quiet/bandwidth-limiting mechanism.
2. Apply a documented QoS policy to a narrowly classified background process.
3. Reduce process or I/O priority for a verified nonessential task.
4. Pause an optional service only after dependency checks and a tested restoration path.

### 3.2 Prohibited default behaviour

- No arbitrary process termination.
- No arbitrary process suspension.
- No blanket “disable all non-Microsoft services” behaviour.
- No blanket EcoQoS application to all non-game processes. *Reopened by the product owner (ADR-032):* when the user turns on "Throttle idle apps", EcoQoS and Below Normal priority apply to every program in the user's session that the classifier does not protect (§3.3, ADR-021). The protected categories, the foreground program and programs with an audio session are still skipped, and a program the user switches to gets its changes back at once.
- No blanket low priority for audio, input, display, driver, security, network, storage, or anti-cheat components.
- No direct alteration of another app's threads to force MMCSS game classification.

### 3.3 Protected categories

Maintain protected lists/rules for:

- Windows Defender and security/endpoint protection.
- Audio services and active audio applications.
- DWM/display/window-management components.
- Keyboard, mouse, controller, accessibility, and input services.
- Network stack, DNS/DHCP, Wi-Fi/Ethernet driver services.
- Storage drivers and essential disk services.
- GPU drivers and display components.
- The game, launcher, anti-cheat, and explicitly configured dependencies.

A protected process should be skipped and the reason recorded. A user override should not be offered for critical protected components.

## 4. CPU/QoS policy

- EcoQoS can be considered for clearly non-foreground background work.
- EcoQoS is a Windows scheduling/power-efficiency signal, not a hard core-affinity command.
- Do not guarantee that a process will move to an efficiency core.
- If game priority is adjusted, evaluate Normal versus High through controlled tests; never Realtime.
- Record and restore the previous priority/QoS state.
- Avoid forced affinity masks unless a game-specific, documented compatibility case exists and is separately approved.
- Do not globally change timer resolution. Prefer normal Windows scheduling and MMCSS mechanisms.

## 5. Power and hardware policy

- Record the active power scheme before any switch.
- Respect AC/battery status.
- Never disable thermal protections or firmware limits.
- Do not force 100% minimum processor state.
- Do not globally disable core parking.
- Do not change GPU clocks, voltage, or power limits in the initial product.
- Do not change pagefile settings, purge standby memory, create a RAM disk, or alter NVMe APST globally.
- Trimming the working set of a background program the policy may throttle is allowed, opt-in, once per process per session (ADR-049). It changes no setting, so it has no journal record.
- Apply per-app GPU preference only if supported, reversible, and user-approved.
- Vendor APIs are optional and must degrade gracefully when unavailable.

## 6. Recovery journal

### 6.1 Required operation lifecycle

For every operation:

1. Identify and validate the target.
2. Read the existing value/state.
3. Persist the original state to the journal.
4. Flush/commit the journal entry.
5. Apply the new state.
6. Verify the resulting state.
7. Mark the journal entry as applied.
8. On restore, apply the original state and verify.
9. Mark the entry restored; retain diagnostic details if restoration fails.

Never apply a temporary change before the original state is durably recorded.

Steps 3 and 4 are never deferred or batched. Step 7 may be saved with the next journal save: recovery treats an entry that was recorded but not marked applied like an applied one, and reads the live target before it writes (§6.4), so the mark need not be durable on its own. Step 9 may be saved once for all the entries of one restore call: a restorer reads its live target first (§6.4), so a restore that is repeated after a crash writes nothing for a target that is already back, and only the diagnostic details of a failure in that call can be lost with the unsaved marks. This is ADR-034, which the owner decided on 11 December 2026.

### 6.2 Journal record fields

- Schema version.
- Session ID.
- Operation ID/type/category.
- Target identity and validation data.
- Original state.
- Desired state.
- Application status.
- Apply timestamp/result.
- Restore status/timestamp/result.
- Error code and diagnostic detail.

### 6.3 Recovery triggers

- User selects Stop/Restore.
- Game/session ends, when the session policy requires it.
- User chooses Exit under the recommended safe-exit policy.
- Service receives a normal stop/shutdown event.
- Service restarts and discovers an incomplete journal.
- A module detects that its target is no longer valid.

### 6.4 Crash behaviour

- WFP dynamic sessions should release the product's dynamic WFP objects when the engine session handle is closed, including when the owning process crashes.
- The journal remains necessary for non-WFP changes such as power scheme and process policy.
- On next service start, recover incomplete records before allowing a new optimisation session.
- If an operation cannot be safely reversed because its target changed or no longer exists, record that condition instead of applying an unsafe guess.

## 7. Partial failure policy

Optimisation modules should be independent where possible. If Network Optimisation fails but Background Processes succeeds, the service must report a partial state. The UI must not show a generic success badge that hides the failure.

A module should either:

- Roll back its own partially applied operations; or
- Keep a clearly identified recoverable partial state and expose a Restore action.

## 8. User communication

Use plain-language descriptions. Explain the effect and risk before restrictive operations. Provide:

- What the feature changes.
- What it deliberately leaves untouched.
- What may stop working.
- How to restore normal behaviour.
- Whether the operation is active, unsupported, skipped, failed, or restored.

Do not use intimidating low-level terms unless an advanced details panel is open.
