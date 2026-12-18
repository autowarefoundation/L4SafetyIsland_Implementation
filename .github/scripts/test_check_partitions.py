"""Tests of check_partitions.py: python3 -m unittest test_check_partitions."""

import copy
import unittest

import check_partitions

FREERTOS = {
    "plan": {
        "direction": "bigger-is-urgent",
        "range": [1, 7],
        "app": [1, 3],
        "reserved": {"transport": [4, 4]},
    },
    "degradations": [],
    "sched_task_key": "freertos",
    "sched_tasks": [
        {"name": "p0", "priority": 7, "members": [["si_fault_manager", "main"]]},
        {"name": "p1", "priority": 6, "members": [["si_synthetic_load", "p1"]]},
        {"name": "p2", "priority": 5, "members": [["si_synthetic_load", "p2"]]},
        {"name": "p3", "priority": 3, "members": [["si_synthetic_load", "p3"]]},
        {"name": "p3s", "priority": 2, "members": [["si_synthetic_load", "p3s"]]},
        {"name": "p4", "priority": 1, "members": [["si_synthetic_load", "p4"]]},
    ],
}


def with_priority(plan, name, priority):
    plan = copy.deepcopy(plan)
    for task in plan["sched_tasks"]:
        if task["name"] == name:
            task["priority"] = priority
    return plan


class CheckTest(unittest.TestCase):
    def test_the_section_9_1_order_passes(self):
        lines, failures = check_partitions.check(FREERTOS, require_bands=True)
        self.assertEqual(failures, [])
        self.assertIn("above the transport band [4, 4]: p0, p1, p2", lines)

    def test_p3_above_p2_fails(self):
        _, failures = check_partitions.check(with_priority(FREERTOS, "p3", 6), require_bands=True)
        self.assertIn("p3 (priority 6) is not below p2 (priority 5)", failures)

    def test_a_merged_band_fails(self):
        _, failures = check_partitions.check(with_priority(FREERTOS, "p1", 7), require_bands=True)
        self.assertTrue(any("shares p0's priority 7" in f for f in failures))

    def test_p3_on_the_transport_band_fails(self):
        plan = with_priority(FREERTOS, "p3", 4)
        _, failures = check_partitions.check(plan, require_bands=True)
        self.assertTrue(
            any("p3 (priority 4) is not below the transport band" in f for f in failures)
        )

    def test_a_degradation_fails(self):
        plan = copy.deepcopy(FREERTOS)
        plan["degradations"] = [{"sched_task": "p0", "reason": "level-cap"}]
        _, failures = check_partitions.check(plan, require_bands=True)
        self.assertTrue(any("realized weaker than asked" in f for f in failures))

    def test_a_missing_band_fails_only_where_required(self):
        plan = copy.deepcopy(FREERTOS)
        plan["sched_tasks"] = [t for t in plan["sched_tasks"] if t["name"] != "p1"]
        _, failures = check_partitions.check(plan, require_bands=True)
        self.assertIn("p1: missing", failures)
        _, failures = check_partitions.check(plan, require_bands=False)
        self.assertEqual(failures, [])

    def test_smaller_is_urgent_boards_invert_the_order(self):
        plan = copy.deepcopy(FREERTOS)
        plan["plan"] = {
            "direction": "smaller-is-urgent",
            "range": [0, 31],
            "reserved": {"transport": [0, 1]},
        }
        for task, priority in zip(plan["sched_tasks"], [2, 3, 4, 5, 6, 7]):
            task["priority"] = priority
        _, failures = check_partitions.check(plan, require_bands=True)
        self.assertEqual(failures, [])

    def test_out_of_range_fails(self):
        _, failures = check_partitions.check(with_priority(FREERTOS, "p0", 9), require_bands=True)
        self.assertTrue(any("outside the board's range" in f for f in failures))


class ExecutorShapeTest(unittest.TestCase):
    def test_a_recorded_sched_tasks_shape_passes(self):
        plan = dict(FREERTOS, executor_shape="sched_tasks")
        _, failures = check_partitions.executor_shape(plan, [])
        self.assertEqual(failures, [])

    def test_a_recorded_sched_contexts_shape_fails(self):
        plan = dict(FREERTOS, executor_shape="sched_contexts")
        _, failures = check_partitions.executor_shape(plan, ["FreertosBoard::run_sched_tasks("])
        self.assertEqual(len(failures), 1)

    def test_without_the_key_the_entry_decides(self):
        ok = "return ::rclcpp::board::FreertosBoard::run_sched_tasks(NROS_ENTRY_LOCATOR);"
        one = "return ::rclcpp::board::FreertosBoard::run_components(NROS_ENTRY_LOCATOR);"
        levels = "return ::rclcpp::board::FreertosBoard::run_levels(name, ns, tasks, 6u);"
        comment = "// `Board::run_components` owns init/spin/shutdown."
        self.assertEqual(check_partitions.executor_shape(FREERTOS, [ok])[1], [])
        self.assertEqual(
            check_partitions.executor_shape(FREERTOS, [comment + "\n" + levels])[1], []
        )
        self.assertIn("run_components", check_partitions.executor_shape(FREERTOS, [one])[1][0])
        self.assertIn("no generated entry", check_partitions.executor_shape(FREERTOS, [])[1][0])

    def test_one_sched_task_needs_no_tasks(self):
        plan = dict(FREERTOS, sched_tasks=FREERTOS["sched_tasks"][:1])
        self.assertEqual(check_partitions.executor_shape(plan, []), ([], []))


class ImageTableTest(unittest.TestCase):
    SYSTEM = """
[image.host]
board = "linux"
args = { branch = "least_cost" }

[image.host_test_x]
board = "linux"
launch = "test/x.launch.xml"

[image.host_test_x.knobs.params]
max_array_len = 16
"""

    def test_the_tables_of_an_image(self):
        self.assertEqual(
            check_partitions.image_table(self.SYSTEM, "host"),
            ['board = "linux"', 'args = { branch = "least_cost" }'],
        )
        self.assertIn(
            'launch = "test/x.launch.xml"', check_partitions.image_table(self.SYSTEM, "host_test_x")
        )
        self.assertIsNone(check_partitions.image_table(self.SYSTEM, "nope"))


if __name__ == "__main__":
    unittest.main()
