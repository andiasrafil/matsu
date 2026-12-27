# matsu (松)

**The zero-dependency Rust rewrite of [`bonsai`](https://github.com/andiasrafil/bonsai)** — named after the Japanese Black Pine bonsai, built for rock-solid speed (`554 KB` single binary, zero external crates, native `clonefile(2)` / `statvfs(2)` syscalls & pure-Rust `.git` / `.git/index` reader).

- **Git Worktree Manager (Zero-Spawn Git Discovery):** Pure-Rust `.git` / `.git/index` v2/v3 reader + native `statvfs(2)` + parallel worktree inspection (`worktree list` in **`4.56 ms`**, `--fast` in **`2.89 ms`**, `doctor` in **`2.94 ms`**).
- **APFS Copy-on-Write Cache (`cache clone`):** Direct macOS `clonefile(2)` syscall (zero `cp` fork/exec) — clones 200 MB in **`3.02 ms`** with `0 MB` extra disk space.
- **Sentei (剪定) Parallel Simulators (`sim sentei`):** Auto-delegates to `yubi sentei` when installed — live iOS daemon pruning (`--profile yubi`, no reboot needed), pre-boot `disabled.plist`, Android `-read-only` + QuickBoot golden snapshots, and APFS CoW cloning (`yubi sentei clone`).
- **Native [`yubi`](https://github.com/andiasrafil/yubi) UI Automation Integration:** Zero-allocation byte-slice XML parser (`25,000` nodes in **`13.59 ms`**) and automatic delegation of `matsu ui tap / swipe / type / snapshot` to `yubi` v0.6.0 (`40.4 ms` iOS tap, `9.5–18.3 ms` Android tap via direct QEMU TCP).

## Side-by-Side Live Video Comparison (25-Step iPhone 16 E2E Flow via `yubi`)

> **XCTest (`35.19 s`)** vs **`yubi` Rust (`6.09 s`)** vs **`akayubi` Blood (`6.14 s`)** — recorded live on iPhone 16 (iOS 27.2).

![XCTest vs yubi (Rust) vs akayubi (Blood) 25-step iOS E2E comparison](https://raw.githubusercontent.com/andiasrafil/yubi/main/assets/xctest-vs-yubi-vs-akayubi.gif)

[Watch full-resolution MP4](https://github.com/andiasrafil/yubi/raw/main/assets/xctest-vs-yubi-vs-akayubi.mp4)

## Measured Speedups (Apple Silicon Mac)

### v0.3.0 Hyper-Optimization (Zero-Spawn Git + `clonefile(2)` + `statvfs(2)` + Zero-Alloc XML)

| Operation | `matsu` v0.1 | **`matsu` v0.3.0** | Speedup |
|---|---:|---:|---:|
| **`worktree list --fast`** | `65.39 ms` | **`2.89 ms`** | **22.6×** |
| **`worktree list`** *(full state + size)* | `65.27 ms` | **`4.56 ms`** | **14.3×** |
| **`doctor`** | `23.93 ms` | **`2.94 ms`** | **8.15×** |
| **`worktree path main`** | `21.82 ms` | **`2.84 ms`** | **7.67×** |
| **`ui snapshot`** *(25,000-node XML)* | `70.45 ms` | **`13.59 ms`** | **5.18×** |
| **`ui snapshot`** *(10,000-node XML)* | `30.28 ms` | **`7.29 ms`** | **4.15×** |
| **`cache clone`** *(200 MB APFS CoW)* | `5.25 ms` | **`3.02 ms`** | **1.74×** |

### vs Bash+Python `bonsai`

| Operation | `bonsai` (Bash+Python) | **`matsu` v0.3.0** (Rust) | Speedup |
|---|---:|---:|---:|
| **`version`** (startup) | `7.15 ms` | **`2.21 ms`** | **3.2×** |
| **`worktree list`** | `201.0 ms` | **`4.56 ms`** (`2.89 ms` `--fast`) | **44×–69×** |
| **`ui snapshot`** *(500-node Android XML)* | `69.03 ms` | **`4.23 ms`** | **16.3×** |
| **Live Android `tap`** *(w/ `yubi` v0.6.0)* | `161.8 ms` | **`18.3 ms`** (`9.5 ms` MCP) | **8.8×–17×** |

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
