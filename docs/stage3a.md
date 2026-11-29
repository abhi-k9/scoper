# Stage 3a · Rust matcher and Neovim loading spike

The Rust library compiles a scope snapshot into a file predicate and a conservative directory predicate. It also discovers the existing search roots for that snapshot. The CLI and the opt-in Neovim module call the same implementation. The installed nvim-config plugin still owns scope state, interactive commands and clangd. This branch contains no migration or host configuration change.

## Build and try it

Use Rust 1.100.1 (the tested toolchain). From the repository root run:

~~~sh
cargo test --workspace --locked
cargo build --workspace --release --locked
target/release/scoper version --json
~~~

A build from a populated Cargo cache can add --offline. A first build needs the dependency sources. Cargo.lock pins them. The CLI runs independently of Neovim and requires no runtime downloads.

Pass one JSON document to standard input of `scoper api --protocol 1`. For example, this request works on Unix without creating either file. On Windows pass an absolute drive or UNC project root.

~~~json
{"protocol":1,"id":"demo","op":"scope.match","project_root":"/work/repo","input":{"snapshot":{"enabled":true,"definition":{"include":["src/**/*.cpp"],"exclude":["generated"]}},"paths":["src/future.cpp","src/generated/a.cpp"]}}
~~~

~~~json
{"protocol":1,"id":"demo","ok":true,"result":{"matches":[true,false]}}
~~~

Use scope.query with the same snapshot, omitting paths, for roots, restricted, missing and excludes. Restricted queries with zero roots retain their restriction. The consumer must refuse an unbounded search. scope.excluded_directory takes paths and returns true for each directory that can be safely excluded. Each request has a 1 MiB input cap. Oversized or malformed requests return a JSON error and exit 2. This spike accepts UTF-8 path strings. The byte-valued file-stream protocol and state/search/database commands belong to later stages.

To try the private adapter, add the repository's adapters/neovim directory to Neovim's runtimepath. Load an explicit absolute path to the appropriate release artifact in the same installation. The table returned by compile holds a snapshot. Its functions can be retained independently of that table.

~~~lua
local compile = require("scoper.native").load("/absolute/install/libscoper_nvim.so")
local captured = compile("/work/repo", {
  enabled = true,
  definition = { include = { "src/**/*.cpp" }, exclude = { "generated" } },
})
assert(captured.matches("src/new.cpp"))
assert(captured.excluded_directory("/work/repo/docs"))
~~~

The private ABI is version 1. The wrapper checks it before loading a snapshot and uses a LuaJIT finalizer to release the immutable Rust handle. The distribution filenames are libscoper_nvim.so on Linux, libscoper_nvim.dylib on macOS and scoper_nvim.dll on Windows. This adapter is opt-in and requires a LuaJIT-enabled Neovim.

## Compatibility evidence

The comparison target is nvim-config at f08e94ad5bdea6c0bf70db1ff043f2c440eb9b32 and Neovim 0.12.6. A direct comparison with the Rust globset 0.4 line exposed differences. For example, Neovim matches Å.h against [À-ž].*, treats [] as a literal and rejects both {a} and abc**d as globs. The tested globset configuration disagreed on all four. The Rust spike implements these rules directly, including the reference byte semantics of ? and negated classes. Brace expansion is bounded to 256 alternatives per pattern with a cumulative compilation budget of 4 MiB per snapshot. An invalid legacy include retains its literal path-prefix behavior. Invalid excludes and excessive expansion report an error. The reference emits a warning for an invalid include. The spike does not yet expose this warning through the API.

On Linux x86-64 the executable passed **198 differential requests** covering 66 captured scopes, **5,016 file decisions**, **5,016 directory decisions** and 66 query plans. The same oracle checked both in-process predicates, kept an old predicate across other captures and forced Lua GC. Cases include overlapping external includes in both orders, files that do not exist, a symlinked root, Unicode ranges, malformed literal include names, and glob components removed by lexical normalization. Five Rust unit tests also exercised forced Windows path rules. The commands, picker-query and state-contract specs from the reference plugin passed **33 cases** with the native callbacks injected in the test process. State transitions themselves still ran in Lua.

The Rust release build, unit tests and Clippy ran on Linux. cargo check succeeded for x86_64-pc-windows-gnu and aarch64-apple-darwin. These are cross-target type checks. The GitHub Actions matrix builds and loads the actual CLI/module pair on Linux, Windows and macOS and invokes the pinned Neovim oracle. Native macOS and Windows jobs await publication. On Windows the differential driver attempts to obtain a real short spelling when the volume permits it. WSL, network shares and non-UTF-8 paths remain open.

## Measured performance

Paired samples alternate which implementation runs first inside the same editor. Each 4,096-path batch must accept 1,536 files. The picker run opens actual Telescope file and grep requests on a 1,024-file project and checks all 512 eligible results for each invocation. Times below are median / nearest-rank p95 over 25 samples, in milliseconds.

| Linux x86-64 operation | Lua reference | Rust in Neovim |
|---|---:|---:|
| Capture matcher | 0.028 / 0.084 | 0.016 / 0.061 |
| Match 4,096 paths | 21.88 / 23.43 | 1.90 / 1.99 |
| Telescope find, first eligible manager entry | 11.99 / 16.03 | 10.61 / 13.26 |
| Telescope grep, first eligible manager entry | 4.74 / 8.48 | 4.75 / 6.49 |
| Telescope find, all results | 18.26 / 19.62 | 16.55 / 18.02 |
| Telescope grep, all results | 32.69 / 36.84 | 29.90 / 32.23 |

A preliminary unpaired Rust run recorded 17.11 ms p95 to the first eligible grep result, above the 7.52 ms initial budget. The paired run met the budget. Treat this tail as variable until repeated on release hardware. These tests measure headless manager entries. Visible frame latency and rapid retyping/cancellation remain separate checks. The release CLI's version probe was below 1 ms p95 in the reported Linux differential run. [Matcher samples](../validation/stage3a/linux-matcher.json) · [Paired picker samples](../validation/stage3a/linux-picker.json) · [Initial unpaired run](../validation/stage3a/linux-picker-unpaired.json)

## Reproduction and exit gate

Use existing clean checkouts of the pinned reference and Plenary at 74b06c6c75e4eeb3108ec01852001636d85a932b. For the picker benchmark supply Telescope at 1e1bab730218eaf97fce743be3f56e51075928ac and rg. The variables below are absolute paths. Set ADAPTER to this repository's adapters/neovim and LIBRARY to its built shared library. Keep an isolated XDG environment for headless runs.

~~~sh
python validation/portable.py target/release/scoper "$REFERENCE" --library "$LIBRARY"
nvim --headless --noplugin -i NONE -u NONE -l validation/native_spec.lua "$REFERENCE/scoper.nvim" "$PLENARY" "$ADAPTER" "$LIBRARY" picker_query
nvim --headless --noplugin -i NONE -u NONE -l validation/matcher_bench.lua "$REFERENCE/scoper.nvim" "$ADAPTER" "$LIBRARY"
nvim --headless --noplugin -i NONE -u NONE -l validation/picker.lua "$REFERENCE/scoper.nvim" "$PLENARY" "$TELESCOPE" "$ADAPTER" "$LIBRARY"
~~~

Stage 3a remains open for native Windows/macOS execution and review of the compatibility and packaging results. Stage 3b covers state storage and mixed-version writers. Stage 3c covers compilation database publication. The current release gates remain in the implementation plan. [Rollout and acceptance thresholds](rollout.md)
