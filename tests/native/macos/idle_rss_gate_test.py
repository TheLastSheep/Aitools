#!/usr/bin/env python3
"""Offline tests of signed main-process idle RSS gate decisions."""

from pathlib import Path
import runpy
import unittest
from unittest.mock import Mock, patch


HERE = Path(__file__).resolve().parent
rss = runpy.run_path(str(HERE / "idle_rss_ab.py"))
gate_result = rss["gate_result"]
sample_pid_rss = rss["sample_pid_rss"]
resident_entries = rss["resident_entries"]
launcher_is_on_screen = runpy.run_path(str(HERE / "launcher_smoke.py"))["launcher_is_on_screen"]
owned_rss = runpy.run_path(str(HERE / "owned_rss.py"))
sum_owned_rss = owned_rss["sum_owned_rss"]
sum_owned_groups_rss = owned_rss["sum_owned_groups_rss"]
sum_reparented_group_rss = owned_rss["sum_reparented_group_rss"]


class IdleRssGateTest(unittest.TestCase):
    def test_last_kib_below_decimal_budget_passes(self):
        result = gate_result([[43_945] * 4, [43_945] * 4])
        self.assertEqual(result["status"], "pass")
        self.assertEqual(result["peak_bytes"], 44_999_680)
        self.assertEqual(result["ceiling_bytes"], 45_000_000)
        self.assertEqual(result["samples"], 8)

    def test_one_over_limit_sample_fails_even_with_a_low_median(self):
        result = gate_result([[10_000] * 4, [10_000] * 3 + [43_946]])
        self.assertEqual(result["status"], "fail")
        self.assertEqual(result["peak_bytes"], 45_000_704)

    def test_native_entry_waits_for_the_resident_owner_phase(self):
        self.assertIsNone(resident_entries(["noise", '{"phase": "ready"}', '{"phase": "resid']))
        self.assertEqual(resident_entries(['{"phase": "resident", "entries": 11}']), 11)
        for bad in ('{"phase": "resident", "entries": 0}', '{"phase": "resident"}'):
            with self.subTest(bad=bad), self.assertRaises(RuntimeError):
                resident_entries([bad])

    def test_incomplete_or_invalid_observations_cannot_pass(self):
        for readings in ([[1] * 4], [[1] * 4, [1] * 3], [[1] * 5, [1] * 4],
                         [[1] * 4, [1, 1, 1, 0]], [[1] * 4, [1, 1, 1, True]]):
            with self.subTest(readings=readings), self.assertRaises(ValueError):
                gate_result(readings)


    def test_after_use_checks_visibility_around_each_observation(self):
        check_idle = Mock()
        with patch("time.sleep") as sleep, patch("subprocess.check_output", return_value="34\n") as ps:
            self.assertEqual(sample_pid_rss(5, check_idle), [34] * 4)
        self.assertEqual(check_idle.call_count, 9)
        self.assertEqual(ps.call_count, 4)
        self.assertEqual([call.args[0] for call in sleep.call_args_list], [2, 0.8, 0.8, 0.8])

    def test_after_use_cannot_continue_when_window_reappears(self):
        check_idle = Mock(side_effect=[None, None, RuntimeError("visible again")])
        with patch("time.sleep"), patch("subprocess.check_output", return_value="34\n") as ps:
            with self.assertRaisesRegex(RuntimeError, "visible again"):
                sample_pid_rss(5, check_idle)
        ps.assert_called_once()

    def test_probe_error_is_not_used_as_an_off_screen_observation(self):
        self.assertTrue(launcher_is_on_screen(0))
        self.assertFalse(launcher_is_on_screen(1))
        for status in (2, 3, -9):
            with self.subTest(status=status), self.assertRaises(RuntimeError):
                launcher_is_on_screen(status)


    def test_owned_group_counts_reparented_members_and_separate_group_descendants_once(self):
        table = ("5 2 5 100\n6 5 5 10\n7 6 7 2\n8 1 5 1\n9 8 9 3\n"
                 "10 1 10 300\n11 10 10 100\n12 5 5 0\n")
        self.assertEqual(sum_owned_rss(table, 5), 116)

    def test_warm_overlap_counts_both_groups_and_shared_descendants_once(self):
        table = "2 1 2 500\n5 2 5 100\n6 5 6 10\n7 6 6 2\n8 2 8 200\n"
        self.assertEqual(sum_owned_groups_rss(table, (5, 6)), 112)
        self.assertEqual(sum_owned_groups_rss(table, (5, 8)), 312)
        with self.assertRaises(ValueError):
            sum_owned_groups_rss(table, (5, 10))

    def test_retired_leader_is_only_allowed_with_a_verified_successor_witness(self):
        table = "8 1 5 100\n9 8 9 10\n10 1 10 200\n"
        self.assertEqual(sum_reparented_group_rss(table, 5, 8), 110)
        with self.assertRaises(ValueError):
            sum_reparented_group_rss(table, 5, 10)
        with self.assertRaises(ValueError):
            sum_owned_rss(table, 5)

    def test_unverified_group_snapshot_cannot_pass(self):
        for table in ("6 5 5 10\n", "5 2 2 100\n", "5 2 5 0\n", "5 2 5 10\n5 2 5 10\n"):
            with self.subTest(table=table), self.assertRaises(ValueError):
                sum_owned_rss(table, 5)

    def test_owned_helper_can_push_an_otherwise_passing_candidate_over_budget(self):
        table = "5 2 5 43945\n6 5 5 1\n"
        with patch("time.sleep"), patch("subprocess.check_output", return_value=table):
            readings = sample_pid_rss(5, owned_group=True)
        result = gate_result([readings, readings], owned_group=True)
        self.assertEqual(result["status"], "fail")
        self.assertEqual(result["metric"], "owned_group_idle_rss")
        self.assertEqual(result["peak_bytes"], 45_000_704)


if __name__ == "__main__":
    unittest.main()
