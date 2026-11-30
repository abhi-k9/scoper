"""Verify one matched archive per supported target before a tag is published."""
import hashlib
import json
from pathlib import Path
import sys
import tarfile
import tomllib
import zipfile

TARGETS = {
    "x86_64-unknown-linux-gnu": ("tar.gz", "scoper", "libscoper_nvim.so"),
    "aarch64-apple-darwin": ("tar.gz", "scoper", "libscoper_nvim.dylib"),
    "x86_64-pc-windows-msvc": ("zip", "scoper.exe", "scoper_nvim.dll"),
}


def verify(folder, tag, revision):
    version = tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
    if tag != f"v{version}":
        raise ValueError(f"{tag} differs from Cargo version {version}")
    assets = set()
    for target, (suffix, cli, library) in TARGETS.items():
        name = f"scoper-{version}-{target}"
        archive = folder / f"{name}.{suffix}"
        checksum = folder / (archive.name + ".sha256")
        assets.update((archive, checksum))
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        if checksum.read_text().split() != [digest, archive.name]:
            raise ValueError(f"checksum mismatch for {archive}")
        with (zipfile.ZipFile(archive) if suffix == "zip" else tarfile.open(archive)) as bundle:
            def member(filename):
                path = f"{name}/{filename}"
                if isinstance(bundle, zipfile.ZipFile):
                    return bundle.read(path)
                info = bundle.getmember(path)
                if not info.isfile():
                    raise ValueError(f"unexpected member type for {path}")
                return bundle.extractfile(info).read()

            manifest = json.loads(member("native.json"))
            expected = dict(format=1, target=target, protocol=1, matcher_abi=1,
                            checkout=revision, cli=cli, library=library,
                            sha256={f: hashlib.sha256(member(f)).hexdigest() for f in (cli, library)})
            if manifest != expected:
                raise ValueError(f"native manifest mismatch for {archive}")
    if set(folder.iterdir()) != assets:
        raise ValueError("unexpected release assets")


if __name__ == "__main__":
    verify(Path(sys.argv[1]), sys.argv[2], sys.argv[3])
