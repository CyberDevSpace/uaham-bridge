#!/usr/bin/env python3
"""The files of a release as the platform serves them.

    site.py <release assets> <version> <release notes> <site folder>

Copies the release's files into the site folder
(UaHamAward's backend/public/downloads/bridge) under the names the site has
always served, and writes manifest.json: `files` are the bare programs, which
the Go bridge 1.6 and portable copies of this one update themselves with;
`installers` what an installed copy is updated with, and what the download
page offers first. The names stay the same from release to release, so a link
to one is a link to the newest.
"""

import datetime
import hashlib
import json
import pathlib
import re
import shutil
import sys

# release file (after the version) -> site file, os, arch, label; os and arch
# are Go's names, which the manifest has used since the Go bridge
FILES = [
    ("windows-x64.exe", "uaham-bridge_windows_amd64.exe", "windows", "amd64", "Windows (64-bit)"),
    ("windows-arm64.exe", "uaham-bridge_windows_arm64.exe", "windows", "arm64", "Windows (ARM64)"),
    ("macos-arm64", "uaham-bridge_darwin_arm64", "darwin", "arm64", "macOS (Apple Silicon)"),
    ("macos-x64", "uaham-bridge_darwin_amd64", "darwin", "amd64", "macOS (Intel)"),
    ("linux-amd64", "uaham-bridge_linux_amd64", "linux", "amd64", "Linux (64-bit)"),
    ("linux-arm64", "uaham-bridge_linux_arm64", "linux", "arm64", "Linux ARM64 / Raspberry Pi"),
    ("linux-arm", "uaham-bridge_linux_arm", "linux", "arm", "Linux ARMv7 / Raspberry Pi 2"),
]
INSTALLERS = [
    ("windows-x64-setup.exe", "uaham-bridge_windows_amd64_setup.exe", "windows", "amd64", "setup", "Windows (64-bit)"),
    ("windows-arm64-setup.exe", "uaham-bridge_windows_arm64_setup.exe", "windows", "arm64", "setup", "Windows (ARM64)"),
    ("macos-universal.dmg", "uaham-bridge_darwin_universal.dmg", "darwin", "universal", "dmg", "macOS"),
    ("linux-amd64.deb", "uaham-bridge_linux_amd64.deb", "linux", "amd64", "deb", "Debian / Ubuntu (64-bit)"),
    ("linux-arm64.deb", "uaham-bridge_linux_arm64.deb", "linux", "arm64", "deb", "Debian / Raspberry Pi OS (ARM64)"),
    ("linux-armhf.deb", "uaham-bridge_linux_arm.deb", "linux", "arm", "deb", "Raspberry Pi OS (32-bit)"),
]


def notes(path: pathlib.Path) -> dict:
    """The «# Українська» and «# English» sections of the release notes."""
    text = path.read_text(encoding="utf-8")
    sections = {}
    for heading, key in (("Українська", "uk"), ("English", "en")):
        match = re.search(rf"^# {heading}\s*$(.*?)(?=^# |\Z)", text, re.M | re.S)
        if not match:
            sys.exit(f"{path} has no '# {heading}' section")
        sections[key] = match.group(1).strip()
    return sections


def entry(source: pathlib.Path, target: pathlib.Path, **fields) -> dict:
    shutil.copyfile(source, target)
    if target.suffix not in (".exe", ".deb", ".dmg"):
        target.chmod(0o755)
    data = target.read_bytes()
    return {"file": target.name, **fields, "size": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def main() -> None:
    assets, version, notes_file, site = (pathlib.Path(a) for a in sys.argv[1:5])
    version = str(version)
    site.mkdir(parents=True, exist_ok=True)
    missing = [
        f"uaham-bridge-{version}-{suffix}"
        for suffix, *_ in FILES + INSTALLERS
        if not (assets / f"uaham-bridge-{version}-{suffix}").is_file()
    ]
    if missing:
        sys.exit("missing: " + ", ".join(missing))
    files = [
        entry(assets / f"uaham-bridge-{version}-{suffix}", site / name, os=os_, arch=arch, label=label)
        for suffix, name, os_, arch, label in FILES
    ]
    installers = [
        entry(assets / f"uaham-bridge-{version}-{suffix}", site / name, os=os_, arch=arch, kind=kind, label=label)
        for suffix, name, os_, arch, kind, label in INSTALLERS
    ]
    manifest = {
        "version": version,
        "builtAt": datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0).isoformat(),
        "notes": notes(notes_file),
        "files": files,
        "installers": installers,
    }
    (site / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    for item in files + installers:
        print(f"{item['file']:42} {item['size']:>10}  {item['sha256']}")


if __name__ == "__main__":
    main()
