"""Measure the pinned Neovim callback API. Optionally compare a protocol-v1 CLI."""
import argparse
import json
import math
import os
from pathlib import Path
import platform
import shutil
from statistics import median
import subprocess
from tempfile import TemporaryDirectory

from baseline import REFERENCE


def run(checkout, nvim, peer):
    checkout = checkout.resolve()
    sha = subprocess.check_output(["git", "-C", checkout, "rev-parse", "HEAD"], text=True).strip()
    dirty = subprocess.check_output(["git", "-C", checkout, "status", "--porcelain", "--", "scoper.nvim"])
    if sha != REFERENCE or dirty:
        raise ValueError("expected the pinned clean reference plugin")
    rg = shutil.which("rg")
    editor = shutil.which(nvim)
    if not editor or not rg:
        raise ValueError("nvim and rg are required")
    with TemporaryDirectory(prefix="scoper callbacks ") as directory:
        base = Path(directory).resolve()
        root = base / "project"
        (root / "src").mkdir(parents=True)
        env = os.environ.copy()
        for kind in ("state", "config", "cache", "data"):
            env[f"XDG_{kind.upper()}_HOME"] = str(base / kind)
        env.pop("NVIM", None)
        env["NVIM_APPNAME"] = "nvim"
        cmd = [editor, "--headless", "--noplugin", "-i", "NONE", "-u", "NONE", "-l",
               Path(__file__).with_suffix(".lua").resolve(), checkout / "scoper.nvim", root, rg]
        if peer:
            cmd.append(peer.resolve(strict=True))
        rows = json.loads(subprocess.check_output(cmd, cwd=base, env=env, timeout=120))
    summary = {}
    for metric in rows[0]:
        values = sorted(row[metric] for row in rows)
        summary[metric] = {"median": median(values), "p95": values[math.ceil(.95 * len(values)) - 1]}
    return dict(reference=sha, platform=platform.platform(), paths=64, runs=len(rows),
                nvim=subprocess.check_output([editor, "--version"], text=True).splitlines()[0],
                rg=subprocess.check_output([rg, "--version"], text=True).splitlines()[0],
                summary=summary, samples=rows)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path)
    parser.add_argument("--nvim", default="nvim")
    parser.add_argument("--peer", type=Path, help="explicit executable implementing v1 scope.match")
    args = parser.parse_args()
    print(json.dumps(run(args.checkout, args.nvim, args.peer), indent=2, sort_keys=True))
