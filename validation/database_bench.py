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
import time


def measure_process_tree(cmd, env):
    # Dedicated Linux memory run. Sample resident pages for Neovim and its
    # headless worker together, including any pages shared by both processes.
    page_kib = os.sysconf("SC_PAGE_SIZE") // 1024
    peak = 0
    with subprocess.Popen(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          text=True) as proc:
        while proc.poll() is None:
            children = {}
            for stat in Path("/proc").glob("[0-9]*/stat"):
                try:
                    parent = int(stat.read_text().rsplit(")", 1)[1].split()[1])
                    children.setdefault(parent, []).append(int(stat.parent.name))
                except (FileNotFoundError, ProcessLookupError, PermissionError):
                    pass
            pending, pages = [proc.pid], 0
            while pending:
                pid = pending.pop()
                process = Path("/proc") / str(pid)
                try:
                    pages += int((process/"statm").read_text().split()[1])
                    pending.extend(children.get(pid, []))
                except (FileNotFoundError, ProcessLookupError):
                    pass
            peak = max(peak, pages * page_kib)
            time.sleep(.005)
        stdout, stderr = proc.communicate()
        assert proc.returncode == 0, stderr
    return stdout, peak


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
                if os.environ.get("SCOPER_SAMPLE_RSS") == "1":
                    output, peak = measure_process_tree(cmd, env)
                    row = dict(json.loads(output), sampled_tree_peak_kib=peak)
                else:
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
