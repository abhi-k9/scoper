"""Check that the editor transaction ABI and a separate CLI share one store."""
import ctypes
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

cli = Path(sys.argv[1]).resolve()
lib = ctypes.CDLL(str(Path(sys.argv[2]).resolve()))
lib.scoper_state_v1.argtypes = (ctypes.c_char_p, ctypes.c_size_t)
lib.scoper_state_v1.restype = ctypes.c_void_p
lib.scoper_state_free_v1.argtypes = [ctypes.c_void_p]
lib.scoper_state_free_v1.restype = None
with TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    os.environ["SCOPER_STATE_DIR"] = str(root / "portable")
    legacy = str(root / "editor data")
    env = dict(os.environ, SCOPER_LEGACY_DIR=legacy)

    def native(op, data=None, token=None):
        body = dict(project_root=str(root), legacy_dir=legacy, op=op, input=data or {},
                    if_version=token)
        raw = json.dumps(body).encode()
        ptr = lib.scoper_state_v1(raw, len(raw))
        assert ptr
        try:
            return json.loads(ctypes.string_at(ptr))
        finally:
            lib.scoper_state_free_v1(ptr)

    def process(op, data=None):
        req = dict(protocol=1, project_root=str(root), op=op, input=data or {})
        run = subprocess.run([cli, "api", "--protocol", "1"], env=env, input=json.dumps(req),
                             capture_output=True, text=True, check=True, timeout=10)
        return json.loads(run.stdout)["result"]

    first = native("state.read")["result"]
    assert first == process("state.read")
    state = first["state"]
    state["extension"] = 10**70
    saved = native("state.replace", {"state": state}, first["version"])["result"]
    assert process("state.read")["version"] == saved["version"]
    process("scope.create", {"name": "external"})
    assert native("state.replace", {"state": state}, saved["version"])["error"]["code"] == "state_conflict"
    assert native("state.read")["result"] == process("state.read")
    path = Path(first["path"])
    path.write_bytes(b"[]")
    plan = process("state.recovery-plan")
    result = native("state.recover", token=plan["version"])["result"]
    assert result["version"] == process("state.read")["version"]
    assert Path(result["backup"]).read_bytes() == b"[]"
    assert native("scope.create")["error"]["code"] == "unsupported_operation"
print("Embedded and standalone transactions share versions, backups and conflict detection")
