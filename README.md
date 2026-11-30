# Scoper

Download the standalone CLI and matched Neovim library for Linux x64, macOS arm64, or Windows x64. [Release downloads](https://github.com/abhi-k9/scoper/releases/latest) · [Install and try a scoped file picker](docs/releases/v0.1.0.md)

**Stage 6 review adds guarded state and database recovery and matched offline editor artifacts.** Rust is opt-in. [Recovery and validation report](docs/stage6.md)

**Stage 4 adds the standalone terminal CLI.** Run `scoper scope list`, `scoper files --null` or `scoper grep -e Surface`. Platform CI produces native offline CLI archives with completions and checksums. [CLI guide](docs/cli.md)

**Stage 3c adds compilation database preparation.** Select a build, filter its database with the active scope, or enable the Rust cold worker in Neovim. [Usage and benchmark results](docs/stage3c.md)

**Stage 3b adds opt-in portable project state.** The Rust CLI reads project settings, updates named scopes and migrates the legacy store explicitly. [State operations and migration](docs/stage3b.md)

The CLI and opt-in Neovim matcher passed the Stage 3a native matrix on Linux, Windows and macOS. [Matcher report](docs/stage3a.md) · [Native checks](https://github.com/abhi-k9/scoper/actions/runs/46277358481)

**Stage 1–2 review.** The proposed architecture is a Rust library, a standalone CLI and a small Neovim native matcher linking the same library. Scope and path parity, synchronous editor response times and installation on three operating systems are the first implementation gate. The bundled plugin in nvim-config remains the version to install today. [Working plugin at the reference revision](https://github.com/abhi-k9/nvim-config/tree/f08e94ad5bdea6c0bf70db1ff043f2c440eb9b32/scoper.nvim)

| Review material | Contents |
|---|---|
| [Behavior and boundaries](docs/reference-behavior.md) | Commands, APIs, keybindings, host configuration, all 15 modules, matching, CDB, LSP, persistence, platform behavior and known defects |
| [Current validation and reproduction](validation/review/README.md) | Independent Linux runs, two C++ profiles, headless picker and callback latency, a live clangd build change and original raw samples |
| [Architecture decision](docs/architecture.md) | Five alternatives, Rust/Neovim boundary, storage, migration, stale jobs, deployment and rollback |
| [CLI and protocol v1 proposal](docs/interface.md) | Human and machine commands, example requests and responses, streaming, exit codes, cancellation and compatibility |
| [Implementation plan and release gates](docs/rollout.md) | Independently reviewable stages, measured thresholds, outstanding checks and the decisions requested |
| [Editor feasibility](docs/editors.md) | Released and experimental capabilities for Helix, Fresh, Zed, VS Code and Emacs |
| [Historical validation](docs/validation.md) | Previous measurements at the same reference SHA and the earlier native matrix |

The Rust repository was empty at inspection. This review branch retains the previous agent's validation and audit commits through fd004d9. The new checks run the actual bundled plugin. The separate scoper-lua feature branch also supplied a working matcher executable for comparing subprocess and in-process calls. The review's scopes, command names and protocol examples describe the proposed implementation. The available executable probes are under validation/.

## Review outcome

- The standalone reference suite passed 398 cases on Linux. Host Telescope and Neo-tree passed 29 more. A real clangd session observed the correct Debug and Release macro types across three automatic client restarts and restored the full selected Release database on toggle-off.
- For 4,096 C++ files and 8,192 database rows per build, cold worker preparation took 87.90 ms median and warm preparation 0.118 ms. For 32,768 files and 65,536 rows, cold worker preparation took 910.38 ms. Repeated small cold runs produced 17 digests for semantically identical output. Deterministic publication is a required improvement.
- For 64 arbitrary paths a captured Neovim predicate took 0.57 ms median, one Lua CLI batch took 3.88 ms, and a subprocess per path took 205.28 ms. Proposed editor packaging keeps callbacks synchronous and in-process while streaming and cold CDB work can use the CLI.
- New validation was run on Linux x86-64. Earlier native CI on this reference supplies historical Windows/macOS evidence. Native Rust performance, Windows/MSVC, macOS packaging, WSL, shared filesystems and migration behavior require implementation and validation before release.

The approved compatibility and packaging spike is on the stage3/rust-matcher branch. The bundled Neovim configuration remains the operational reference. The remaining stages have explicit pass/rollback criteria in the implementation plan.
