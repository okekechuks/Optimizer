# Support Matrix

**Status:** Decided for v1 (ADR-012, GO-001)
**Last updated:** 8 December 2026

## Supported platform

| Item | v1 support |
|---|---|
| Operating system | Windows 11, version 24H2 or later (build 26100+). This includes 25H2 (build 26200), which shares the 24H2 platform. |
| Architecture | x64 only |
| Editions | Home, Pro, Enterprise, Education |
| Not supported in v1 | Windows 10, Windows 11 before 24H2, ARM64, Windows Server |

The UI/tray host starts on older builds, but nothing is tested there. Before starting a session, the service should refuse to run on an unsupported build and say why. That check belongs to GO-015/GO-018.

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
