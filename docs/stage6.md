# Stage 6 recovery and rollout review

The Rust backend remains opt-in. Install the CLI and library from the same locked release build or native CI archive. Independent CLI clients and the embedded editor use the same state version, lock order and recovery implementation. The private synchronous library interface is intended for trusted local storage. Other editors can use the protocol-v1 subprocess interface.

## Recovery checks

The public contract exercises a zero-byte store, arrays, truncated text, malformed v1 fields, unknown extension numbers, stale tokens, competing repair processes and forced rereads. A Linux file-size limit makes an actual backup write fail. No replacement is admitted in that case. Unknown schemas and ambiguous partial objects remain blocked. The adapter passes trusted editor defaults and reports the backup path. See [state recovery](stage3b.md).

The database fixture tests truncated output, a same-size edit, twelve competing repairs, a read-only input, and source replacement and cancellation during generation. On Unix it also tests a symlink, a hard link to the source, and a live foreign repair lock. A stalled lock returns retryable `cache_busy` after two seconds. The normal warm editor path still relies on the host’s source/output stamps. See [database preparation](stage3c.md).

## Forced-Rust Linux comparison

The pre-change host was ee2ff850 and the core was 4629fb6a. Both complete suites used Neovim 0.12.6, with backend selection asserted in the standalone minimal init and the host setup. The default Lua suite continues to run separately in host CI.

| Suite | Passed | Failed | Pending |
|---|---:|---:|---:|
| Stage 5 standalone | 367 | 34 | 1 |
| Stage 6 standalone | 376 | 25 | 1 |
| Stage 6 host configuration | 622 | 0 | 4 |

Nine previously failing cases pass. They cover zero bytes, arrays and empty objects, two classes of malformed fields, distinct backups, future-schema blocking followed by forced reload, truncated and same-size database damage, and the cache creation diagnostic. The four pending host cases in this environment require native Windows paths, fd or StyLua in the editor profile.

Of the 25 remaining standalone failures, eight force Windows behavior by replacing Lua APIs on Linux. Fifteen replace Lua I/O, publication or worker callbacks to inject failures or interleavings. Core tests exercise real concurrent writers and failure paths, but these 23 host fixtures still need portable equivalents before cutover. Two cases exercise genuine policy differences.

- The Rust digest addresses the bytes of the retained rows, preserving exact numeric spelling and opaque fields. Lua sorts object keys. Equivalent JSON with different key order can have different Rust cache paths.
- A terminated state writer can leave its owner-marked lock. The Rust writer reports it as busy for manual inspection. The Lua writer may reclaim a same-host lock after checking the owner's PID. Reclaiming safely across PID namespaces and mixed clients needs a separate locking decision.

## Latency

Each column is nearest-rank p95 in milliseconds over 25 fresh Linux editors per backend with alternating order, 256 paths and 512 database rows per build. Each sample validates the output of the synchronous, warm and background operations. Each Rust transport has its own paired Lua control.

| Operation | Lua control | Rust CLI state calls | Lua control | Rust embedded state calls |
|---|---:|---:|---:|---:|
| Scope switch and publication | 1.973 | 8.217 | 1.540 | 2.058 |
| Warm database preparation | 0.615 | 0.420 | 0.679 | 0.456 |

Run `python validation/paired.py /path/to/host /path/to/scoper /path/to/library` to reproduce the comparison for an installed pair. The separate-process cost warranted reusing the matched library for local state transactions. Earlier libraries continue to use the CLI. Errors from an attempted write are returned directly so the adapter never replays an uncertain transaction.

The 0.21 ms warm preparation target remains open. The host reads the advisory manifest and checks file stamps before returning a warm hit. Further work belongs in that path and in displayed-picker timing. These Linux figures do not establish interactive latency on other systems. Use the native matrix results for installation and correctness on each tested platform.
