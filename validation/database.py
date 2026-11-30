"""Native end-to-end database selection, publication and failure checks."""
import hashlib
import json
import os
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import time

exe = Path(sys.argv[1]).resolve()
name = "compile_commands.json"


def exercise(base):
    root = base / "project ü"
    debug, release = (root / ("cmake-build-" + build) for build in ("dbg", "opt"))
    for directory in (debug, release):
        directory.mkdir(parents=True)
    cache = base / "cache"
    env = dict(os.environ, SCOPER_CACHE_DIR=str(cache), SCOPER_STATE_DIR=str(base/"state"))
    env.pop("SCOPER_LEGACY_DIR", None)
    cli = [exe, "api", "--protocol", "1"]

    def request(op, data):
        return json.dumps(dict(protocol=1, id="db", op=op, project_root=str(root), input=data)).encode()

    def call(op, data=None, code=0):
        proc = subprocess.run(cli, env=env, input=request(op, data or {}), capture_output=True, timeout=45)
        assert proc.returncode == code, (proc.stdout, proc.stderr, code)
        reply = json.loads(proc.stdout)
        assert reply["id"] == "db"
        return reply.get("result", reply.get("error"))

    def prepare(**opts):
        return call("database.prepare", opts)

    src = debug / name
    entry = dict(file="../src/a.cpp", directory=str(debug), arguments=["cl", "@build flags.rsp"],
                 opaque={"integer":10**65, "literal":'a\\"[{}]'})
    raw = json.dumps(entry, indent=1).encode()
    command = json.dumps(dict(file="../src/b.cpp", directory=str(debug), command='never-run "arg"')).encode()
    dropped = json.dumps(dict(file="../gen.cpp", directory=str(debug), arguments=[])).encode()
    original = b"[ " + b",\n".join([raw, command, raw, dropped]) + b" ]"
    src.write_bytes(original)
    src.chmod(0o444)
    (release / name).write_bytes(b"[]")
    initial = call("database.list")
    assert initial["selection"] == "ambiguous" and initial["source"] is None
    assert len(initial["matches"]) == 2
    cfg = root / ".scoper.json"
    cfg.write_text(json.dumps(dict(version=1, settings=dict(lsp=dict(mode="filtered"),
                       compilation_database=dict(candidates=[release.name, debug.name])),
                       scopes={"active":{"include":["src"]}}, active="active",enabled=True)))
    assert Path(call("database.current")["source"]) == release/name
    state = call("database.select", {"path":str(debug)})["state"]
    assert state["active"] == "active" and state["enabled"]
    assert {Path(p) for p in call("database.list")["matches"]} == {src, release/name}
    for mode in ("native", "disabled"):
        assert prepare(mode=mode)["directory"] is None
    assert Path(prepare(mode="selected")["directory"]) == debug
    expected = b"["+b",".join([raw,command,raw])+b"]"
    with ThreadPoolExecutor(max_workers=8) as pool:
        results = list(pool.map(lambda _:prepare(),range(16)))
    hashes = {v["digest"] for v in results}
    assert hashes == {hashlib.sha256(expected).hexdigest()}
    result = results[0]
    out = Path(result["directory"]) / name
    assert out.read_bytes()==expected and result["kept"] == 3 and result["total"] == 4
    assert result["source_generation"] == hashlib.sha256(original).hexdigest()
    for damaged in (b"[]", b"?" * len(expected)):
        out.write_bytes(damaged)
        with ThreadPoolExecutor(max_workers=6) as pool:
            repaired = list(pool.map(lambda _: prepare(), range(12)))
        assert all(Path(v["directory"]) / name == out for v in repaired)
        assert out.read_bytes() == expected and src.read_bytes() == original
    if os.name != "nt":
        out.unlink()
        os.link(src, out)
        assert call("database.prepare", code=5)["code"] == "cache_corrupt"
        assert src.read_bytes() == original
        out.unlink()
        out.symlink_to(src)
        assert call("database.prepare", code=5)["code"] == "cache_corrupt"
        assert out.is_symlink() and src.read_bytes() == original
        out.unlink()
        prepare()
        import fcntl
        out.write_bytes(b"[]")
        with (out.parent / ".repair.lock").open("rb") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            assert call("database.prepare", code=3)["code"] == "cache_busy"
        assert out.read_bytes() == b"[]" and src.read_bytes() == original
        prepare()
    empty = prepare(snapshot=dict(enabled=True,definition=dict(include=["missing"],exclude=[])))
    assert (Path(empty["directory"])/name).read_bytes() == b"[]"
    call("scope.disable")
    assert Path(prepare()["directory"]) == debug and src.read_bytes()==original
    alternate = debug/"custom.json"
    alternate.write_bytes(original)
    call("database.select", {"path":str(alternate)})
    assert prepare()["kept"] == 4
    # Changing only the order of keys changes the identity of the emitted bytes.
    before = prepare()
    preserved = (Path(before["directory"]) / name).read_bytes()
    reordered = json.dumps(dict(reversed(list(entry.items()))), indent=1).encode()
    alternate.write_bytes(original.replace(raw, reordered))
    after = prepare()
    emitted = (Path(after["directory"]) / name).read_bytes()
    assert emitted == preserved.replace(raw, reordered)
    assert json.loads(emitted) == json.loads(preserved)
    assert after["digest"] == hashlib.sha256(emitted).hexdigest() != before["digest"]
    assert after["directory"] != before["directory"]
    assert (Path(before["directory"]) / name).read_bytes() == preserved
    assert src.read_bytes() == original
    for malformed in [original[:-1]+b',{}]', b'[{"file":"outside","directory":".","command":"cc"}]',
                      b"[] false", b"[null]", b"[,]", b"["+raw+b",]"]:
        alternate.write_bytes(malformed)
        assert call("database.prepare",code=5)["code"]=="invalid_database"
        assert out.read_bytes() == expected

    # Observe the exclusive temporary output, then supersede the generation
    # or kill the writer. Check the public object tree, including prior objects.
    row = json.dumps(dict(directory=str(debug),file="x.cpp",command="cc",padding="x"*4096)).encode()
    for action in ("replace","cancel"):
        with alternate.open("wb") as f:
            f.write(b"[")
            for _ in range(8192):
                f.write(row+b",")
            f.write(row+b"]")
        isolated=base/action
        with subprocess.Popen(cli,env=dict(env,SCOPER_CACHE_DIR=str(isolated)),stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE,stderr=subprocess.PIPE) as proc:
            proc.stdin.write(request("database.prepare",{}))
            proc.stdin.close()
            end=time.monotonic()+20
            while not any((isolated/"objects").glob(".tmp*")):
                assert proc.poll() is None and time.monotonic()<end
                time.sleep(.001)
            if action=="replace":
                replacement=base/"replacement"
                replacement.write_bytes(b"[]")
                if os.name == "nt":
                    # MoveFileEx cannot replace an open destination on NTFS.
                    # Build tools can rename the live file aside and install
                    # the next generation while the reader holds its handle.
                    alternate.rename(base/"old-generation")
                os.replace(replacement,alternate)
                assert proc.wait(45)==3,proc.stderr.read()
                assert json.load(proc.stdout)["error"]["code"]=="stale_source"
            else:
                proc.kill()
                proc.wait(20)
            assert not list(isolated.rglob(name))
        assert out.read_bytes()==expected
    src.chmod(0o644)
    assert call("database.clear")["state"].get("database_path") is None
    assert Path(call("database.current")["source"])==release/name


with TemporaryDirectory() as tmp:
    exercise(Path(tmp).resolve())
print("CDB selection, byte preservation, immutable publication and interruption checks passed")
