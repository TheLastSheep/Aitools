#!/usr/bin/env python3
"""Exercise frame-report parsing and budget decisions without a desktop."""

from contextlib import redirect_stdout
import io
from pathlib import Path
import runpy
import unittest


runner = runpy.run_path(str(Path(__file__).with_name("wake_frame_smoke.py")))
parse_observations = runner["parse_observations"]
check_empty_budget = runner["check_empty_budget"]


class FrameGateTests(unittest.TestCase):
    def test_tracks_invalid_attempts_without_recounting_them_as_frames(self):
        output = "sample 1 2.25\ninvalid 2 no-hidden-baseline\nsample 3 12.5\n"
        self.assertEqual(parse_observations(output, 3), [2.25, 12.5])
        with self.assertRaises(ValueError):
            parse_observations(output, 4)

    def test_rejects_duplicate_ordinal_and_invalid_numbers(self):
        for output in ("sample 1 3\nsample 1 7", "sample 1 nan\nsample 2 7",
                       "sample 1 inf\nsample 2 7", "sample 1 -1\nsample 2 7"):
            with self.subTest(output=output), self.assertRaises(ValueError):
                parse_observations(output, 2)

    def test_requires_at_least_one_hundred_complete_attempts(self):
        with self.assertRaises(ValueError):
            check_empty_budget([1.0] * 99)

    def test_nearest_rank_boundaries_are_checked_before_rounding(self):
        with redirect_stdout(io.StringIO()):
            self.assertTrue(check_empty_budget([8] * 50 + [15] * 49 + [40]))
            self.assertFalse(check_empty_budget([8.0001] * 50 + [15] * 50))
            self.assertFalse(check_empty_budget([8] * 50 + [15] * 48 + [15.0001, 40]))


if __name__ == "__main__":
    unittest.main()
