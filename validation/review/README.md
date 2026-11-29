# Linux reference measurements for the Rust review

The source was a clean nvim-config checkout at f08e94ad5bdea6c0bf70db1ff043f2c440eb9b32. The two C++ fixture runs use the existing harness from scoper-lua with its Git history. The new callback, live clangd and picker probes exercise the reference software. The candidate Rust implementation does not yet exist. [Inherited harness and audit](https://github.com/abhi-k9/scoper-lua/tree/fd004d9431ff20af8582de8d74f91838875d820c)

## Reproduction

Use an isolated work directory. Dependencies can all be staged offline. Use Neovim 0.12.6, rg 15.2.0, Python 3.12.14, git, pinned Plenary 74b06c6c75e4eeb3108ec01852001636d85a932b and Telescope 1e1bab730218eaf97fce743be3f56e51075928ac. The live RPC probe used clangd 23.1.0. Tests launch installed executables via argv. The standalone upstream suite fetches Plenary unless preseeded as in the workflow. The host suite installs from the host plugin lockfile on first use. For the host suite only, the first bootstrap logged a MasonUpdate build-hook error. The Scoper integration specs completed.

From the review repo, with these absolute paths set to existing checkouts/executables, run the following commands. The mixed-case placeholders in the environment belong to the caller. The test scripts create disposable projects, data and cache directories.

~~~sh
python validation/baseline.py "$REFERENCE" --units 4096 --runs 25 --pairs 8
python validation/baseline.py "$REFERENCE" --units 32768 --runs 7 --pairs 2
python validation/callbacks.py "$REFERENCE" --peer "$LUA_SCOPER"
nvim --headless --noplugin -i NONE -u NONE -l validation/picker.lua "$REFERENCE/scoper.nvim" "$PLENARY" "$TELESCOPE"
nvim --headless --noplugin -i NONE -u NONE -l validation/clangd.lua "$REFERENCE/scoper.nvim" "$CLANGD"
~~~

Omit the optional peer for a reference-only callback check. To reproduce the peer run, check out scoper-lua at 1a74c8b8bff762e249f61f9b8048333a9f7a6f1e, supply the Linux x86_64 Luvi v2.15.0 regular LuaJIT runtime to its scripts/build.py, and pass the resulting executable to callbacks.py. Its validation/runtime.py can explicitly stage the checksum-verified upstream runtime. Its independent validation/portable.py run here passed 112 differential requests covering 3,696 path decisions. Peer version process median/p95 were 2.34/2.84 ms. [Lua implementation and test driver](https://github.com/abhi-k9/scoper-lua/tree/1a74c8b8bff762e249f61f9b8048333a9f7a6f1e)

## Tests executed

| Linux x86-64 suite | Observed |
|---|---|
| Whole bundled plugin | 398 passed across 25 spec files, zero failures/errors, one native Windows short-path case pending |
| Host Telescope and Neo-tree | 7 and 22 passed, respectively |
| Adjacent host LSP initialization, current-file search, tab/session scope | 1, 7 and 12 passed |
| Two-build C++ oracle | Both input hashes unchanged, complete retained rows (including duplicates, command strings and @response references) equal in order in direct, warm and worker output |
| Cache contention | All 16 small and 4 large concurrent callers succeeded with intact final objects. The prior small run had 2 directory races in 16 callers. Publication still needs strict tests |
| Determinism | 17 byte digests in 25 small cold samples, 6 in 7 large cold samples. Each profile reused one fixture with the same source paths and bytes |
| Real clangd | Four initialized clients across three automatic replacements. Debug → filtered Debug → filtered Release → complete Release produced hover types int, int, double, double. Both builds put their macro in a working-directory-relative response file with a space. Final state retained scope one, selected Release, scoping off. Original rows survived. No query-driver permission granted |
| Repeated real Telescope file/grep pickers | 25 opens per operation, 1,024 C++ files, 512 eligible and 512 excluded. Every result set checked. First eligible manager entry and completion timed, with previews disabled |
| Captured predicate vs subprocess calls | 64 previously unseen, nonexistent paths per batch, 32 eligible. Changed active scope after capture. Also checked conservative directory classification. Compared the same ordered answers from the Linux Lua peer |

The new local runs use glibc 2.41, kernel 6.18.57, four CPUs of cgroup quota. Small samples = 25. Large samples = 7 so nearest-rank p95 there is the maximum. OS page cache may be warm. Times are milliseconds. Parent RSS excludes child processes. Synthetic command lines are short. Machine results vary.

| Operation | 4,096 TUs median / p95 | 32,768 TUs median / max |
|---|---:|---:|
| Empty headless Neovim process | 7.54 / 7.71 | 7.68 / 7.81 |
| Select scope incl. save/event | 0.61 / 0.88 | 0.56 / 0.66 |
| Capture exact query | 0.105 / 0.154 | 0.113 / 0.143 |
| Match all paths through one capture | 23.94 / 26.04 | 181.38 / 189.84 |
| rg files first candidate / total (medians) | 2.47 / 4.68 | 3.09 / 8.45 |
| rg grep first candidate / total (medians) | 2.03 / 8.64 | 2.37 / 105.17 |
| Cold direct CDB prepare | 77.28 / 95.17 | 914.79 / 974.74 |
| Cold worker incl. dispatch and return | 87.90 / 102.62 | 910.38 / 985.90 |
| Warm prepare | 0.118 / 0.163 | 0.131 / 0.157 |
| Parent high-water RSS MiB | 23.06 / 23.06 | 100.93 / 101.19 |

| Interactive workload | Median / p95, ms |
|---|---:|
| 64 in-process membership checks | 0.57 / 1.45 |
| One Lua CLI request carrying 64 paths | 3.88 / 4.64 |
| 64 separate Lua CLI requests, same answers | 205.28 / 232.87 |
| Neovim launches rg --version and collects output | 0.93 / 1.27 |
| Telescope find first eligible entry / completion (p95) | 17.03 / 30.10 |
| Telescope grep first eligible entry / completion (p95) | 6.01 / 36.62 |

Raw measurements are the JSON files beside this report. rg candidate timing omits the exact matcher. Telescope timing includes option construction, subprocess and entry parsing. It measures headless manager availability, which precedes visible screen paint. Callback transport includes caller serialization, process launch, peer compilation, reply decoding and checks. The Lua feature branch itself calls the shared matcher inside Neovim. The process-per-path experiment measures an alternative adapter design.

The existing native matrix previously passed against this source on Linux, Windows and macOS. The first macOS run exposed logical /var and /private/var temp path differences. The rerun used a physically spelled fixture directory. New workflow steps in this branch have only run locally on Linux. Native MSVC, WSL mounts, network shares, GUI frame latency, a full production CDB and aggregate parent+worker RSS still need measurements. [Prior native run](https://github.com/abhi-k9/scoper-lua/actions/runs/46230085803) · [Original macOS failure](https://github.com/abhi-k9/scoper-lua/actions/runs/46229920760)
