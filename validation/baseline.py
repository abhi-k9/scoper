"""Characterize the existing Scoper. Run with Python 3.9+, Neovim 0.12+ and rg."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import shutil
import statistics
import subprocess
from tempfile import TemporaryDirectory
import time

REFERENCE = "f08e94ad5bdea6c0bf70db1ff043f2c440eb9b32"
PROBE = Path(__file__).with_name("reference.lua").resolve()


def fixture(project, units):
    paths, expected = [], []
    for i in range(units):
        module = "hot" if i % 2 else "cold"
        group = "generated" if i % 8 == 7 else f"group {i % 32}"
        name = f"src/{module}/{group}/unit {i}.cpp"
        source = project / name
        source.parent.mkdir(parents=True, exist_ok=True)
        source.write_text("int Surface();\n", encoding="utf-8")
        paths.append(name)
    (project / "paths.txt").write_text("\n".join(paths) + "\n", encoding="utf-8")
    for config in ("debug", "release"):
        build = project / f"cmake-build-{config}"
        build.mkdir()
        (build / "flags.rsp").write_text("-std=c++20\n", encoding="utf-8")
        entries = []
        for i, name in enumerate(paths):
            # Duplicate TU entries and both command representations must survive.
            operand = "../" + name
            record = dict(directory=str(build), file=operand, output=f"{i}.o")
            argv = ["clang++", "@flags.rsp", f"-D{config.upper()}", "-c", operand]
            a = dict(record, arguments=argv)
            b = dict(record, command=f'clang++ @flags.rsp -c "{operand}"', output=f"{i}.pic.o")
            entries.extend([a, b])
            if config == "debug" and i % 2 and i % 8 != 7:
                expected.extend([a, b])
        (build / "compile_commands.json").write_text(json.dumps(entries), encoding="utf-8")
    return expected


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run(args):
    checkout = args.checkout.resolve()
    sha = subprocess.check_output(["git", "-C", checkout, "rev-parse", "HEAD"], text=True).strip()
    if sha != REFERENCE:
        raise ValueError(f"expected {REFERENCE}, found {sha}")
    dirty = subprocess.check_output(["git", "-C", checkout, "status", "--porcelain", "--", "scoper.nvim"])
    if dirty:
        raise ValueError("reference plugin has working-tree changes")
    nvim = shutil.which(args.nvim)
    rg = shutil.which("rg")
    if not nvim or not rg:
        raise ValueError("expected nvim and rg on PATH, or use --nvim PATH")
    base = [nvim, "--headless", "--noplugin", "-i", "NONE", "-u", "NONE"]
    with TemporaryDirectory(prefix="scoper baseline ") as folder:
        temp = Path(folder)
        project = temp / "cpp project"
        expected = fixture(project, args.units)
        databases = sorted(project.glob("cmake-build-*/compile_commands.json"))
        original = [digest(p) for p in databases]

        def env_for(instance, cache):
            env = os.environ.copy()
            for kind in ("cache", "config", "data", "state"):
                env[f"XDG_{kind.upper()}_HOME"] = str(temp / (cache if kind == "cache" else instance) / kind)
            env["NVIM_APPNAME"] = "nvim"
            env.pop("NVIM", None)
            env.pop("RIPGREP_CONFIG_PATH", None)
            return env

        def probe(instance, cache, sharing="solo"):
            done = subprocess.run(
                base + ["-l", str(PROBE), str(checkout / "scoper.nvim"), str(project), str(args.units), sharing],
                cwd=temp, env=env_for(instance, cache), capture_output=True, text=True, timeout=120,
            )
            if done.returncode:
                raise RuntimeError(done.stderr)
            result = json.loads(done.stdout)
            for key in ("output", "worker_output", "warm_output"):
                output = Path(result[key]).resolve()
                output.relative_to((temp / cache / "cache").resolve())
                if json.loads(output.read_bytes()) != expected:
                    raise ValueError(f"{key} differs in value, order, duplicates, or cardinality")
            return result

        rows, digests = [], []
        for i in range(args.runs):
            start = time.perf_counter_ns()
            env = env_for(f"run{i}", f"cache{i}")
            subprocess.run(base + ["-c", "qa!"], cwd=temp, env=env, check=True, timeout=15)
            startup = (time.perf_counter_ns() - start) / 1e6
            result = probe(f"run{i}", f"cache{i}")
            row = result["metrics"]
            digests.append(digest(Path(result["output"])))
            if "linux_peak_kib" in result:
                row["process_peak_kib"] = result["linux_peak_kib"]
            row["empty_nvim_process_ms"] = startup
            for metric, command in (
                ("files", ["--files", "--hidden", "--follow", "--glob=!.git"]),
                ("grep", ["--no-heading", "--line-number", "--smart-case", "-e", "Surface"]),
            ):
                start = time.perf_counter_ns()
                # Backend bounds match the captured glob's literal root. Exact
                # filtering is measured separately, as in the original pickers.
                with subprocess.Popen([rg, *command, "--", "src/hot"], cwd=project,
                                      env=env, stdout=subprocess.PIPE) as child:
                    first = child.stdout.readline()
                    row[f"rg_{metric}_first_ms"] = (time.perf_counter_ns() - start) / 1e6
                    rest = child.stdout.read()
                    if child.wait() or (first + rest).count(b"\n") != args.units // 2:
                        raise ValueError(f"unexpected rg {metric} candidate count")
                row[f"rg_{metric}_total_ms"] = (time.perf_counter_ns() - start) / 1e6
            rows.append(row)

        # Two real processes share only the cold object cache; state races are
        # separately exercised by the upstream state_concurrency_spec.
        directory_races = 0
        successful_writers = 0
        with ThreadPoolExecutor(max_workers=2) as pool:
            for pair in range(args.pairs):
                cache = f"shared-cache{pair}"
                futures = [pool.submit(probe, f"writer{pair}-{i}", cache, "shared") for i in range(2)]
                for future in futures:
                    try:
                        future.result()
                        successful_writers += 1
                    except RuntimeError as error:
                        # The pinned implementation can reject an otherwise valid cold
                        # request when mkdir("p") races. Count only this known failure.
                        message = str(error)
                        if "E739: Cannot create directory" not in message or "file already exists" not in message:
                            raise
                        directory_races += 1
                objects = list((temp / cache).rglob("compile_commands.json"))
                if not objects or any(json.loads(p.read_bytes()) != expected for p in objects):
                    raise ValueError("missing or incomplete concurrently published object")
        if [digest(p) for p in databases] != original:
            raise ValueError("a source database changed")

        summary = {}
        for key in rows[0]:
            values = sorted(r[key] for r in rows)
            summary[key] = {"median": statistics.median(values),
                            "p95": values[math.ceil(.95 * len(values)) - 1]}
        return dict(reference=sha, platform=platform.platform(), machine=platform.machine(),
                    python=platform.python_version(),
                    nvim=subprocess.check_output([nvim, "--version"], text=True).splitlines()[0],
                    rg=subprocess.check_output([rg, "--version"], text=True).splitlines()[0],
                    units=args.units, entries_per_database=args.units * 2,
                    retained_entries=len(expected), selected_bytes=databases[0].stat().st_size,
                    runs=args.runs, distinct_cold_output_digests=len(set(digests)),
                    concurrent_pairs=args.pairs, successful_writers=successful_writers,
                    cold_mkdir_failures=directory_races, concurrent_cache_readback="passed",
                    source_sha256_unchanged=True,
                    summary=summary, samples=rows)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path, help="clean reference nvim-config checkout")
    parser.add_argument("--nvim", default="nvim")
    parser.add_argument("--units", type=int, default=4096)
    parser.add_argument("--runs", type=int, default=15)
    parser.add_argument("--pairs", type=int, default=8, help="concurrent cold-cache writer pairs")
    parser.add_argument("--strict", action="store_true", help="require deterministic and race-free publication")
    args = parser.parse_args()
    if args.units < 8 or args.units % 8 or args.runs < 1 or args.pairs < 1:
        parser.error("units must be a positive multiple of eight and runs/pairs must be positive")
    report = run(args)
    print(json.dumps(report, indent=2, sort_keys=True))
    if args.strict and (report["cold_mkdir_failures"] or report["distinct_cold_output_digests"] != 1):
        raise SystemExit(1)
