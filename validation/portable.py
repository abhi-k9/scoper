"""Compare the Rust executable and native Neovim module to the pinned Lua reference."""
import argparse
import itertools
import json
import os
from pathlib import Path
import random
from statistics import median
import subprocess
from tempfile import TemporaryDirectory
import time

ORACLE = Path(__file__).with_name("matcher_oracle.lua").resolve()


def exercise(executable, reference, nvim, library):
    with TemporaryDirectory(prefix="scoper test ") as temp:
        base = Path(temp).resolve()
        root = base / "repo"
        outside = base / "library"
        (root / "src").mkdir(parents=True)
        (root / "src" / "x.cpp").touch()
        (outside / "sub").mkdir(parents=True)
        if os.name != "nt":
            (root / "linked").symlink_to(outside, target_is_directory=True)
        # Module search paths inherited by a native runtime must not allow the
        # project to substitute a library for the one embedded in the program.
        (root / "scoper").mkdir()
        (root / "scoper" / "path.lua").write_text('error("loaded project code")')
        env = dict(os.environ, PATH="", LUA_PATH=str(root / "?.lua"))
        cmd = [str(executable), "api", "--protocol", "1"]

        def call(arguments, data=None, expected=0):
            result = subprocess.run(arguments, input=data, cwd=root, env=env, capture_output=True, timeout=15)
            if result.returncode != expected:
                raise AssertionError((result.returncode, result.stderr, result.stdout))
            return json.loads(result.stdout)

        editor_env = os.environ.copy()
        for kind in ("DATA", "CACHE", "CONFIG", "STATE"):
            editor_env[f"XDG_{kind}_HOME"] = str(base / kind)
        editor_env["NVIM_LOG_FILE"] = str(base / "nvim.log")
        paths = [str(outside / name) for name in ("x.cpp", "sub/a.hpp", "sub/generated/y.cpp")]
        paths += [f"{prefix}{name}" for prefix, name in itertools.product(
            ("", "src/", "src/deep/", "src/generated/", "scripts/", "../library/sub/"),
            ("x.cpp", "Y.CPP", "é.hpp", "bar0.cpp", "Å.rs", "a b.py", "-a", "~draft", "$test", "ß.h"),
        )]
        if os.name == "nt":
            paths += [r"C:\Root\Thing.cpp", r"\\server\share\work\x.cpp", r"\\?\C:\Root\thing.cpp"]
        paths += ["src/../src/x.cpp", str(root / "src" / "x.cpp"), "missing/x.cpp"]
        paths.extend(["src", "src/deep", "linked/sub/ghost.cpp", "src/[1].cpp", "src/1.cpp",
                      "other", "src/[unfinished", "src/deep/generated", str(outside), str(outside / "sub")])
        patterns = ["src", "src/**/[!a-y]*", "**/*.{cpp,hpp}", "src/{deep,generated}/**",
                    "**/[À-ž].*", "src/x.cpp", str(outside / "**" / "*.cpp"), "missing",
                    str(outside / "sub"), "-x", "scripts", "src/**", "src/foo*/bar?.cpp",
                    "src/[1].cpp", "linked", "src/[unfinished", "*/../src", "**/[Åé].hpp", "**/?.hpp", "**/[a/b]*", "**/{deep,src}/**/*.cpp"]
        excludes = ["generated", "*.hpp", "/src/deep/**", "**/[!b]*.py", "**/{x,ß}.*", "bar[0-9].cpp"]
        rng = random.Random(209)
        cases = [([], [], False), ([], excludes, False), ([], excludes, True)]
        cases += [([pattern], [], True) for pattern in patterns]
        cases += [(rng.sample(patterns, rng.randrange(5)), rng.sample(excludes, rng.randrange(4)), True)
                  for _ in range(40)]
        cases.extend([([str(outside), str(outside / "sub")], ["sub/generated"], True),
                      ([str(outside / "sub"), str(outside)], ["sub/generated"], True)])
        if os.name == "nt":
            # Windows volumes can disable 8.3 generation. When the API returns
            # a distinct short spelling, include a genuinely aliased missing path.
            import ctypes
            directory = root / "Long directory é"
            directory.mkdir()
            get_short = ctypes.windll.kernel32.GetShortPathNameW
            get_short.argtypes = [ctypes.c_wchar_p, ctypes.c_wchar_p, ctypes.c_uint32]
            get_short.restype = ctypes.c_uint32
            length = get_short(str(directory), None, 0)
            if length:
                buf = ctypes.create_unicode_buffer(length)
                written = get_short(str(directory), buf, length)
                if 0 < written < length:
                    paths.append(str(Path(buf.value) / "future.cpp"))
                    cases.append(([str(directory)], [], True))
                    print("distinct native short spelling:", str(directory).lower() != buf.value.lower())
        requests = []
        for include, exclude, enabled in cases:
            snapshot = dict(enabled=enabled, definition=dict(include=include, exclude=exclude))
            for op in ("scope.match", "scope.query", "scope.excluded_directory"):
                payload = dict(snapshot=snapshot)
                if op != "scope.query":
                    payload["paths"] = paths
                requests.append(dict(protocol=1, id=str(len(requests)), op=op,
                                     project_root=str(root), input=payload))
        source = base / "queries.json"
        source.write_text(json.dumps(requests), encoding="utf-8")
        expected = json.loads(subprocess.check_output(
            [str(nvim), "--headless", "--noplugin", "-i", "NONE", "-u", "NONE", "-l",
             str(ORACLE), str(reference / "scoper.nvim"), str(source),
             str(ORACLE.parent.parent / "adapters/neovim"), str(library)], cwd=base, env=editor_env, timeout=25))
        for request, answer in zip(requests, expected, strict=True):
            response = call(cmd, json.dumps(request).encode())
            assert response == dict(protocol=1, id=request["id"], ok=True, result=answer), (request, response, answer)

        for data in (b"[]", b"{}", b"{", b" " * (1024 * 1024 + 1)):
            assert not call(cmd, data, 2)["ok"]
        assert call(cmd, b"{", 2)["error"]["code"] == "invalid_json"
        bad_input = dict(requests[0], input={"snapshot": False})
        rejected = call(cmd, json.dumps(bad_input).encode(), 2)
        assert rejected["id"] == bad_input["id"] and rejected["error"]["code"] == "invalid_input"
        bad = dict(requests[0], protocol=2)
        assert call(cmd, json.dumps(bad).encode(), 2)["error"]["code"] == "unsupported_protocol"
        cold = []
        for _ in range(25):
            start = time.perf_counter()
            response = call([str(executable), "version", "--json"])
            assert response["result"]["protocols"] == [1]
            cold.append(1000 * (time.perf_counter() - start))
        print(f"{len(requests)} differential requests, {len(cases)*len(paths)} file and as many directory decisions; "
              f"version process wall time median {median(cold):.2f} ms, p95 {sorted(cold)[23]:.2f} ms")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("reference", type=Path)
    parser.add_argument("--nvim", default="nvim")
    parser.add_argument("--library", required=True, type=Path)
    args = parser.parse_args()
    exercise(args.executable.resolve(), args.reference.resolve(), args.nvim, args.library.resolve(strict=True))
