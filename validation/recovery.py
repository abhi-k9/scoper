"""Exercise recovery through the public protocol against a real mixed-writer store."""
import json
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from tempfile import TemporaryDirectory

cli = [str(Path(sys.argv[1]).resolve()), "api", "--protocol", "1"]
with TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    env = dict(os.environ, SCOPER_STATE_DIR=str(root / "state"),
               SCOPER_LEGACY_DIR=str(root / "legacy"))

    def call(op, token=None, data=None, **kwargs):
        req = dict(protocol=1, project_root=str(root), op=op, input=data or {})
        if token is not None:
            req["if_version"] = token
        proc = subprocess.run(cli, env=env, input=json.dumps(req), text=True,
                              capture_output=True, timeout=20, **kwargs)
        reply = json.loads(proc.stdout)
        assert reply["ok"] == (proc.returncode == 0), reply
        return reply.get("result", reply.get("error"))

    def plan():
        return call("state.recovery-plan")

    path = Path(call("state.read")["path"])
    path.parent.mkdir()
    backups = lambda: set(path.parent.glob(path.name + ".corrupt-*"))
    assert plan()["code"] == "state_conflict"
    for broken in (b"", b"[null]", b"{truncated", b'{"schema_version":1,"enabled":"yes",'
                   b'"extension":123456789012345678901234,"active":"missing","scopes":'
                   b'{"src":{"include":["ok",false],"exclude":null,"opaque":true}}}'):
        path.write_bytes(broken)
        previous = backups()
        assert call("state.read")["code"] == "corrupt_state"
        token = plan()["version"]
        assert previous == backups() and path.read_bytes() == broken
        assert call("state.recover")["code"] == "invalid_input"
        path.write_bytes(b"[] ")
        assert call("state.recover", token)["code"] == "state_conflict"
        path.write_bytes(broken)
        with ThreadPoolExecutor(max_workers=6) as pool:
            results = list(pool.map(lambda _: call("state.recover", token), range(12)))
        winners = [r for r in results if "backup" in r]
        assert len(winners) == 1, results
        assert all(r.get("code") in (None, "state_busy", "state_conflict") for r in results)
        saved = winners[0]
        backup = Path(saved["backup"])
        assert backups() - previous == {backup} and backup.read_bytes() == broken
        snapshot = call("state.read")
        assert snapshot["state"] == saved["state"] and snapshot["version"] == saved["version"]
        if b"extension" in broken:
            assert snapshot["state"]["active"] == "src"
            assert snapshot["state"]["extension"] == 123456789012345678901234
            assert snapshot["state"]["scopes"]["src"] == dict(include=["ok"], exclude=[], opaque=True)
        assert plan()["code"] == "state_conflict"

    path.write_bytes(b"[]")
    stale = plan()["version"]
    path.write_bytes(b'{"schema_version":2}')
    previous = backups()
    assert plan()["code"] == "unsupported_schema"
    assert call("state.recover", stale)["code"] in ("state_conflict", "unsupported_schema")
    assert backups() == previous and path.read_bytes() == b'{"schema_version":2}'

    for unsafe_bytes in (b'{"broken": , "schema_version":2}', b'{"schema_version":2,'):
        path.write_bytes(unsafe_bytes)
        assert plan()["code"] == "corrupt_state"
        assert previous == backups() and path.read_bytes() == unsafe_bytes

    if sys.platform == "linux":
        import resource
        import signal

        def deny_backup_write():
            signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
            resource.setrlimit(resource.RLIMIT_FSIZE, (1, 1))

        path.write_bytes(b"[null]")
        assert call("state.recover", plan()["version"], preexec_fn=deny_backup_write)["code"] == "io_error"
        assert path.read_bytes() == b"[null]" and previous == backups()
print("Guarded recovery passed")
