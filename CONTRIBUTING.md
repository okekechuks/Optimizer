# Contributing

This guide is for anyone writing code for Game Optimizer. Read [`README.md`](README.md) first, then the documents it lists.

## Before you start a task

1. Pick the task from [`TASK_BACKLOG.md`](TASK_BACKLOG.md). Work in dependency order.
2. Read the spec sections the task touches. If the task changes system state in any way, read [`docs/OPTIMIZATION_SAFETY.md`](docs/OPTIMIZATION_SAFETY.md).
3. Check [`docs/DECISIONS.md`](docs/DECISIONS.md). Do not settle an open question in code. Record the decision there first.
4. Write down the acceptance criteria, the failure cases and how the change is restored.

## Build and check

Use the toolchain pinned in `rust-toolchain.toml`. rustup installs it automatically. CI runs the same four commands, and all of them must pass:

```powershell
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo build --release --locked
```

If the repository is inside OneDrive, set `CARGO_TARGET_DIR` to a folder outside it (see the README).

## Rules for code

- Privileged work belongs in the Windows Service, never in the UI process.
- Every system change needs a saved original state, an inverse operation and a restore test before it is merged.
- No process killing or suspension, no Realtime priority, no kernel drivers, no injection.
- Add unit tests next to the code. Keep platform calls behind small functions so the logic can be tested without Windows side effects.
- Do not add dependencies that run background services or send telemetry. Note new dependencies and their licences in the pull request.
- Do not mix broad refactors into tasks that touch system integration.

## Commits and pull requests

- Keep each commit to one task or fix, with a message that says what changed and why.
- Reference the task ID (for example `GO-015`) in the pull request.
- In the pull request, say how you tested it, including restore and failure paths, and give memory or CPU figures when the change affects overhead.
- Update the docs and the backlog status in the same pull request.

## Definition of Done

A task is done when it is implemented, reviewed, tested (including failure and restore paths), measured where relevant, documented, safe to disable, and has a known recovery path. "Works on my machine" is not enough for anything that changes system state.
