"""Offline replay checks for the non-production dial-center candidate model."""

import importlib.util
from pathlib import Path
import sys
import unittest

spec = importlib.util.spec_from_file_location(
    "center_candidate",
    Path(__file__).resolve().parents[1] / "tools/center-candidate.py",
)
center = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = center
spec.loader.exec_module(center)


class CenterCandidateTests(unittest.TestCase):
    def test_owner_capture_pairs_center_edges_across_k1_and_k5_events(self):
        trace = """\
5280928 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00] keyboard · USB hypothesis []
5829001 us INPUT /dev/input/event9 type=1 code=29 value=1
5829025 us INPUT /dev/input/event9 type=1 code=44 value=1
5829034 us ID=06 [06, 01, 1d, 00, 00, 00, 00, 00] keyboard · USB hypothesis [(\"K1\", true)]
5993063 us INPUT /dev/input/event9 type=1 code=29 value=0
5993067 us INPUT /dev/input/event9 type=1 code=44 value=0
5993075 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00] keyboard · USB hypothesis [(\"K1\", false)]
8273056 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00] keyboard · USB hypothesis []
18578003 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00] keyboard · USB hypothesis []
20086144 us INPUT /dev/input/event9 type=1 code=29 value=1
20086153 us ID=06 [06, 01, 00, 00, 00, 00, 00, 00] keyboard · USB hypothesis [(\"K5\", true)]
20251152 us INPUT /dev/input/event9 type=1 code=29 value=0
20251160 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00] keyboard · USB hypothesis [(\"K5\", false)]
20896135 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00] keyboard · USB hypothesis []
"""
        rows, has_evdev = center.classify(trace)
        self.assertTrue(has_evdev)
        self.assertEqual(
            [row.label for row in rows],
            ["candidate-press", "ordinary-release", "candidate-release",
             "candidate-press", "ordinary-release", "candidate-release"],
        )
        self.assertEqual(center.summary(rows),
                         "candidate press edges=2, release edges=2, paired clicks=2")

    def test_async_evdev_records_after_raw_neutral_are_correlated(self):
        trace = """\
100000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
100020 us INPUT /dev/input/event9 type=1 code=29 value=0
"""
        rows, _ = center.classify(trace, window_us=25_000)
        self.assertEqual([row.label for row in rows], ["ordinary-release"])

    def test_rapid_dial_reversal_release_neutrals_are_suppressed_by_evdev_correlation(self):
        trace = """\
12428067 us ID=06 [06, 01, 57, 00, 00, 00, 00, 00]
12443895 us INPUT /dev/input/event9 type=1 code=29 value=0
12443896 us INPUT /dev/input/event9 type=1 code=78 value=0
12443898 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
12450903 us ID=06 [06, 01, 56, 00, 00, 00, 00, 00]
12457851 us INPUT /dev/input/event9 type=1 code=74 value=0
12457854 us INPUT /dev/input/event9 type=1 code=74 value=1
12457855 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
12472953 us INPUT /dev/input/event9 type=1 code=74 value=0
12472959 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
"""
        rows, _ = center.classify(trace, window_us=25_000)
        self.assertEqual([row.label for row in rows],
                         ["ordinary-release", "ordinary-release", "ordinary-release"])

    def test_previous_post_dial_neutral_bursts_create_false_candidates(self):
        trace = """\
100000 us ID=06 [06, 01, 57, 00, 00, 00, 00, 00]
101000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
201000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
301000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
500000 us ID=06 [06, 01, 56, 00, 00, 00, 00, 00]
501000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
601000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
701000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
801000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
901000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
1001000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
1101000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
1201000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
1301000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
1401000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
1501000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
1601000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]
"""
        rows, has_evdev = center.classify(trace)
        self.assertFalse(has_evdev)
        # The first neutral after each dial report is conservatively suppressed.
        # The remaining duplicate neutrals still look like six false clicks
        # plus one unmatched press to this deliberately permissive model.
        self.assertEqual(center.summary(rows),
                         "candidate press edges=7, release edges=6, paired clicks=6")

    def test_one_missing_center_edge_cannot_be_recovered_from_raw_sequence(self):
        # Whether this lone neutral is a lost press or a lost release is not
        # observable, so the permissive offline hypothesis labels it a press.
        rows, _ = center.classify(
            "100000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]\n"
        )
        self.assertEqual([row.label for row in rows], ["candidate-press"])

    def test_reconnect_starts_a_new_unknown_neutral_phase(self):
        neutral = "100000 us ID=06 [06, 00, 00, 00, 00, 00, 00, 00]\n"
        before_disconnect, _ = center.classify(neutral)
        after_reconnect, _ = center.classify(neutral)
        self.assertEqual(before_disconnect[0].label, "candidate-press")
        self.assertEqual(after_reconnect[0].label, "candidate-press")


if __name__ == "__main__":
    unittest.main()
