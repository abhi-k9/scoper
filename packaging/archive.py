"""Package the native standalone CLI from a locked, populated Cargo cache."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import zipfile
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]


def output(*argv):
    return subprocess.check_output(argv, cwd=ROOT)


def package(binary, destination, library=None):
    info = json.loads(output(binary, "version", "--json"))["result"]
    host = next(s.split(": ", 1)[1] for s in output("rustc", "-vV").decode().splitlines()
                if s.startswith("host: "))
    metadata = json.loads(output("cargo", "metadata", "--format-version", "1", "--locked",
                                 "--offline", "--filter-platform", host))
    used = {node["id"] for node in metadata["resolve"]["nodes"]}
    name = f"scoper-{info['version']}-{host}"
    destination.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory() as temp:
        folder = Path(temp) / name
        folder.mkdir()
        shutil.copy2(binary, folder / binary.name)
        shutil.copy2(ROOT / "docs" / "cli.md", folder / "README.md")
        if library:
            shutil.copy2(library, folder / library.name)
            manifest = {
                "format": 1, "target": host, "protocol": 1, "matcher_abi": 1,
                "checkout": output("git", "rev-parse", "HEAD").decode().strip(),
                "cli": binary.name, "library": library.name,
                "sha256": {p.name: hashlib.sha256(p.read_bytes()).hexdigest()
                           for p in (binary, library)},
            }
            (folder / "native.json").write_text(json.dumps(manifest, indent=2) + "\n",
                                                encoding="utf-8")
        scripts = folder / "completions"
        scripts.mkdir()
        for shell, filename in [("bash","scoper.bash"),("fish","scoper.fish"),
                                ("zsh","_scoper"),("powershell","scoper.ps1")]:
            (scripts / filename).write_bytes(output(binary,"completion",shell))
        notices = folder / "third-party"
        notices.mkdir()
        inventory = []
        for crate in metadata["packages"]:
            if not crate["source"] or crate["id"] not in used:
                continue
            source = Path(crate["manifest_path"]).parent
            files = [p for p in source.iterdir() if p.is_file() and p.name.lower().startswith(
                ("license","unlicense","copying","notice","copyright"))]
            if crate["license_file"]:
                files.append(source / crate["license_file"])
            if not files:
                raise ValueError(f"Missing notices for {crate['id']}")
            target = notices / f"{crate['name']}-{crate['version']}"
            target.mkdir()
            for path in files:
                shutil.copy2(path, target / path.name)
            inventory.append({k:crate[k] for k in ("name","version","license","repository")})
        (notices/"packages.json").write_text(json.dumps(inventory, indent=2),encoding="utf-8")
        if os.name=="nt":
            archive = destination / (name+".zip")
            # Registry source notices may carry Unix epoch timestamps.
            with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED, strict_timestamps=False) as bundle:
                for path in sorted(folder.rglob("*")):
                    if path.is_file():
                        bundle.write(path, path.relative_to(temp))

        else:
            archive = destination / (name+".tar.gz")
            with tarfile.open(archive,"w:gz") as bundle:
                bundle.add(folder,arcname=name)
        checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
        (destination/(archive.name+".sha256")).write_text(f"{checksum}  {archive.name}\n",encoding="ascii")
        return archive


if __name__=="__main__":
    import argparse
    args = argparse.ArgumentParser()
    args.add_argument("binary", type=Path)
    args.add_argument("destination", type=Path)
    args.add_argument("--library", type=Path)
    opts = args.parse_args()
    print(package(opts.binary.resolve(), opts.destination.resolve(),
                  opts.library.resolve() if opts.library else None))
