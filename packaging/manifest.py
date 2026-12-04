#!/usr/bin/env python3
"""The manifest of a release.

    manifest.py <release assets> <version> <release notes> <manifest.json>

Writes the manifest.json that is published with the release itself. The site
reads it from https://github.com/CyberDev-space/uaham-bridge/releases/latest/download/manifest.json,
serves it at /api/v1/bridge/releases, and sends every download to the file of
this release on GitHub: the files are never copied anywhere else.

`files` are the bare programs, which the Go bridge 1.x and copies run without
installing update themselves with; `installers` what an installed copy is
updated with, and what the download page offers first. os and arch are Go's
names, which the manifest has used since the Go bridge.

Every file of the release has to be there, or nothing is written.
"""

import datetime
import hashlib
import json
import pathlib
import re
import sys

# release file (after the version) -> os, arch, label
FILES = [
    ("windows-x64.exe", "windows", "amd64", "Windows (64-bit)"),
    ("windows-arm64.exe", "windows", "arm64", "Windows (ARM64)"),
    ("macos-arm64", "darwin", "arm64", "macOS (Apple Silicon)"),
    ("macos-x64", "darwin", "amd64", "macOS (Intel)"),
    ("linux-amd64", "linux", "amd64", "Linux (64-bit)"),
    ("linux-arm64", "linux", "arm64", "Linux ARM64 / Raspberry Pi"),
    ("linux-arm", "linux", "arm", "Linux ARMv7 / Raspberry Pi 2"),
]
# ... -> os, arch, kind, label
INSTALLERS = [
    ("windows-x64-setup.exe", "windows", "amd64", "setup", "Windows (64-bit)"),
    ("windows-arm64-setup.exe", "windows", "arm64", "setup", "Windows (ARM64)"),
    ("macos-universal.dmg", "darwin", "universal", "dmg", "macOS"),
    ("linux-amd64.deb", "linux", "amd64", "deb", "Debian / Ubuntu (64-bit)"),
    ("linux-arm64.deb", "linux", "arm64", "deb", "Debian / Raspberry Pi OS (ARM64)"),
    ("linux-armhf.deb", "linux", "arm", "deb", "Raspberry Pi OS (32-bit)"),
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


def entry(source: pathlib.Path, **fields) -> dict:
    data = source.read_bytes()
    return {"file": source.name, **fields, "size": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def main() -> None:
    assets, version, notes_file, out = (pathlib.Path(a) for a in sys.argv[1:5])
    version = str(version)
    missing = [
        f"uaham-bridge-{version}-{suffix}"
        for suffix, *_ in FILES + INSTALLERS
        if not (assets / f"uaham-bridge-{version}-{suffix}").is_file()
    ]
    if missing:
        sys.exit("missing: " + ", ".join(missing))
    files = [
        entry(assets / f"uaham-bridge-{version}-{suffix}", os=os_, arch=arch, label=label)
        for suffix, os_, arch, label in FILES
    ]
    installers = [
        entry(assets / f"uaham-bridge-{version}-{suffix}", os=os_, arch=arch, kind=kind, label=label)
        for suffix, os_, arch, kind, label in INSTALLERS
    ]
    manifest = {
        "version": version,
        "builtAt": datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0).isoformat(),
        "notes": notes(notes_file),
        "files": files,
        "installers": installers,
    }
    out.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    for item in files + installers:
        print(f"{item['file']:42} {item['size']:>10}  {item['sha256']}")


if __name__ == "__main__":
    main()
