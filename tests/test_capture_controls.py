"""Offline checks for the temporary diagnostic, never accessing input devices."""

import importlib.util
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location(
    "capture", Path(__file__).resolve().parents[1] / "tools/capture-controls.py"
)
capture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(capture)


class CaptureTests(unittest.TestCase):
    def test_signed_event_values_and_multiple_records(self):
        first = capture.EVENT.pack(1, 200, 2, 8, -1)
        second = capture.EVENT.pack(1, 201, 0, 0, 0)
        self.assertEqual(
            capture.decode_events(first + second),
            [(1, 200, 2, 8, -1), (1, 201, 0, 0, 0)],
        )
        with self.assertRaises(ValueError):
            capture.decode_events(first[:-1])

    def test_identity_filter_requires_exact_usb_identity(self):
        with tempfile.TemporaryDirectory() as directory:
            parent = Path(directory)
            child = parent / "input/event10"
            child.mkdir(parents=True)
            for identity in ["HID_ID=0003:000028BD:00000203", "HID_ID=0005:000028BD:00000202", "HID_NAME=Shortcut Remote"]:
                (parent / "uevent").write_text(identity + "\n")
                self.assertFalse(capture.is_remote(child))
            (parent / "uevent").write_text(capture.IDENTITY.lower() + "\n")
            self.assertTrue(capture.is_remote(child))

    def test_regular_file_cannot_be_used_as_input(self):
        with tempfile.NamedTemporaryFile() as file:
            with self.assertRaises(PermissionError):
                capture.open_remote(Path(file.name))


if __name__ == "__main__":
    unittest.main()
