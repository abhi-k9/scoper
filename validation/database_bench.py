"""Paired cold and warm worker timings using the pinned Neovim pipeline."""
from baseline import fixture
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile


def bench(reference, library, units, count):
    runs = []
    with tempfile.TemporaryDirectory(prefix="cdb paired ") as tmp:
        base = Path(tmp).resolve()
        root = base/"fixture"
        expected = fixture(root, units)
        database = root/"cmake-build-debug"/"compile_commands.json"
        original = hashlib.sha256(database.read_bytes()).hexdigest()
        for i in range(count):
            for native in ([False,True] if i%2==0 else [True,False]):
                home = base/"profile"
                env = dict(os.environ)
                for kind in ("CACHE","STATE","CONFIG","DATA"):
                    env["XDG_"+kind+"_HOME"]=str(home/kind)
                script = Path(__file__).resolve().with_suffix(".lua")
                cmd = ["nvim","--headless","--noplugin","-i","NONE","-u","NONE","-l",script,
                       reference/"scoper.nvim",root]
                if native:
                    cmd += [script.parents[1]/"adapters/neovim",library]
                proc = subprocess.run(cmd,env=env,capture_output=True,text=True,timeout=90)
                assert not proc.returncode,proc.stderr
                row=json.loads(proc.stdout)
                data=(Path(row.pop("output"))/"compile_commands.json").read_bytes()
                assert json.loads(data)==expected
                row.update(native=native,pair=i,sha256=hashlib.sha256(data).hexdigest())
                runs.append(row)
                shutil.rmtree(home)
        assert hashlib.sha256(database.read_bytes()).hexdigest()==original
    assert len({r["sha256"] for r in runs if r["native"]})==1
    def summarize(native,key):
        values=sorted(r[key] for r in runs if r["native"]==native)
        return dict(median=statistics.median(values),p95=values[math.ceil(.95*count)-1])
    return dict(platform=platform.platform(), rows=2*units, retained=len(expected), pairs=count,
                summary={name:{key:summarize(native,key) for key in ("cold_ms","warm_ms")}
                         for name,native in (("reference",False),("rust",True))},samples=runs)


if __name__=="__main__":
    print(json.dumps(bench(Path(sys.argv[1]).resolve(),Path(sys.argv[2]).resolve(),
                           int(sys.argv[3]),int(sys.argv[4])),indent=2))
