"""Exercise the standalone terminal contract with no external search executable."""
import base64
import errno
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

exe = Path(sys.argv[1]).resolve()


def exercise(base):
    root = base/"build $project ü"
    root.mkdir()
    env = dict(os.environ,PATH="", SCOPER_STATE_DIR=str(base/"state"),SCOPER_CACHE_DIR=str(base/"cache"))
    env.pop("SCOPER_LEGACY_DIR",None)
    prefix = [exe,"--project-root",root]

    def call(*args,code=0,data=None):
        run = subprocess.run([*prefix,*args], env=env,input=data,capture_output=True,timeout=20)
        assert run.returncode==code, (args,run.returncode,run.stdout[:500],run.stderr)
        return run.stdout

    def result(*args):
        reply=json.loads(call("--json",*args))
        assert reply["protocol"]==1 and reply["ok"],reply
        return reply["result"]

    assert Path(call("project","root").decode().strip())==root
    assert result("scope","list")["active"]=="default"
    assert call("files","--null")==b""
    assert result("files")["count"]==0
    (root/".git").mkdir()
    (root/".git"/"HEAD").touch()
    (root/".gitignore").write_text("ignored\n")
    (root/"ignored").write_text("needle")
    src=root/"include folder"
    src.mkdir()
    file=src/"a $ü.txt"
    file.write_bytes("é Needle needle\r\n".encode())
    (src/".hidden").write_text("needle")
    (src/"binary").write_bytes(b"\0needle")
    (root/"-dash").write_text("needle")
    def names(*args):
        return {Path(item["path"]).as_posix() for item in result("files",*args)["items"]
                if isinstance(item["path"],str)}
    assert "ignored" not in names() and "ignored" in names("--no-ignore")
    assert ".git/HEAD" not in names("--no-ignore") and "include folder/.hidden" in names()
    result("scope","create","work")
    items=result("include","add","--",str(src),src.name,"-dash")["items"]
    assert [v["changed"] for v in items]==[True,False,True]
    result("scope","enable")
    result("exclude","add","--","-dash")
    assert names()=={"include folder/a $ü.txt","include folder/.hidden","include folder/binary"}
    rows=[json.loads(v) for v in call("grep","-e","needle","--jsonl").splitlines()]
    assert [r["type"] for r in rows]==["header","match","summary"],rows
    hit=rows[1]
    assert hit["byte_column"]==4 and hit["text"]=="é Needle needle"
    assert hit["spans"]==[dict(start=3,end=9),dict(start=10,end=16)]
    assert result("grep","Needle")["count"]==1
    assert json.loads(call("grep","-F","-e","--json","--json",code=1))["result"]["count"]==0
    assert json.loads(call("grep","[","--jsonl",code=2).splitlines()[-1])["type"]=="error"
    before=result("state","read")
    bad=json.loads(call("--json","exclude","add","valid","a**b",code=2))
    assert not bad["ok"] and result("state","read")["version"]==before["version"]
    result("include","add","--",str(file))
    assert result("grep","-e","Needle")["count"]==1  # overlapping roots
    call("scope","toggle","--if-version",before["version"],"--json",code=3)
    result("exclude","clear")
    result("include","clear")
    result("include","add","missing/")
    assert json.loads(call("files","--json",code=4))["error"]["code"]=="missing_source"
    result("include","clear")
    assert result("config","export")["active"]=="work"
    req=dict(protocol=1,id="long",op="include.add",project_root=str(root),
             input={"items":["sources/"+str(i)+"x"*40 for i in range(512)]})
    assert json.loads(call("api","--protocol","1",data=json.dumps(req).encode()))["ok"]
    req.update(op="unknown",input={})
    assert json.loads(call("api","--protocol","1",data=json.dumps(req).encode(),code=2))["id"]=="long"
    result("include","clear")
    if os.name!="nt":
        raw=b"raw\xff\nname"
        try:
            file = open(os.fsencode(root)+b"/"+raw,"wb")
        except OSError as error:
            if sys.platform!="darwin" or error.errno!=errno.EILSEQ:
                raise
            # APFS enforces valid UTF-8 at creation. Still exercise delimiter
            # handling on disk and raw bytes through the independent matcher.
            raw=b"raw-newline\nname"
            file=open(os.fsencode(root)+b"/"+raw,"wb")
        with file:
            file.write(b"needle \xff\n")
        assert raw in call("files","--null").split(b"\0")
        reported=raw.decode() if raw.isascii() else {"bytes":base64.b64encode(raw).decode()}
        assert reported in [row["path"] for row in result("files")["items"]]
        wire={"bytes":base64.b64encode(b"raw\xff\nname").decode()}
        result("include","add","raw?*")
        raw_hit=result("grep","needle")["items"][0]
        assert raw_hit["path"]==reported and base64.b64decode(raw_hit["text"]["bytes"])==b"needle \xff"
        req.update(op="scope.match",input={"snapshot":{"enabled":True,"definition":{"include":["raw?*"],"exclude":[]}},"paths":[wire]})
        assert json.loads(call("api","--protocol","1",data=json.dumps(req).encode()))["result"]["matches"]==[True]
        result("include","clear")
    for shell in ["bash","fish","zsh","powershell"]:
        assert b"scoper" in call("completion",shell)
    big=root/"big.txt"
    big.write_bytes(b"needle long line\n"*60000)
    result("include","add","big.txt")
    # A consumer can pause and resume, or cancel before seeing the summary.
    for kill in [True,False]:
        with subprocess.Popen([*prefix,"grep","needle","--jsonl"],env=env,stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE) as proc:
            assert json.loads(proc.stdout.readline())["type"]=="header"
            assert json.loads(proc.stdout.readline())["type"]=="match"
            time.sleep(.05)
            assert proc.poll() is None
            if kill:
                proc.terminate()
                assert proc.wait(10)!=0
            else:
                proc.stdout.close()
                assert proc.wait(10)!=0
    # An editor changing scopes cannot retarget an already-running search.
    with subprocess.Popen([*prefix,"grep","needle","--jsonl"],env=env,stdout=subprocess.PIPE) as proc:
        assert json.loads(proc.stdout.readline())["type"]=="header"
        result("scope","create","new")
        result("include","add","absent")
        p = json.loads(proc.stdout.readline())
        assert p["type"]=="match"
        for frame in proc.stdout:
            last=json.loads(frame)
        assert proc.wait(10)==0 and last=={"type":"summary","count":60000}
    assert json.loads(call("files","--json",code=4))["error"]["code"]=="missing_source"
    result("scope","select","work")
    big.write_bytes(b"needle\n"+b"x"*(17<<20)+b"\n")
    failed=call("grep","needle","--jsonl",code=5)
    assert json.loads(failed.splitlines()[-1])["type"]=="error" and b'"type":"summary"' not in failed


with tempfile.TemporaryDirectory() as temp:
    exercise(Path(temp).resolve())
print("Standalone CLI contract passed")
