import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]


class UserInstallerTests(unittest.TestCase):
    def make_bundle(self, directory: Path) -> Path:
        bundle = directory / "bundle"
        bundle.mkdir()
        (bundle / "afsun").write_text("#!/bin/sh\necho 'afsun 9.9.9-test'\n")
        (bundle / "afsun").chmod(0o755)
        (bundle / "config.toml").write_text("version = 1\n")
        (bundle / "README.md").write_text("readme\n")
        (bundle / "usage.md").write_text("usage\n")
        (bundle / "LICENSE").write_text("GPL-3.0-or-later test license\n")
        (bundle / "THIRD_PARTY_NOTICES.md").write_text("third-party notice test\n")
        shutil.copy2(ROOT / "packaging/install-user.sh", bundle / "install.sh")
        shutil.copy2(ROOT / "packaging/uninstall-user.sh", bundle / "uninstall.sh")
        for file in [
            "architecture/0021-hardware-bound-external-input.md",
            "architecture/0022-native-text-streaming.md",
            "examples/external_keyboard.py",
            "examples/keyboard_stream.py",
            "examples/demo_text_producer.py",
            "examples/llm_stream_producer.py",
            "examples/native_stream.rs",
            "releases/v9.9.9-test.md",
        ]:
            target = bundle / "docs" / file
            target.parent.mkdir(parents=True, exist_ok=True)
            source = ROOT / "docs" / file
            if source.is_file():
                shutil.copy2(source, target)
            else:
                target.write_text("test release documentation\n")
        return bundle

    def test_user_install_and_remove_preserve_user_configuration(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            top = Path(temp)
            bundle = self.make_bundle(top)
            home = top / "home"
            config = home / ".config/afsun/config.toml"
            config.parent.mkdir(parents=True)
            config.write_text("owner configuration sentinel\n")
            config.chmod(0o600)
            env = os.environ.copy()
            env["HOME"] = str(home)
            env.pop("PREFIX", None)

            install = subprocess.run(
                ["sh", str(bundle / "install.sh")],
                env=env,
                text=True,
                capture_output=True,
                check=False,
            )
            self.assertEqual(install.returncode, 0, install.stderr)
            binary = home / ".local/bin/afsun"
            self.assertTrue(binary.is_file())
            self.assertTrue(os.access(binary, os.X_OK))
            self.assertEqual((home / ".local/share/afsun/config.toml").read_text(), "version = 1\n")
            self.assertTrue((home / ".local/share/doc/afsun/LICENSE").is_file())
            self.assertTrue((home / ".local/share/doc/afsun/THIRD_PARTY_NOTICES.md").is_file())
            self.assertTrue((home / ".local/share/doc/afsun/examples/llm_stream_producer.py").is_file())
            self.assertTrue((home / ".local/share/doc/afsun/docs/releases/v9.9.9-test.md").is_file())
            self.assertEqual(config.read_text(), "owner configuration sentinel\n")
            self.assertFalse(config.stat().st_mode & 0o077)

            remove = subprocess.run(
                ["sh", str(bundle / "uninstall.sh")],
                env=env,
                text=True,
                capture_output=True,
                check=False,
            )
            self.assertEqual(remove.returncode, 0, remove.stderr)
            self.assertFalse(binary.exists())
            self.assertFalse((home / ".local/share/doc/afsun/examples/llm_stream_producer.py").exists())
            self.assertFalse((home / ".local/share/doc/afsun/docs/releases/v9.9.9-test.md").exists())
            self.assertFalse((home / ".local/share/afsun/config.toml").exists())
            self.assertFalse((home / ".local/share/doc/afsun/LICENSE").exists())
            self.assertFalse((home / ".local/share/doc/afsun/THIRD_PARTY_NOTICES.md").exists())
            self.assertEqual(config.read_text(), "owner configuration sentinel\n")

    def test_installer_rejects_relative_prefix_without_writing(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            bundle = self.make_bundle(Path(temp))
            env = os.environ.copy()
            env["HOME"] = temp
            env["PREFIX"] = "relative-prefix"
            result = subprocess.run(
                ["sh", str(bundle / "install.sh")],
                env=env,
                text=True,
                capture_output=True,
                check=False,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("absolute path", result.stderr)
            self.assertFalse((Path(temp) / "relative-prefix").exists())

    def test_installer_requires_documentation_for_bundled_version(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            top = Path(temp)
            bundle = self.make_bundle(top)
            (bundle / "docs/releases/v9.9.9-test.md").unlink()
            env = os.environ.copy()
            env["HOME"] = str(top / "home")
            env["PREFIX"] = str(top / "prefix")
            result = subprocess.run(
                ["sh", str(bundle / "install.sh")],
                env=env,
                text=True,
                capture_output=True,
                check=False,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("missing", result.stderr)
            self.assertFalse((top / "prefix/bin/afsun").exists())

    def test_incomplete_archive_is_rejected_without_writing(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            bundle = Path(temp) / "bundle"
            bundle.mkdir()
            env = os.environ.copy()
            env["HOME"] = temp
            env["PREFIX"] = str(Path(temp) / "prefix")
            result = subprocess.run(
                ["sh", str(ROOT / "packaging/install-user.sh")],
                cwd=bundle,
                env=env,
                text=True,
                capture_output=True,
                check=False,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse((Path(temp) / "prefix").exists())


if __name__ == "__main__":
    unittest.main()
