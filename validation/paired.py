"""Compare two installed Stage 5 backends with alternating, fresh headless editors."""
import argparse
import json
import math
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from baseline import fixture

args = argparse.ArgumentParser()
args.add_argument("host", type=Path)
args.add_argument("cli", type=Path)
args.add_argument("library", type=Path)
args.add_argument("--pairs", default=25, type=int)
opts = args.parse_args()
probe = Path(__file__).with_name("reference.lua").resolve()
results = {"legacy": [], "rust": []}
with TemporaryDirectory(prefix="scoper paired ") as tmp:
    root = Path(tmp).resolve()
    project = root / "C++ project"
    expected = fixture(project, 256)
    for i in range(opts.pairs):
        order = ("rust", "legacy") if i % 2 else ("legacy", "rust")
        for backend in order:
            profile = root / f"{backend}-{i}"
            env = dict(os.environ, SCOPER_STATE_DIR=str(profile / "portable"))
            for kind in ("cache", "data", "state", "config"):
                env[f"XDG_{kind.upper()}_HOME"] = str(profile / kind)
            proc = subprocess.run(["nvim", "--headless", "--noplugin", "-i", "NONE",
                                   "-u", "NONE", "-l", probe, opts.host.resolve() / "scoper.nvim",
                                   project, "256", "solo", backend, opts.cli.resolve(),
                                   opts.library.resolve()], cwd=profile.parent, env=env, check=True,
                                  capture_output=True, text=True, timeout=60)
            data = json.loads(proc.stdout)
            for key in ("output", "warm_output", "worker_output"):
                assert json.loads(Path(data[key]).read_bytes()) == expected
            results[backend].append(data["metrics"])
summary = {k: {m: sorted(row[m] for row in rows)[math.ceil(.95 * len(rows)) - 1]
               for m in rows[0]} for k, rows in results.items()}
print(json.dumps({"pairs": opts.pairs, "p95_ms": summary, "samples": results}, indent=2))
