#!/usr/bin/env python3
"""Build a single native distributable desktop executable/installer per OS locally."""

from __future__ import annotations

import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TAURI_DIR = ROOT / "apps" / "desktop" / "src-tauri"
DIST_DIR = ROOT / "dist"


def read_version() -> str:
    cfg = json.loads((TAURI_DIR / "tauri.conf.json").read_text(encoding="utf-8"))
    return str(cfg["version"])


def run(cmd: list[str], cwd: Path = ROOT) -> None:
    print(f"+ {' '.join(cmd)}", flush=True)
    subprocess.run(cmd, cwd=cwd, check=True)


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        while chunk := f.read(1024 * 1024):
            h.update(chunk)
    return h.hexdigest()


def build_macos_dmg(version: str, binary: Path, arch: str) -> Path:
    out_dmg = DIST_DIR / f"ArchiveFerry-v{version}-macos-{arch}.dmg"
    if out_dmg.exists():
        out_dmg.unlink()

    with tempfile.TemporaryDirectory(prefix="af-dmg-") as td:
        stage = Path(td) / "stage"
        app = stage / "ArchiveFerry.app"
        contents = app / "Contents"
        macos = contents / "MacOS"
        resources = contents / "Resources"
        macos.mkdir(parents=True)
        resources.mkdir(parents=True)

        dest_bin = macos / "ArchiveFerry"
        shutil.copy2(binary, dest_bin)
        dest_bin.chmod(0o755)

        icon_src = TAURI_DIR / "icons" / "icon.icns"
        if icon_src.is_file():
            shutil.copy2(icon_src, resources / "icon.icns")

        plist = f"""<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>ArchiveFerry</string>
  <key>CFBundleExecutable</key>
  <string>ArchiveFerry</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundleIdentifier</key>
  <string>org.archiveferry.desktop</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>ArchiveFerry</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>{version}</string>
  <key>CFBundleVersion</key>
  <string>{version}</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
"""
        (contents / "Info.plist").write_text(plist, encoding="utf-8")

        # Ad-hoc sign so macOS executes the local bundle cleanly.
        if shutil.which("codesign"):
            run(["codesign", "--force", "--deep", "--sign", "-", str(app)])

        # Convenience symlink to /Applications inside the DMG window.
        os.symlink("/Applications", stage / "Applications")

        run(
            [
                "hdiutil",
                "create",
                "-volname",
                f"ArchiveFerry {version}",
                "-srcfolder",
                str(stage),
                "-ov",
                "-format",
                "UDZO",
                str(out_dmg),
            ]
        )
    return out_dmg


def main() -> int:
    version = read_version()
    DIST_DIR.mkdir(parents=True, exist_ok=True)

    # 1. Build embedded web frontend + release desktop binary.
    run(["npm", "--prefix", "apps/web", "run", "build"])
    run(
        [
            "cargo",
            "build",
            "--release",
            "--locked",
            "--manifest-path",
            str(TAURI_DIR / "Cargo.toml"),
        ]
    )

    sys_name = platform.system().lower()
    raw_arch = platform.machine().lower()
    arch = {"aarch64": "arm64", "x86_64": "x64", "amd64": "x64"}.get(raw_arch, raw_arch)
    bin_name = "archiveferry-desktop.exe" if sys_name == "windows" else "archiveferry-desktop"
    binary = TAURI_DIR / "target" / "release" / bin_name
    if not binary.is_file():
        print(f"error: expected binary not found at {binary}", file=sys.stderr)
        return 1

    if sys_name == "darwin":
        artifact = build_macos_dmg(version, binary, arch)
    elif sys_name == "windows":
        artifact = DIST_DIR / f"ArchiveFerry-v{version}-windows-{arch}.exe"
        shutil.copy2(binary, artifact)
    else:
        artifact = DIST_DIR / f"ArchiveFerry-v{version}-linux-{arch}"
        shutil.copy2(binary, artifact)
        artifact.chmod(0o755)

    digest = sha256_file(artifact)
    (DIST_DIR / f"{artifact.name}.sha256").write_text(
        f"{digest}  {artifact.name}\n", encoding="utf-8"
    )
    print(f"\nBuilt release artifact:\n  {artifact}\n  SHA-256: {digest}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
