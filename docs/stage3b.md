# Portable project state

Run `scoper api --protocol 1` with one JSON document on stdin. Read a snapshot with this request.

~~~json
{"protocol":1,"id":"read1","project_root":".","op":"state.read","input":{}}
~~~

The result includes the normalized root, state path, full state, an `exists` flag captured with the bytes, and an opaque version. A relative root resolves against the subprocess cwd. In Neovim capture the global cwd with `vim.fn.getcwd(-1,-1)`, apply the trusted project-root callback there, and pass the resulting root explicitly. The state backend is opt-in. The installed editor continues to use its existing store.

| Operation | Input and behavior |
|---|---|
| project.info | Empty object. Returns the validated project document, root, effective state path and migration status. |
| scope.create, scope.select, scope.delete | Object containing a name. Creation selects the new scope. Deleting the last scope fails. |
| scope.enable, scope.disable, scope.toggle | Empty object. Toggle requires the top-level if_version from the previous read. |
| state.replace | Supply the complete edited document as input.state and the original if_version. Use for batched include, exclude and build-choice edits. Editors can pass `input.editor_fields_only: true` to retain opaque document and scope extensions from the versioned source, including arbitrary-precision numbers. |
| state.recovery-plan | Inspect a damaged store with an empty input object. Returns the effective path and an opaque version for the exact bytes, project configuration and migration state. |
| state.recover | Supply the plan’s top-level `if_version`. Optional `input.defaults` supplies the editor’s validated machine-local seed. Returns `path`, `exists`, `state`, the new `version` and the absolute `backup` path. |
| state.plan, state.migrate, state.rollback | Empty object. Plan returns the source, destination, current activation status, version and whether the destination is absent or identical. |

A successful state mutation returns state, version and persisted. A stale precondition or occupied lock returns exit 3. Keep a failed edit and its original version in the editor. After a busy or transient I/O failure retry the same overlay with that version. After a conflict, read the current snapshot, reconcile both edits explicitly, then use its version. A lost subprocess response requires a fresh read before retry. Schema failures return exit 4 and corrupt state returns exit 5. A malformed v1 document requires explicit repair. Missing schema_version is accepted for an otherwise valid legacy state.

## Recovering a damaged store

After a `corrupt_state` read, request `state.recovery-plan`, then submit `state.recover` with the returned token. Both capabilities appear in `version --json`. The transaction acquires the same locks as an ordinary writer, syncs and verifies a unique sibling `.corrupt-*` backup, rechecks the source bytes and atomically installs a valid document. An occupied lock or superseded plan requires a fresh read. If a backup fails, the original stays in place. Keep the returned backup for inspection or manual restoration with clients closed.

An empty file, unreadable JSON text such as `{ not json`, or a top-level array recovers to the project or supplied editor defaults. An empty JSON object represents an uninitialized legacy store. For malformed v1 fields, Scoper retains useful scope entries, string patterns and opaque extensions, including large numbers. Unknown schema versions, partly parsed objects whose schema cannot be established, oversized stores and I/O errors require manual attention. An ordinary state read performs no repair.

## Store selection and migration

Use the same absolute SCOPER_STATE_DIR across clients, or use the platform default. Linux uses XDG_STATE_HOME/scoper with a ~/.local/state fallback, macOS uses ~/Library/Application Support/Scoper/state and Windows uses %LOCALAPPDATA%/Scoper/state. Choose a private local directory. While running older Neovim installations, set SCOPER_LEGACY_DIR to the same absolute `stdpath("data") .. "/scoper"` directory for every portable client. State operations then use the existing legacy document. Project .scoper.json settings seed missing state and default excludes for new scopes. Personal edits and saved database selection live in the state document.

1. Read state and run state.plan. Supply the same project root spelling the editor used, especially for historical Windows hashes. Resolve duplicate legacy filenames or a divergent destination manually.
2. Close old editors before cutover and keep both directory settings fixed through verification. Older plugins cannot follow a migration marker. Send state.migrate with the plan's version. Scoper locks both stores in destination-first order, copies and verifies the original bytes, then atomically publishes an activation marker. An identical copy left before activation can be reused. Retain the source as a backup.
3. Read state again and verify the active path. Portable-only sessions can omit SCOPER_LEGACY_DIR after activation. For rollback, restore that setting first. state.rollback checks both files against the imported bytes and switches the marker back. If either file has changed, export and reconcile the edits before switching. The destination copy is retained.

The Rust writer uses the legacy owner-marked lock directory, a private same-directory temporary file, a file sync and atomic replacement. A terminated writer can leave a lock. Inspect its owner and verify that process has exited on the owning host before removing it. An elapsed timeout alone never authorizes removal. The guarantees cover atomic visibility on local filesystems. Power-loss durability of directory entries, network filesystems and WSL mounts require separate validation.

### Recover a lock left by a terminated writer

1. Read the exact lock directory from the `state_busy` error. With a legacy store configured, a transaction can own both portable and legacy locks. Inspect each separately.
2. Inspect the single `owner-<host-hash>-<pid>-<sequence>` entry. For a Rust owner, the host hash is the first 16 lowercase hex digits of SHA-256 over the OS hostname bytes. Use the PID on the originating machine and in the writer’s PID namespace. Hostname matches, PID age and lock timestamps alone cannot establish ownership. If the owner is unknown, coordinate with the other clients before proceeding.
3. Stop all Scoper writers sharing these directories, including editors and CLI jobs, and keep them stopped through recovery. Verify the original owner has exited. Rename only its exact lock directory to an unused sibling name such as `<hash>.json.lock.abandoned-1`. Keep the marker and the JSON store for inspection. Treat unexpected contents as a reason to investigate.
4. With one client, read the store again, reconcile any pending edit against that snapshot and retry the write. Resume the other clients after the write succeeds.

State files are limited to 16 MiB and project config and protocol requests to 1 MiB. Large stores can use named mutations even when a whole-document request would exceed the limit. The state protocol accepts UTF-8 paths. Picker, clangd and trusted machine-local configuration still belong to their existing integrations. Compilation database publication is Stage 3c.

Run `python validation/state.py target/debug/scoper /path/to/pinned/nvim-config` after building with Cargo. The fixture checks the pinned Neovim writer, stale content with identical timestamps, 16 competing CLI writers, failure/retry of an editor overlay, unsupported schemas, migration replay and rollback after an edit. The matrix runs the same fixture against native release binaries.
