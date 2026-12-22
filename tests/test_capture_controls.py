"""Offline checks for the temporary diagnostic, never accessing input devices."""

import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest import mock

spec = importlib.util.spec_from_file_location(
    "capture", Path(__file__).resolve().parents[1] / "tools/capture-controls.py"
)
capture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(capture)


class CaptureTests(unittest.TestCase):
    @mock.patch("builtins.print")
    def test_grabs_only_evdev_and_closes_all_descriptors(self, _output):
        nodes = list(map(Path, ["/dev/hidraw3", "/dev/input/event9", "/dev/input/event10"]))
        for failure in (None, OSError, KeyboardInterrupt):
            with (
                self.subTest(failure=failure),
                mock.patch.object(capture, "open_remote", side_effect=[11, 12, 13]),
                mock.patch.object(capture, "usb_parent", return_value="1-7"),
                mock.patch.object(capture.selectors, "DefaultSelector") as selector,
                mock.patch.object(capture.fcntl, "ioctl") as ioctl,
                mock.patch.object(capture.os, "close") as close,
            ):
                if failure is OSError:
                    ioctl.side_effect = [None, OSError("busy")]
                if failure is KeyboardInterrupt:
                    selector.return_value.__enter__.return_value.select.side_effect = KeyboardInterrupt
                if failure:
                    with self.assertRaises(failure):
                        capture.capture(nodes, 1, grab=True)
                else:
                    capture.capture(nodes, 0, grab=True)
                self.assertEqual(ioctl.call_args_list, [
                    mock.call(12, capture.EVIOCGRAB, 1),
                    mock.call(13, capture.EVIOCGRAB, 1),
                ])
                self.assertEqual(close.call_args_list, [mock.call(i) for i in (11, 12, 13)])

    def test_refuses_missing_or_ambiguous_remote(self):
        with mock.patch.object(capture, "usb_parent", side_effect=["a", "b"]), mock.patch.object(capture.fcntl, "ioctl") as ioctl:
            with self.assertRaises(OSError):
                capture.grab_remote([])
            with self.assertRaises(OSError):
                capture.grab_remote([(11, "first"), (12, "second")])
            ioctl.assert_not_called()

    def test_labels_are_stable_in_any_order(self):
        reports = "011d 0200 0112 002c 0100 0111 0400 003e 031d 0116 0156 0157".split()
        expected = [*"ABCDEFGHIJ", "Dial -", "Dial +"]
        for index in [9, 0, 9, *range(12)]:
            data = bytes.fromhex("06" + reports[index]) + bytes(5)
            self.assertEqual(capture.report_label(data), expected[index])
            self.assertIsNone(capture.report_label(bytes([6]) + bytes(7)))

    def test_combined_and_unrelated_reports_do_not_get_letters(self):
        self.assertIn("combined", capture.report_label(bytes.fromhex("06 01 1d 2c 00 00 00 00")))
        self.assertIsNone(capture.report_label(bytes.fromhex("05 01 1d 00 00 00 00 00")))
        self.assertIsNone(capture.report_label(b""))

    @mock.patch("builtins.print")
    def test_dial_compares_streams_until_enter(self, output):
        test = capture.DialTest()
        raw = Path("/dev/hidraw3")
        plus = bytes.fromhex("06 01 57 00 00 00 00 00")
        minus = bytes.fromhex("06 01 56 00 00 00 00 00")
        test.record(1, raw, bytes.fromhex("06 01 1d 00 00 00 00 00"))
        self.assertIsNone(test.started)
        test.record(2, raw, plus)
        test.record(2.001, raw, minus)
        test.record(2.002, raw, plus)
        events = b"".join(capture.EVENT.pack(2, i, 1, code, value)
                          for i, (code, value) in enumerate([(78, 1), (78, 2), (78, 0), (74, 1)]))
        test.record(2.003, Path("/dev/input/event10"), events)
        live = [call.args[0].strip() for call in output.call_args_list
                if "  Dial " in call.args[0] and call.kwargs.get("file") is capture.sys.stderr]
        self.assertEqual(live, ["0.000s  Dial +", "0.001s  Dial -  <-- OPPOSITE", "0.002s  Dial +"])
        self.assertEqual(test.counts[("+", "raw")], [2, 1])
        self.assertEqual(test.counts[("+", "evdev")], [1, 1])
        test.record(900, raw, plus)
        self.assertEqual(test.counts[("+", "raw")], [3, 1])
        self.assertFalse(test.advance())
        self.assertIsNone(test.started)
        test.record(940, raw, minus)
        test.record(941, raw, plus)
        self.assertEqual(test.counts[("-", "raw")], [1, 1])
        self.assertTrue(test.advance())

    @mock.patch("builtins.print")
    def test_dial_trace_preserves_neutral_and_ctrl_and_key_releases(self, output):
        test = capture.DialTest()
        test.record(1, Path("/dev/hidraw3"), bytes([6]) + bytes(7))
        events = b"".join(capture.EVENT.pack(1, i, 1, code, value)
                          for i, (code, value) in enumerate([(29, 1), (74, 1), (74, 0), (29, 0)]))
        test.record(1.1, Path("/dev/input/event10"), events)
        lines = [c.args[0] for c in output.call_args_list if c.args[0].startswith("trace ")]
        self.assertIn("report=0600000000000000", lines[0])
        self.assertIn("kernel_us=1000002 type=1 code=74 value=0", lines[3])
        self.assertIn("code=29 value=0", lines[4])
        self.assertEqual(test.counts[("+", "evdev")], [0, 1])

    @mock.patch("builtins.print")
    def test_dial_rejects_dropped_events(self, _output):
        with self.assertRaises(ValueError):
            capture.DialTest().record(0, Path("/dev/input/event10"),
                                      capture.EVENT.pack(0, 0, 0, 3, 0))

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
