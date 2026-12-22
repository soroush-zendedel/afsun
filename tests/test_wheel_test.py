import unittest
from types import SimpleNamespace
from unittest.mock import Mock, patch

from tools import wheel_test as wheel


class WheelTests(unittest.TestCase):
    def test_default_window_uses_last_accepted_event(self):
        correction = wheel.WheelFilter()
        for code, unit in [(8, 1), (11, 120)]:
            self.assertTrue(correction.accept(0, code, unit))
            self.assertTrue(correction.accept(1000, code, unit))
            self.assertFalse(correction.accept(9000, code, -unit))
            self.assertTrue(correction.accept(11000, code, -unit))

    def test_window_extension_and_disable(self):
        for window, accepted in [(0, True), (10, True), (20, False)]:
            correction = wheel.WheelFilter(window)
            correction.accept(0, 8, 1)
            self.assertEqual(correction.accept(15000, 8, -1), accepted)
        with self.assertRaises(ValueError):
            wheel.WheelFilter(-1)

    def test_live_preserves_motion_buttons_pan_and_sync(self):
        events = [(2, 8, 1), (2, 11, 120), (2, 8, -1), (2, 11, -120),
                  (2, 0, -1), (1, 272, 1), (2, 6, 1), (1, 272, 0), (0, 0, 0)]
        data = wheel.EVENT.pack(0, 1, 2, 0, 77)
        data += b"".join(wheel.EVENT.pack(1, i, *event) for i, event in enumerate(events))
        self.assertEqual(list(wheel.filtered_events(data, wheel.WheelFilter(), 100)),
                         events[:2] + events[4:])

    def test_mouse_report_only_decodes_vertical_wheel(self):
        for report_id in (1, 2, 5):
            self.assertEqual(wheel.raw_wheel(bytes([report_id]) + bytes([255]) * 6), 0)
        self.assertEqual(wheel.raw_wheel(bytes.fromhex("03 01 ff ff ff ff 01")), -1)
        self.assertEqual(wheel.raw_wheel(bytes.fromhex("03 01 ff ff ff 00 01")), 0)
        with self.assertRaises(ValueError):
            wheel.raw_wheel(b"\x03")

    @patch("builtins.print")
    def test_compare_raw_reports_with_standard_wheel_only(self, output):
        selector = Mock()
        selector.select.return_value = [(SimpleNamespace(fd=fd), 1) for fd in (43, 42, 0)]
        evdev = wheel.EVENT.pack(1, 0, 2, 8, 1) + wheel.EVENT.pack(1, 0, 2, 11, 120)
        for value, match in [(1, True), (255, False)]:
            report = bytes([3, 0, 0, 0, 0, value, 0])
            with patch.object(wheel.os, "read", side_effect=[report, evdev, b"\n"]):
                wheel.phase(selector, 42, "+", 43)
            self.assertIn(f"identical sequences={match}", output.call_args.args[0])

    def test_receiver_keyboard_and_shared_nodes_are_rejected(self):
        self.assertTrue(wheel.mouse_only(0x1943, 0x1f << 272))
        self.assertFalse(wheel.mouse_only(0, 1 << 30))
        self.assertFalse(wheel.mouse_only(0x1943, (1 << 272) | (1 << 30)))

    def test_only_vertical_wheel_data_survives(self):
        data = b"".join(wheel.EVENT.pack(1, 2, kind, code, value)
                        for kind, code, value in [(1, 272, 1), (2, 0, 4), (2, 6, 1),
                                                  (2, 8, -1), (2, 11, -120)])
        self.assertEqual(list(wheel.wheel_events(data)), [(1000002, 8, -1), (1000002, 11, -120)])

    def test_dropped_events_abort_phase(self):
        with self.assertRaises(ValueError):
            list(wheel.wheel_events(wheel.EVENT.pack(0, 0, 0, 3, 0)))

    def test_wrong_device_refused_before_configuration(self):
        with patch.object(wheel.fcntl, "ioctl", return_value=bytes(8)) as ioctl:
            with self.assertRaises(ValueError):
                wheel.configure(42)
            ioctl.assert_called_once()

    @patch("builtins.print")
    def test_both_phases_count_only_standard_units(self, output):
        selector = Mock()
        selector.select.return_value = [(SimpleNamespace(fd=42), 1), (SimpleNamespace(fd=0), 1)]
        for direction, sign in [("+", 1), ("-", -1)]:
            data = b"".join(wheel.EVENT.pack(0, 0, 2, code, value)
                            for code, value in [(8, 2 * sign), (11, 240 * sign), (8, -sign)])
            with patch.object(wheel.os, "read", side_effect=[data, b"\n"]):
                wheel.phase(selector, 42, direction)
            output.assert_any_call(f"Phase {direction}: opposite=1/3 (33.33%)", flush=True)
