# Release security review (GO-076)

Reviewed 25 December 2026. Covers the source at this document's commit, the 0.1.0 package built that day, and the service installed on the development PC. The service and its settings were checked again after the elevated install cycle of 25 December, which installed commit a1ab75f.

## Verdict

Ready for an unsigned private beta. Not ready for a public release, which needs code signing.

The owner decided on 25 December 2026:

1. **Signing:** the first release is a private beta to testers of the owner's choice, unsigned (ADR-047). A certificate is required before any public release.
2. **The product's licence:** proprietary, all rights reserved (ADR-014). Testers may not pass the binaries on.
3. **Slint:** Royalty-free 2.0, with the AboutSlint widget on the About page (ADR-014).

Everything else in this review was checked and passes, with the open risks listed below.

## What ships

`tools/release/New-ReleaseInventory.ps1` takes the crate set from `cargo tree` for x86_64-pc-windows-msvc: the normal and build dependencies of optimizer-ui and optimizer-service, as Cargo's feature resolver selects them. `cargo metadata` supplies each crate's details. Test-only dependencies are left out.

Until 25 December the script walked the `cargo metadata` graph instead. That graph keeps edges the resolver drops for Windows, so it listed 70 crates the binaries do not contain, among them Slint's Skia renderer, skia-bindings, wgpu, glutin and bincode. Slint's Skia renderer is pulled in only on Apple mobile targets. The app uses Slint's software renderer.

- **Bill of materials:** `dist/sbom.cdx.json`, CycloneDX 1.5. 269 crates, each with version, package URL, licence expression and its SHA-256 from Cargo.lock.
- **Licence summary:** `dist/licenses.md`.
- `dist/` is not committed. Run the script again for every release, after the build:

```powershell
.\tools\installer\Build-Package.ps1
$pkg = '.\dist\GameOptimizer-0.1.0'
.\tools\release\New-ReleaseInventory.ps1 -Binaries "$pkg\game-optimizer.exe", "$pkg\game-optimizer-service.exe"
```

## Licences

259 of the 269 crates have a permissive licence or a permissive option: MIT, Apache-2.0, BSD, ISC, Zlib, Unicode-3.0, BSL-1.0, CC0 or Unlicense. None has a missing licence field.

The other 10 are `slint`, `slint-build`, `slint-macros` and seven `i-slint-*` crates, all 1.19.1. Their licence is `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0`. The owner chose Slint Royalty-free 2.0 on 25 December 2026 (ADR-014). The options were:

| Option | What it means for this product |
|---|---|
| GPL-3.0 | The whole application must be released under GPL-3.0, with its source. |
| Slint Royalty-free 2.0 (chosen) | No fee for desktop applications. Condition: show the `AboutSlint` widget on an About screen reached from the top-level menu, or a badge on a public download page. The app shows the widget on its About page, reached from the header. |
| Slint commercial | Paid licence, no GPL or attribution duty from Slint. |

**Notices.** MIT, BSD, Apache-2.0 and similar licences require their copyright and licence notices to travel with the binaries. Build-Package.ps1 now writes `THIRD_PARTY_NOTICES.txt` into the package, which lists it in `SHA256SUMS.txt`. Install.ps1 copies it next to the app, and Uninstall.ps1 removes it. For each crate the file gives its licence, authors, source, and the licence, copyright and NOTICE files from its published package. A text seen before is named instead of repeated. 141 distinct texts cover the 269 crates.

25 crates ship no licence file of their own. The 15 that are not Slint each point at a matching MIT, Apache-2.0 or BSL-1.0 text in the same file, and list their authors. The 10 Slint crates carry the Slint Royalty-free 2.0 text, once, from `tools/release/licenses`.

**Native code.** None ships. `cc` is not in the Windows build, so no crate compiles C or C++. The 269 crate packages were searched for C, C++, header, object and library files. Three hits, none of them a gap:
- rayon-core declares a `links` name only, with no native code.
- webbrowser has one test header, not compiled on Windows.
- windows_x86_64_msvc carries Microsoft's import library from windows-rs, covered by that crate's MIT or Apache-2.0 licence.

tiny-skia, which Slint's software renderer uses, is a pure Rust library with its own BSD-3-Clause file in the notices. It is not Google's Skia.

## Known advisories

Checked with cargo-audit 0.23.0, the official Windows release binary, SHA-256 verified against the GitHub release digest. Its advisory database had 1691 advisories, last updated 24 December 2026. It checked all 601 crates in Cargo.lock.

- **Vulnerabilities:** none.
- **Yanked:** serde, serde_core and serde_derive 1.0.229. Updated to 1.0.230 on 25 December. The full test suite and clippy pass after the update.
- **Unmaintained, shipped:** these come in through Slint. No fix is available to this project. Check again when Slint is upgraded.
  - chrono 0.4.45, through i-slint-core.
  - pin-utils 0.1.1, through spin_on. This one is used only at build time.
- **Unmaintained, not shipped on Windows:** bincode 2.0.1, which the old inventory listed wrongly and `cargo tree` finds in no build of this workspace; ttf-parser, zbus_names, zvariant and zvariant_derive. They are in Cargo.lock for other platforms.

To repeat the check:

```powershell
cargo-audit audit --file Cargo.lock
```

## Signing

Both executables report `NotSigned` from `Get-AuthenticodeSignature`. Until they are signed:

- SmartScreen may warn when the app first starts. INSTALL.md and USER_GUIDE.md say how to get past it.
- Smart App Control, where it is on, may block the app and scripts outright. ADR-047 leaves such testers out of the beta.
- The `SHA256SUMS.txt` inside the zip only catches a damaged download. Someone who changes the zip can change that file too. Send the zip's own SHA-256 to each tester by a different channel from the zip.

The private beta ships unsigned by the owner's decision (ADR-047). A public release must be signed.

When a certificate exists:

1. Sign both executables with `signtool sign /fd sha256 /tr <timestamp URL> /td sha256` before `SHA256SUMS.txt` is written. Build-Package.ps1 needs a signing step for this.
2. Sign Install.ps1 and Uninstall.ps1 with `Set-AuthenticodeSignature`.
3. Check every file with `Get-AuthenticodeSignature`. The status must be `Valid`. The inventory script records it in `licenses.md`.

The certificate type and its cost are the owner's decision. The service checks nothing about signatures, so signing changes no code path.

## Privilege and attack surface

Each item was checked in the code and, where marked, on the installed service on 25 December.

| Area | Finding |
|---|---|
| Service account | LocalSystem with every privilege stripped except SeChangeNotifyPrivilege. `sc qprivs` on the installed service confirms it. It has an unrestricted service SID and starts automatically, delayed (ADR-015). |
| Service binary | Runs from `C:\Program Files\GameOptimizer`. On the installed copy, Users have read and execute only, so a standard user cannot replace what SYSTEM runs. |
| Pipe | SDDL `D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;OW)(A;;0x12019b;;;IU)`. Interactive users can read and write, but cannot create pipe instances. Remote clients are rejected. The first instance is created with `FILE_FLAG_FIRST_PIPE_INSTANCE`, so the service fails to start if another process holds the name. |
| Pipe messages | Length-prefixed JSON of at most 64 KiB, checked before any buffer is allocated. Unknown fields and commands are rejected. A bad frame drops that client only. |
| UI to service | Release builds of the UI only talk to a pipe whose server process is the registered service, checked with `GetNamedPipeServerProcessId` against the SCM. |
| Data folder | `C:\ProgramData\GameOptimizer`. Protected DACL: SYSTEM, Administrators and the owner have full control, Users read only. The installed folder matches. |
| Recovery journal | Private subfolder with no access for Users. A standard-user shell got "Permission denied" listing it. |
| Logs | Capped at 1 MB. |
| Network | The product makes no outbound connections. The only sockets are in tests. There is no telemetry and no update check. Network rules are WFP filters in a dynamic session, so they end with the service process. The crash test (ADR-045) saw them drop from 9 to 0 when the service was killed. |
| Driver | None. The product installs and loads no driver (ADR-013). |

### Open risks

- **Any interactive user can start or stop a session.** Accepted in ADR-015 for a single-user gaming PC. On a shared PC, one signed-in user could lower the priority of another user's programs for a session. Every change is still journaled and restored. Revisit if multi-user support matters.
- **Install and uninstall run elevated.** Both now run what they execute from an admin-only folder inside `%ProgramFiles%\GameOptimizer`, and Install checks the hashes of those copies, so a program running as the user cannot swap a file between the check and its use. `SHA256SUMS.txt` still proves integrity only, not origin, until the files are signed.
- **No fuzzing.** The frame reader has tests for oversized and malformed frames, but no fuzzer has been run against it.
- **Unsigned binaries,** accepted for the private beta (ADR-047) and covered above.

## Owner decisions needed

1. Which channel carries the zip's SHA-256 to testers (ADR-047).
2. A code-signing certificate, before a public release.

Decided on 25 December 2026: the product is proprietary (ADR-014), and the first release is an unsigned private beta (ADR-047).
