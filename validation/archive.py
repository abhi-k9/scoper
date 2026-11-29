"""Verify the archive, unpack it and run the CLI contract from that installation."""
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

folder = Path(sys.argv[1])
[checksum] = folder.glob("*.sha256")
expected, name = checksum.read_text().split()
archive = folder/name
assert hashlib.sha256(archive.read_bytes()).hexdigest() == expected
with TemporaryDirectory(prefix="scoper offline install ") as temp:
    shutil.unpack_archive(archive,temp)
    [install] = Path(temp).iterdir()
    assert len(list((install/"completions").iterdir())) == 4
    assert (install/"third-party/packages.json").is_file()
    binary = install/("scoper.exe" if os.name=="nt" else "scoper")
    subprocess.run([sys.executable,Path(__file__).with_name("cli.py"),binary],check=True)
