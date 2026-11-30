"""Run the Stage 3b multi-process contract against the built executable."""
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

binary = Path(sys.argv[1]).resolve()
reference = Path(sys.argv[2]).resolve()
with TemporaryDirectory() as tmp:
    base = Path(tmp).resolve()
    root = base / "Project ü"
    root.mkdir()
    legacy = base / "legacy"
    portable = base / "portable"
    env = dict(os.environ, SCOPER_LEGACY_DIR=str(legacy), SCOPER_STATE_DIR=str(portable))

    def call(op, data=None, version=None, expected=0):
        request = dict(protocol=1, op=op, id="state", input=data or {}, project_root=".")
        if version is not None:
            request["if_version"] = version
        run = subprocess.run([binary, "api", "--protocol", "1"], cwd=root, env=env,
                             input=json.dumps(request), capture_output=True, text=True, timeout=20)
        reply = json.loads(run.stdout)
        assert run.returncode == expected and reply["id"] == "state", (op, reply)
        return reply.get("result", reply.get("error"))

    config = root / ".scoper.json"
    config.write_text(json.dumps({"version":1,"settings":{"default_excludes":["build"]},
                                  "scopes":{"src":{"include":["src"]}},"enabled":True}))
    initial = call("state.read")
    assert initial["exists"] is False
    assert initial["state"]["active"] == "src" and not legacy.exists()
    assert call("scope.create", {"name":"dbg"})["state"]["scopes"]["dbg"]["exclude"] == ["build"]
    call("scope.delete", {"name":"dbg"})
    assert call("state.read")["state"]["active"] == "src"
    call("scope.delete", {"name":"src"}, expected=2)
    path = Path(initial["path"])
    key = root.as_posix()
    if os.name == "nt":
        key = key.lower()
    assert path.name == hashlib.sha256(key.encode()).hexdigest()[:16]+".json"
    assert call("project.info")["config"]["settings"]["default_excludes"] == ["build"]
    if os.name == "nt":
        spelling = root.as_posix()
        spelling = spelling[0].lower() + spelling[1:]
        historical = legacy / (hashlib.sha256(spelling.encode()).hexdigest()[:16] + ".json")
        assert path != historical
        path.rename(historical)
        assert Path(call("state.read")["path"]) == historical
        path.write_bytes(historical.read_bytes())
        call("scope.enable", expected=3)
        historical.unlink()
    baseline = call("state.read")
    assert baseline["exists"] is True
    overlay = baseline["state"]
    overlay["extension"] = {"counter":10**25}
    overlay["database_path"] = "debug"
    overlay["scopes"]["src"]["include"].append("include/")
    lock = Path(str(path)+".lock")
    lock.mkdir()
    (lock/"external-owner").touch()
    call("state.replace", {"state":overlay}, baseline["version"], 3)
    (lock/"external-owner").unlink()
    lock.rmdir()
    saved = call("state.replace", {"state":overlay}, baseline["version"])
    assert saved["state"] == overlay
    lossy = dict(overlay, extension={"counter":0})
    saved = call("state.replace", {"state":lossy, "editor_fields_only":True}, saved["version"])
    assert saved["state"]["extension"]["counter"] == 10**25
    stamp = path.stat()
    path.write_bytes(path.read_bytes().replace(b"debug", b"other"))
    os.utime(path, ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
    call("scope.disable", version=saved["version"], expected=3)

    def compete(i):
        req = dict(protocol=1, op="scope.create", project_root=".", if_version=token,
                   input={"name":f"scope{i}"})
        return subprocess.run([binary,"api","--protocol","1"], cwd=root, env=env,
                              input=json.dumps(req),text=True,capture_output=True).returncode

    token = call("state.read")["version"]
    with ThreadPoolExecutor(max_workers=8) as pool:
        outcomes = list(pool.map(compete,range(16)))
    assert sorted(outcomes) == [0]+[3]*15, outcomes
    if os.name != "nt" and os.geteuid() != 0:
        legacy.chmod(0o500)
        try:
            assert call("scope.enable", expected=5)["code"] == "io_error"
        finally:
            legacy.chmod(0o700)
    original = path.read_bytes()
    target = Path(call("state.plan")["target"])
    assert not target.exists()
    target.write_bytes(b"divergent")
    call("state.migrate", expected=3)
    assert target.read_bytes() == b"divergent"
    target.write_bytes(original)  # interrupted after copy, before activation marker
    call("state.migrate")
    assert call("state.migrate")["active"]
    call("state.rollback")
    assert not call("state.rollback")["active"]
    call("state.migrate")
    call("scope.disable")
    assert path.read_bytes() == original and json.loads(target.read_bytes())["extension"] == overlay["extension"]
    call("state.rollback", expected=3)
    config.write_text('{"version":1,"settings":{"executable":"untrusted"}}')
    call("state.read", expected=2)
    config.unlink()
    for malformed, code in [(b"{",5),(b'{"schema_version":2}',4)]:
        target.write_bytes(malformed)
        call("scope.enable",expected=code)
        assert target.read_bytes() == malformed
    subprocess.run(["nvim","--headless","--noplugin","-i","NONE","-u","NONE","-l",
                    Path(__file__).with_name("state_mixed.lua"),reference/"scoper.nvim",
                    binary,base.as_posix()],check=True,timeout=30,
                   env=dict(env,XDG_DATA_HOME=str(base/"nvim-data")))
print("State, migration, simultaneous writers and pinned Neovim checks passed")
