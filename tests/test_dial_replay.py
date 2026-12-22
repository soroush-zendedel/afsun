import unittest

from tools.dial_replay import DirectionLock, phases, score


class ReplayTests(unittest.TestCase):
    def test_synthetic_reversal_and_idle_reset(self):
        for idle, count in [(50, 3), (100, 5), (200, 10)]:
            lock = DirectionLock(idle, count)
            self.assertTrue(lock.accept(0, "+"))
            decisions = [lock.accept(i * 10000, "-") for i in range(1, count + 1)]
            self.assertEqual(decisions, [False] * (count - 1) + [True])
            self.assertTrue(lock.accept(count * 10000 + idle * 1000, "+"))

    def test_correct_sign_breaks_opposite_streak(self):
        stream = list(enumerate("+--+--+"))
        self.assertEqual(score(stream, "+", 100, 3), (3, 0))

    def test_wrong_initial_lock_can_starve_correct_direction(self):
        self.assertEqual(score(list(enumerate("-++++-++++")), "+", 200, 10), (0, 2))

    def test_only_raw_reports_and_independent_phase_clocks(self):
        streams = phases([
            "1.000 phase=+ raw /dev/hidraw3 sign=+ gap_us=- expected",
            "1.001 phase=+ evdev /dev/input/event10 sign=+ gap_us=- expected",
            "0.000 phase=- raw /dev/hidraw3 sign=+ gap_us=- opposite",
        ])
        self.assertEqual(streams, {"+": [(1000000, "+")], "-": [(0, "+")]})
