#!/usr/bin/env python3
"""Build a distributable dependency license notice from Cargo's locked sources."""
from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path


def main() -> int:
    if len(sys.argv) != 2:
        print(f"usage: {sys.argv[0]} OUTPUT", file=sys.stderr)
        return 2
    metadata = subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1"],
        check=True,
        text=True,
        stdout=subprocess.PIPE,
    )
    packages = json.loads(metadata.stdout)["packages"]
    dependencies = sorted(
        (package for package in packages if package.get("source")),
        key=lambda package: (package["name"], package["version"]),
    )
    sections = [
        "# Third-party license notices",
        "",
        "Generated from the exact dependency graph in Cargo.lock. This file",
        "includes license and copyright notice files distributed with each",
        "dependency source package.",
        "",
    ]
    missing = []
    for package in dependencies:
        root = Path(package["manifest_path"]).parent
        prefixes = ("license", "copying", "copyright", "notice", "authors")
        files = sorted(
            path
            for path in root.iterdir()
            if path.is_file() and path.name.casefold().startswith(prefixes)
        )
        if not files and package.get("license_file"):
            license_file = Path(package["license_file"])
            if not license_file.is_absolute():
                license_file = root / license_file
            if license_file.is_file():
                files = [license_file]
        if not files:
            missing.append(
                f"{package['name']} {package['version']} ({package.get('license')})"
            )
            continue
        sections.extend(
            [
                f"## {package['name']} {package['version']}",
                "",
                f"SPDX expression: {package.get('license') or 'not declared'}",
                f"Source: {package['source']}",
                "",
            ]
        )
        for path in files:
            sections.extend(
                [f"Notice file: {path.name}", ""]
            )
            sections.extend(
                "    " + line
                for line in path.read_text(
                    encoding="utf-8", errors="replace"
                ).rstrip().splitlines()
            )
            sections.append("")
    if missing:
        print("No distributable license/notice file found for:", file=sys.stderr)
        for package in missing:
            print(f"  {package}", file=sys.stderr)
        return 1
    output = Path(sys.argv[1])
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text("\n".join(sections).rstrip() + "\n", encoding="utf-8")
    print(f"Wrote notices for {len(dependencies)} locked dependencies to {output}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
