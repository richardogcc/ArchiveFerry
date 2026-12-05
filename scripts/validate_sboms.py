"""Validate every locally packaged target of the current workspace version."""
import subprocess
import tomllib
from pathlib import Path

version = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
files = sorted((Path("dist") / version).glob("*/*.spdx.json"))
if not files:
    raise SystemExit("No packaged SBOMs for " + version)
for path in files:
    subprocess.run(["pyspdxtools", "-i", path], check=True)
    print("Validated", path.name)
