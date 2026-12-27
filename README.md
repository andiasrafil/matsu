# matsu (松)

**The zero-dependency Rust rewrite of [`bonsai`](https://github.com/andiasrafil/bonsai)** — named after the Japanese Black Pine bonsai, built for rock-solid speed (`~480 KB` single binary, zero external crates).

- **Git Worktree Manager:** Isolated worktrees, deterministic `BONSAI_PORT`, `.worktreeinclude`, `bonsai.yaml` + `bonsai.local.yaml`, `freeze`/`gc` disk reclamation.
- **APFS Copy-on-Write Cache (`cache clone`):** Clone 500 MB build artifacts in `~64 ms` with `0 MB` extra disk space.
- **Sentei (剪定) Parallel Simulators (`sim sentei`):** Auto-delegates to `yubi sentei` when installed — live iOS daemon pruning (`--profile yubi`, no reboot needed), pre-boot `disabled.plist`, Android `-read-only` + QuickBoot golden snapshots, and before→after RAM telemetry.
- **Native [`yubi`](https://github.com/andiasrafil/yubi) UI Automation Integration:** Automatically delegates `matsu ui tap / swipe / type / snapshot` to `yubi` when installed in `PATH` (`49.9 ms` iOS tap, `14.7 ms` Android tap), with automatic fallback to built-in `adb` / XCTest HTTP driver.

## Side-by-Side Live Video Comparison (25-Step iPhone 16 E2E Flow via `yubi`)

> **XCTest (`35.19 s`)** vs **`yubi` Rust (`6.09 s`)** vs **`akayubi` Blood (`6.14 s`)** — recorded live on iPhone 16 (iOS 27.2).

![XCTest vs yubi (Rust) vs akayubi (Blood) 25-step iOS E2E comparison](https://raw.githubusercontent.com/andiasrafil/yubi/main/assets/xctest-vs-yubi-vs-akayubi.gif)

[Watch full-resolution MP4](https://github.com/andiasrafil/yubi/raw/main/assets/xctest-vs-yubi-vs-akayubi.mp4)

## Measured Speedup vs Bash+Python `bonsai`

| Operation | `bonsai` (Bash+Python) | `matsu` (Rust) | Speedup |
|---|---:|---:|---:|
| **`version`** (startup) | `7.15 ms` | **`2.21 ms`** | **3.2x** |
| **`worktree list`** (5 worktrees) | `201.0 ms` | **`70.8 ms`** | **2.8x** |
| **`sim sentei --dry-run`** | `59.2 ms` | **`16.8 ms`** | **3.5x** |
| **`ui snapshot`** (500-node Android XML) | `69.03 ms` | **`3.86 ms`** | **17.9x** |
| **Live Android `tap @e1`** | `161.8 ms` | **`37.0 ms`** (`14.7 ms` w/ `yubi` daemon) | **4.4x–11x** |

## Build & Install

```bash
cargo build --release
cp target/release/matsu ~/.local/bin/matsu
```

## Bonsai Ecosystem

- [`bonsai`](https://github.com/andiasrafil/bonsai) — Zero-install Bash+Python edition
- **`matsu`** — Rust single-binary edition (this repo)
- [`momiji`](https://github.com/andiasrafil/momiji) — Experimental edition **Written in Blood**
- [`yubi`](https://github.com/andiasrafil/yubi) — Unified iOS & Android UI automation + Maestro YAML + MCP server (Rust)
- [`akayubi`](https://github.com/andiasrafil/akayubi) — `yubi` **Written in Blood**

## License

MIT
