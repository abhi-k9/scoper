# Scoper standalone CLI

Extract the archive for your OS and CPU and run the included scoper executable. On Windows use scoper.exe. Search uses the ripgrep traversal, regex and search libraries linked into the executable. No network connection, external rg, compiler or editor is required at runtime. Use the supplied .sha256 file to verify the archive before extraction. On Windows use Get-FileHash; on Linux use sha256sum and on macOS use shasum -a 256.

## A terminal workflow

~~~sh
scoper scope create render
scoper include add -- 'src/render/**' 'include/render/**'
scoper exclude add -- generated
scoper scope enable
scoper files --null | fzf --read0 --print0
scoper grep -F -e 'Surface'
scoper database select 'build/Debug'
scoper database prepare --mode filtered --json
~~~

The default root is the invoking process's working directory. Pass --project-root PATH to target another project. Quote each glob as one operand. Use -- before dash-prefixed operands. Includes accept literal or glob paths and deduplicate normalized absolute identities. Excludes use the compiled scope grammar. A pattern batch commits atomically and returns one outcome per operand. Missing include paths are retained. The shell controls environment-variable expansion.

| Command | Purpose |
|---|---|
| project root / info, status, doctor | Inspect the effective root, project document, active state and build selection. |
| scope list / show [NAME] / create NAME / select NAME / delete NAME | Manage named scopes. Create selects the new scope. |
| scope enable / disable / toggle | Set scope filtering. Toggle requires --if-version TOKEN from state read --json. |
| include or exclude, followed by list / add / remove / clear | Edit the active scope. Add and remove take one or more operands. Clear empties the selected list. |
| files, grep [-F] -e PATTERN | List files or search matching lines. Grep also accepts a positional pattern. Smart case applies to both regex and literal matching. |
| database list / current / select PATH / clear / prepare | Discover, select or prepare a database. Prepare accepts --mode disabled, native, selected or filtered. |
| lsp info / clangd-config | Inspect selection or obtain preparation details and an argv delta for the editor. |
| config show / export, cache info | Read the project document, print a validated project seed from the current scopes, or locate the cache. Export writes JSON to stdout. |
| state read / plan / migrate / rollback | Read the store version or perform explicit migration with SCOPER_LEGACY_DIR configured. Use plan before migration. |
| completion SHELL | Generate completion scripts for bash, fish, powershell or zsh. Copies for those shells are included in the archive. |
| version --json, api --protocol 1 | Discover supported operations and execute a single versioned JSON request from stdin. |

Use --help on any command for its accepted options. In PowerShell, pass each operand as a separate argument. In cmd.exe use double quotes around paths with spaces. For long lists or literal text that is difficult to quote, call the stdin API with an argv array.

## Discovery and search behavior

Each search captures one state version, scope and set of roots before traversal. A restricted scope with no usable root fails with missing_source. Individual missing roots are skipped if other roots exist. The same exact matcher filters discovered files and grep hits. Overlapping explicit roots produce each lexical path once. Different symlink spellings remain distinct. Files defaults to including hidden entries and following symlinks. Grep skips hidden entries and directory symlinks by default, uses Git and ignore-file rules, and stops searching a file when binary NUL detection triggers. Both exclude .git directory entries. Explicit file roots can select ignored or hidden files. Use --hidden, --no-hidden, --follow, --no-follow and --no-ignore to control traversal. Ignore-file and traversal errors fail the request.

Paths under the project root are relative. External paths are absolute. Plain files output is newline-delimited; files --null preserves filename bytes and terminates each path with NUL. Prefer --null when filenames might contain newlines. Human grep emits path, one-based line number and text. The JSON formats also include one-based byte_column and zero-based, end-exclusive byte spans on the line. Text omits the line terminator. Undecodable Unix filenames or line text use an object with an RFC 4648 base64 bytes field. Native Windows paths must be representable as UTF-8. Project roots and persisted patterns use UTF-8.

## Machine contract v1

Use --json for a single protocol-v1 envelope on stdout. Success has ok=true and result. A handled error has ok=false and error containing code and message. Search results include count, items and store_version. One-shot search output stages records in a temporary file so a traversal error can return a single error envelope. For large results use --jsonl. A stream starts with a protocol header containing root and store_version, emits file or match records in traversal order and ends with a summary containing count. A handled error emits a terminal error record. A parse or setup error can precede the header. A missing terminal record means the stream is incomplete.

Reading slowly applies backpressure directly to the search loop. Closing the pipe stops the scan at its next write. Terminating Scoper cancels an active search, including a traversal without matches, using the platform process-termination mechanism. There is no child search process to clean up. Forced termination may leave no final record. Grep bounds its line buffer at 16 MiB and match spans at 65,536 per line.

Exit 0 means success, including an empty file list. Exit 1 indicates a complete grep with no matches. Exit 2 covers usage, invalid requests and unsupported protocol. Exit 3 covers stale versions and busy writers. Exit 4 covers missing sources, unsupported schema and unavailable preparation. Exit 5 covers I/O and corrupt data. A terminated process also has a platform-specific signal or termination status. Human errors go to stderr; machine errors use stdout.

The stdin API consumes one UTF-8 request up to 1 MiB. It echoes the optional string id. version --json advertises JSON API operations in capabilities and streaming terminal commands in stream_commands. Matcher path arrays accept strings or base64 byte objects on Unix. Scope definition and settings schemas remain independently versioned. An example atomic request is:

~~~json
{"protocol":1,"id":"edit-1","project_root":".","op":"include.add","input":{"items":["src/render/**","include/render/**"]}}
~~~

State-derived writes can carry a top-level if_version, also available as --if-version on terminal commands. If the caller loses a mutation response, read state before retrying. The state and database guides cover store selection, migration and native worker integration.

## Building and packaging

From a source checkout run cargo build --release --workspace --locked. Populate the dependency cache with cargo fetch --locked on the build machine, or provision equivalent vendored sources. A build with the sources already available accepts --offline. Run python packaging/archive.py target/release/scoper dist (use scoper.exe on Windows) to create the native CLI archive, checksum, completions and third-party notices. The CI artifact for each runner contains these files. For Neovim, add `--library target/release/libscoper_nvim.so` to package both artifacts from the same build. Use `libscoper_nvim.dylib` on macOS or `scoper_nvim.dll` on Windows. The native CI archives include both files and a `native.json` inventory with the build checkout, target, protocol, ABI and individual SHA-256 values. Verify the archive checksum from your trusted build, extract it, then set `scoper.backend.mode = "rust"` and absolute `executable` and `library` paths in the host’s machine-local configuration. Restart Neovim and inspect `require("scoper.backend").name`. Use `mode = "legacy"` and restart to return to Lua. Runtime installation requires no network. CI exercises the extracted pair against the pinned Stage 5 host, including missing and incompatible artifacts.

### Local Linux measurements

On a 4,096-file fixture, the active scope selected 2,048 single-line files under one included directory. Each of 25 release-binary runs validated its output count. Median / p95 wall time including process startup was 2.63 / 3.78 ms for version --json, 7.06 / 9.06 ms for files --null, and 37.96 / 60.23 ms for literal grep with 2,048 matching lines. Filesystem caching and storage affect these numbers. The archive contract tests cover behavior on all three native CI platforms.
