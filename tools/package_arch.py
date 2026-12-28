#!/usr/bin/env python3
"""Architecture naming and ELF checks shared by package validation and tests."""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path


ARCHITECTURES = {
    "x86_64": {
        "debian": "amd64",
        "elf_machine": "Advanced Micro Devices X86-64",
    },
    "aarch64": {
        "debian": "arm64",
        "elf_machine": "AArch64",
    },
}


def expected_artifacts(version: str, machine_arch: str, deb_arch: str) -> tuple[str, str]:
    expected = ARCHITECTURES.get(machine_arch)
    if expected is None:
        raise ValueError(f"unsupported uname architecture: {machine_arch!r}")
    if deb_arch != expected["debian"]:
        raise ValueError(
            f"Debian architecture mismatch: uname -m {machine_arch!r} "
            f"requires dpkg architecture {expected['debian']!r}; observed {deb_arch!r}"
        )
    return (
        f"afsun-v{version}-linux-{machine_arch}.tar.gz",
        f"afsun-v{version}-linux-{deb_arch}.deb",
    )


def parse_readelf_machine(output: str) -> str:
    match = re.search(r"^\s*Machine:\s*(.*?)\s*$", output, re.MULTILINE)
    if match is None or not match.group(1):
        raise ValueError("readelf -h output has no non-empty Machine field")
    return match.group(1)


def validate_elf_machine(machine_arch: str, observed_elf_machine: str) -> None:
    expected = ARCHITECTURES.get(machine_arch)
    if expected is None:
        raise ValueError(f"unsupported uname architecture: {machine_arch!r}")
    expected_elf = expected["elf_machine"]
    if observed_elf_machine != expected_elf:
        raise ValueError(
            f"ELF machine mismatch for {machine_arch!r}: "
            f"expected {expected_elf!r}; observed {observed_elf_machine!r}"
        )


def main(argv: list[str] | None = None) -> int:
    args = sys.argv[1:] if argv is None else argv
    if len(args) != 6:
        print(
            "usage: package_arch.py VERSION UNAME_ARCH DEB_ARCH ARCHIVE_PATH DEB_PATH ELF_BINARY",
            file=sys.stderr,
        )
        return 2
    version, machine_arch, deb_arch, archive_path, deb_path, binary_path = args
    try:
        expected_archive, expected_deb = expected_artifacts(
            version, machine_arch, deb_arch
        )
        for label, expected, actual in (
            ("archive filename", expected_archive, Path(archive_path).name),
            ("Debian filename", expected_deb, Path(deb_path).name),
        ):
            if actual != expected:
                raise ValueError(f"{label}: expected {expected!r}; observed {actual!r}")
        result = subprocess.run(
            ["readelf", "-h", binary_path],
            check=True,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        observed_elf = parse_readelf_machine(result.stdout)
        validate_elf_machine(machine_arch, observed_elf)
    except (OSError, subprocess.CalledProcessError, ValueError) as error:
        print(f"Package architecture validation failed: {error}", file=sys.stderr)
        return 1
    print(
        f"Architecture OK: uname={machine_arch}, dpkg={deb_arch}, "
        f"ELF={observed_elf}, archive={expected_archive}, Debian={expected_deb}"
    )
    return 0
if __name__ == "__main__":
    raise SystemExit(main())
