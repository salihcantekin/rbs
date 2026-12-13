#!/usr/bin/env python3
"""Prints the CHANGELOG.md section of one version, for the release notes.

Usage: release-notes.py <version> <CHANGELOG.md>

The section starts at a heading `## [<version>]` and ends at the next `## ` heading.
Fails when the section is missing or empty, so a release never ships without notes.
"""
import re
import sys


def section(version: str, text: str) -> str:
    lines = text.splitlines()
    start = None
    for i, line in enumerate(lines):
        if re.match(rf"^## \[{re.escape(version)}\]", line):
            start = i + 1
            break
    if start is None:
        raise SystemExit(f"CHANGELOG has no '## [{version}]' section")
    body = []
    for line in lines[start:]:
        if line.startswith("## "):
            break
        body.append(line)
    out = "\n".join(body).strip()
    if not out:
        raise SystemExit(f"CHANGELOG section for {version} is empty")
    return out


def main() -> None:
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    version, path = sys.argv[1], sys.argv[2]
    with open(path, encoding="utf-8") as f:
        notes = section(version, f.read())
    print(notes)
    print()
    print("Downloads are not code-signed yet. On Windows choose More info > Run anyway the first")
    print("time. On macOS 15 and later, try to open RBS.app once, then press Open Anyway in")
    print("System Settings > Privacy & Security (right-click > Open no longer works there); on")
    print("macOS 14 and earlier, right-click RBS.app and choose Open. The macOS Intel (x64) build")
    print("is untested. Check each zip against its .sha256.")
    print("Third-party licences: THIRD_PARTY_LICENSES.txt below.")


if __name__ == "__main__":
    main()
