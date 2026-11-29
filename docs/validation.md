# Historical reference validation and performance

This report and its original raw samples were retained from scoper-lua. The Rust review reran the same plugin and two fixture sizes and added live editor and transport measurements. Use the separate review results for the current decision. [Current results](../validation/review/README.md) · [Prior reference branch](https://github.com/abhi-k9/scoper-lua/tree/fd004d9431ff20af8582de8d74f91838875d820c)

## What ran

Linux x86-64, kernel 6.18.57, glibc 2.41, four CPUs of cgroup quota, Python 3.12.14, upstream Neovim 0.12.6 release and ripgrep 15.2.0. The Neovim archive matched its release SHA-256. The source revision is `f08e94ad5bdea6c0bf70db1ff043f2c440eb9b32`. Plenary resolved to `74b06c6c75e4eeb3108ec01852001636d85a932b`. The fixture driver itself uses the standard library and the reference plugin without Plenary or user configuration.

| Suite | Local result and coverage |
|---|---|
| 25 standalone reference spec files | Plenary reported 398 successes, zero failures/errors, one native-Windows case marked pending on Linux. |
| Real host Telescope + ripgrep | 7 passed. File and live-grep jobs, brace/negated-class excludes, file-only scope, bounded roots, real fzf row parser, paths the backend expands, filename-only grep. |
| Real host Scoper explorer | 22 passed. Optional markers and filtering, redraw, directories/ancestors, disabled state and invalidation. |
| Adjacent host tests | 7 current-file search and 12 tab/session-scope cases passed. These check separate host features. They are excluded from the Scoper-specific totals. |
| Generated reference fixture | Ran the 4,096-file and 32,768-file profiles below. Compared complete retained JSON records in order for synchronous preparation, cached readback and the actual headless worker. Independently hashed both original databases before and after. |
| Existing upstream CI | At this SHA the full host suite passed on Ubuntu and standalone Scoper suites passed on Windows and Ubuntu. macOS in that workflow ran offline-seed tests. The manual Windows PDB/clangd job was skipped. [Upstream run](https://github.com/abhi-k9/nvim-config/actions/runs/46204056779) |

The first clean host bootstrap logged an optional MasonUpdate build error. The selected integration tests completed. They do not validate the entire installed toolchain. LSP restart tests exercise the real adapter control flow with controlled clients, workers and clocks. Live compiler execution, native Visual Studio, clangd indexing latency, WSL path interop and network-share locking require separate runs.

### Characterization by contract

| Contract | Executable evidence |
|---|---|
| Global cwd, overrides, config precedence, strict JSON, export/import, last good config | `state_spec`, `init_spec`, `project_config_spec`, `state_contract_spec` |
| Scope CRUD, disabled vs enabled-empty, exclusion precedence, dedup, relative/absolute paths, persistence, public returns | `commands_spec`, `state_spec`, `state_contract_spec`, new explicit build/scope round-trip |
| LPeg glob language, outside/overlapping roots, path identity, symlinks, aliases, conservative directory filtering | `path_spec`, `glob_roots_spec`, `unc_globs_spec`, `short_paths_spec`, `scope_query_spec` |
| Tool arguments, candidate discovery, real file/grep results, fallback and replacement refusal | `pickers_spec`, `picker_query_spec`, host `scoper_telescope_spec`, generated candidate counts |
| Missing/explicit/ambiguous/renamed builds, resolver invocation limits, CDBs, mode and command composition | `database_spec`, `pipeline_resolution_spec`, `lsp_spec`, `lsp_modes_spec`, two synthetic C++ build variants |
| Cold, warm, changed, missing and corrupt cache objects, original file integrity, order, response flags, duplicate TUs | `cache_names_spec`, `cache_failure_spec`, `lsp_spec`, generated oracle and concurrent cache readers/writers |
| Bad state, blocked/failed persistence, unsaved edits, multi-process conflict, dead/live/foreign lock | `state_io_spec`, `state_concurrency_spec`, its real `state_writer.lua` child |
| Delayed selectors, inflight cancellation, strict prepare, shutdown/reattach, option ownership and reconfiguration | `context_spec`, `lsp_inflight_spec`, `lsp_lifecycle_spec`, `lsp_modes_spec`, `lsp_spec` |
| Backend interaction, help, plain multiselect and escaping | `ui_spec`, `util_spec`, host explorer and Telescope specs |

### Timing method

Each Linux sample launches a fresh editor with an empty Scoper cache and private state. The same generated source tree is reused, so “cold” refers to Scoper's cache. Filesystem pages may be warm. C++ units have spaces in their paths and two entries per TU, one argv and one command string, in each of debug and release. `src/hot/**/*.cpp` admits half of the candidate files before the `generated` exclusion. The small fixture retains 3,072 of 8,192 database entries (1,874,940 input bytes). The large fixture retains 24,576 of 65,536 (15,182,748 bytes). These are synthetic projects with short compiler flags. They do not model a production build's longest command lines.

| Operation | 4,096 files, 25 samples median / p95 | 32,768 files, 7 samples median / max |
|---|---:|---:|
| Empty headless Neovim process, wall ms | 7.65 / 7.88 | 7.75 / 10.98 |
| Select named scope including save/event, ms | 1.04 / 1.20 | 0.69 / 0.88 |
| Capture bounded query, ms | 0.119 / 0.222 | 0.115 / 0.171 |
| Match all file paths with one captured predicate, ms | 32.33 / 35.48 | 243.18 / 298.04 |
| rg file candidates, first line / total, median ms | 3.21 / 4.92 | 3.50 / 10.39 |
| rg grep candidates, first line / total, median ms | 3.08 / 10.35 | 2.83 / 93.90 |
| Cold synchronous CDB prepare, ms | 113.84 / 140.11 | 1,223.84 / 1,268.27 |
| Cold async CDB prepare through real worker, elapsed ms | 125.01 / 137.27 | 1,190.09 / 1,326.13 |
| Warm CDB prepare, ms | 0.158 / 0.264 | 0.153 / 0.340 |
| Parent process peak RSS, MiB | 23.06 / 23.06 | 101.12 / 101.21 |

Scope capture and row matching are timed inside Neovim. The rg rows time backend stdout from launch, including consumption, before exact matcher/UI decoration. Native picker paint and per-keystroke UI latency are unmeasured. Worker time includes async dispatch, publication and callback. RSS is the process high-water mark and excludes simultaneously live child memory. A Scoper CLI does not exist yet. The empty-editor measurement is a reference for process costs, not a prediction of Lua or Rust startup. The p95 is nearest-rank; the seven-sample tail is the maximum. [Small samples](../validation/linux-baseline.json) · [Large samples](../validation/linux-large.json)

### Correctness findings

On the small run, 14 of 16 concurrent callers succeeded, two received E739 while the other process created the directory, and every published object read back correctly. On the large run, four of four callers succeeded. Cold output varied across independent processes (20 distinct digests in 25 small runs, six in seven large runs). All complete kept rows and both source hashes matched expectations. Treat either failure of determinism or a rejected valid concurrent request as a defect for the new implementation. The baseline driver's `--strict` option enforces both. Ordinary baseline mode reports the known defects and fails on unexpected errors.

On the first native Scoper matrix run, Ubuntu and Windows passed the pinned suite and generated fixture. The macOS reference suite failed with 71 failed assertions. Paths in failure output show the same temp root as `/var/folders/…` and `/private/var/folders/…` across tempname, cwd and buffer names. The repeat uses a physically spelled TMPDIR for the original suite. Preserve this first run as evidence of alias-sensitive behavior. Test distinct logical project identities separately from comparison of editor-returned aliases during extraction. [First native run](https://github.com/abhi-k9/scoper-lua/actions/runs/46229920760)

## Proposed acceptance gates

Run reference and candidate on the same host/filesystem with equivalent fixtures and a warm OS page cache. Compare at least 25 paired samples for release decisions. These budgets are proposed tolerances, not measurements of a candidate.

- Zero differential mismatches for supported membership, complete ordered CDB rows, original bytes, public command/event outcomes and stale-result rejection. The new publisher must pass strict mode. Vary worker scheduling, cancel during startup/read/publication/delivery, and test concurrent CLI-editor writes.
- At 4,096 files, p95 capture ≤0.30 ms, select ≤1.5 ms, captured batch ≤45 ms and warm in-process prepare ≤0.35 ms. The budgets allow roughly 25–35% over the measured reference tails. No synchronous process launch from a row/redraw callback.
- Cold worker p95 ≤175 ms on the small fixture. Start with ≤1.7 s and parent peak RSS ≤130 MiB on the large fixture. Collect 25 large samples and parent-plus-child memory before setting a total memory release limit. Keep cold work off the editor thread.
- Standalone `version --json` process p95 ≤10 ms on this machine is an initial product target. For real scoped file/grep first result, compare both exact-result pipelines including dispatch and decoding. Budget one CLI startup plus 1.25× the reference first-candidate tail, initially about 15–16 ms on the small tree. Measure on native Windows/macOS and local/network disks before imposing machine-independent thresholds.
- Replay real interactive picker queries while typing and switching scope with the same backend on both integrations. Record p50/p95 to first visible *eligible* result, dropped frames and canceled jobs. Proposed gate is ≤1.25× paired original p95, bounded concurrent jobs and zero obsolete results applied. Include an empty-result search and a query whose earliest candidates are all excluded.
