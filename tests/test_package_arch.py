import sys
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))

import package_arch  # noqa: E402


class PackageArchitectureTests(unittest.TestCase):
    def test_x86_64_uses_amd64_package_and_x86_64_archive_names(self) -> None:
        self.assertEqual(
            package_arch.expected_artifacts("0.1.0-alpha.1", "x86_64", "amd64"),
            (
                "afsun-v0.1.0-alpha.1-linux-x86_64.tar.gz",
                "afsun-v0.1.0-alpha.1-linux-amd64.deb",
            ),
        )

    def test_aarch64_uses_arm64_package_and_aarch64_archive_names(self) -> None:
        self.assertEqual(
            package_arch.expected_artifacts("0.1.0-alpha.1", "aarch64", "arm64"),
            (
                "afsun-v0.1.0-alpha.1-linux-aarch64.tar.gz",
                "afsun-v0.1.0-alpha.1-linux-arm64.deb",
            ),
        )

    def test_x86_64_rejects_arm64_debian_metadata(self) -> None:
        with self.assertRaisesRegex(ValueError, "requires dpkg architecture"):
            package_arch.expected_artifacts("0.1.0", "x86_64", "arm64")

    def test_aarch64_rejects_amd64_debian_metadata(self) -> None:
        with self.assertRaisesRegex(ValueError, "requires dpkg architecture"):
            package_arch.expected_artifacts("0.1.0", "aarch64", "amd64")

    def test_elf_machine_is_checked_for_each_supported_architecture(self) -> None:
        package_arch.validate_elf_machine("x86_64", "Advanced Micro Devices X86-64")
        package_arch.validate_elf_machine("aarch64", "AArch64")
        with self.assertRaisesRegex(ValueError, "ELF machine mismatch"):
            package_arch.validate_elf_machine("aarch64", "Advanced Micro Devices X86-64")

    def test_readelf_machine_parser_requires_machine_field(self) -> None:
        self.assertEqual(
            package_arch.parse_readelf_machine(
                "ELF Header:\n  Class: ELF64\n  Machine: AArch64\n"
            ),
            "AArch64",
        )
        with self.assertRaisesRegex(ValueError, "no non-empty Machine field"):
            package_arch.parse_readelf_machine("ELF Header:\n  Class: ELF64\n")


if __name__ == "__main__":
    unittest.main()
