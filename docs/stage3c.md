# Compilation database selection and preparation

Stage 3c adds database operations to protocol 1 and an opt-in Rust worker for the pinned Neovim plugin. Build with `cargo build --workspace --locked --release`. Send one request per invocation of `scoper api --protocol 1`. To select a build directory, send this request, then send a second request with the same root, `"op":"database.prepare"` and `"input":{"mode":"filtered"}`.

~~~json
{"protocol":1,"project_root":".","op":"database.select","input":{"path":"cmake-build-debug"}}
~~~

| Operation | Input and result |
|---|---|
| database.list / database.current | Empty object. Reports saved choice, viable matches, effective source, selection reason, configured mode and captured state version. |
| database.select | An exact existing file or directory in input.path. A directory selects its compile_commands.json. Saves the path using the Stage 3b transaction protocol. |
| database.clear | Empty object. Removes the personal build choice and resumes configured selection or discovery. |
| database.prepare | Empty object uses the captured project mode and active scope. An optional mode and optional matcher snapshot apply to this request. Returns the effective directory and state version. A generated object also has digest, source_generation, kept and total fields. |

The saved selection takes priority over .scoper.json settings.compilation_database.path. database.list also reports the other discovered builds when a selection is saved. A configured false disables automatic selection. An ordered candidates list selects the first viable match. Otherwise discovery checks the project root, build, out and immediate cmake-build-* directories. Multiple matches require an explicit choice. Default discovery reads at most 4,097 directory entries to detect exceeding the 4,096-entry limit and considers at most 256 candidates.

Disabled and native modes return a null managed directory. The CLI defaults to disabled when no mode is configured. Selected mode exposes the complete database. Filtered mode uses the active scope when enabled and nonempty. Disabling it restores the complete selected database. An alternate source filename requires a full canonical copy even when filtering is off. Selecting a build only edits database_path. Snapshot overrides and preparation are read-only operations on project state.

The worker validates each object, including rejected rows, and frames retained object bytes in their original order. It retains duplicate rows, numeric spelling, additional fields, response-file references and command representation. A relative file is evaluated against its working directory. A relocated object requires a native absolute working directory. Ambiguous or foreign paths need a database generated for the target environment. Scoper treats command strings and argv as data. The editor owns clangd startup, flags, query-driver permissions and fallback on preparation errors.

## Publication and cancellation

Set SCOPER_CACHE_DIR to an absolute private local directory to override the default. Linux uses XDG_CACHE_HOME/scoper or ~/.cache/scoper, macOS uses ~/Library/Caches/Scoper and Windows uses %LOCALAPPDATA%/Scoper/cache. The worker stages complete output in this cache, syncs it, and publishes objects/{sha256}/compile_commands.json with an atomic no-clobber operation. It verifies any existing object before reuse. An invalid existing object returns cache_corrupt. Stop consumers before moving a damaged object aside for regeneration.

The worker streams and validates a single row at a time with a 16 MiB per-row limit. It checks the opened file identity, size and modification time, Unix change time where available, and verifies a second read against the original source digest before publication. The returned generation identifies the captured bytes. Consumers must still check their own request, state version and source generation before applying a result. A later request can legitimately select a different source. Terminating the child may leave a temporary file or an unreferenced complete object. It cannot update a project selection or overwrite another object.

Each standalone prepare request revalidates its source and uses immutable objects. The Neovim integration retains the pinned host's inexpensive metadata check for interactive warm requests. Treat the cache and its parent directories as trusted per-user storage. Formatting changes within retained rows can produce a new digest. UTF-8 paths and local filesystem atomic publication are the supported contract here.

## Try the Neovim cold worker

Add this repository's adapters/neovim directory and the pinned Scoper plugin to runtimepath. Install the worker from trusted local configuration with an absolute path to the built library. Use the platform's libscoper_nvim.so, libscoper_nvim.dylib or scoper_nvim.dll.

~~~lua
local restore = require("scoper.database_worker").install("/absolute/path/to/libscoper_nvim.so")
-- Call restore() to return future jobs to the bundled worker.
~~~

The editor still captures the job, runs its trusted resolver, owns its cancellation timeout, checks context and source generation before delivery, and handles clangd restart. Its headless child loads the same Rust implementation as the CLI. The child returns the pinned plugin's result shape and publishes a best-effort warm metadata hint under a writer lock. A killed hint writer can leave .scoper-native-meta.lock. After verifying the owner has exited, remove the lock to resume hint updates. Synchronous legacy entry points still use the installed plugin during this opt-in milestone.

## Validation and timing

The native matrix runs Rust tests, a 16-process publication race, a read-only original, replacement while reading, cancellation, tampered objects, malformed rejected rows, empty results, large numbers and response-file operands. An injected full-output-device failure exercises the serializer error path. A Neovim fixture checks cold-worker parity and warm reuse, then corrupts a metadata digest and checks recovery. The real Linux clangd probe checks Debug and Release hover types across four client lifetimes with synchronous cold fallback disabled.

The Linux measurement interleaved 25 runs of each worker on each project. Every run checked the ordered output against the same fixture and the original database hash after the series. Times are milliseconds.

| Source rows | Kept | Worker | Cold median | Cold p95 | Warm median | Warm p95 |
|---:|---:|---|---:|---:|---:|---:|
| 8,192 | 3,072 | Pinned Lua | 181.08 | 261.37 | 0.284 | 0.408 |
| 8,192 | 3,072 | Rust | 36.66 | 49.30 | 0.254 | 0.352 |
| 65,536 | 24,576 | Pinned Lua | 1,744.33 | 2,006.32 | 0.289 | 0.422 |
| 65,536 | 24,576 | Rust | 172.12 | 214.15 | 0.255 | 0.730 |

Cold p95 met both provisional budgets. The existing warm path exceeded the 0.21 ms target for both workers on this host, with a higher large-fixture p95 for Rust. Warm latency remains a release gate. These measurements cover local Linux storage. WSL, network shares, power-loss durability and release-platform latency remain open. [Small samples](../validation/stage3c/linux-8192.json) · [Large samples](../validation/stage3c/linux-65536.json)

In three separate Linux memory runs on the 65,536-row fixture, the highest sampled aggregate RSS was 20.0 MiB for the native pipeline and 120.6 MiB for the pinned pipeline. The sampler sums the editor and child processes, counting shared pages in both, and can miss peaks between samples. Set SCOPER_SAMPLE_RSS=1 when running the benchmark on Linux to reproduce it. [Memory samples](../validation/stage3c/linux-memory.json)

Reproduce with `python validation/database.py target/release/scoper` and `python validation/database_bench.py /path/to/nvim-config target/release/libscoper_nvim.so 32768 25` using Neovim 0.12.6 and the audited nvim-config revision.
