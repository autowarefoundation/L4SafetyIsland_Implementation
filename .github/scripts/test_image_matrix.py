"""Tests of image_matrix.py: python3 -m unittest test_image_matrix."""

from pathlib import Path
import tempfile
import textwrap
import unittest

import image_matrix

REPOSITORY = Path(__file__).resolve().parent.parent.parent

SYSTEM = """
[system]
name = "s"

[image.host]
board = "linux"
args = { branch = "least_cost" }

[image.host_test_x]
board = "linux"
launch = "test/x.launch.xml"

[image.host_freertos]
board = "freertos-posix"
args = { branch = "least_cost" }

[image.board]
board = "s32z270-freertos"
args = { branch = "least_cost" }
"""

EXPECT = """
[image.host]
expect = ["heartbeat", "every {param:node.period_ms} ms"]

[image.host_test_x]
expect = ["x: PASS"]
"""

PARAMS = """/**:
  ros__parameters:
    period_ms: 100  # the period
"""


class ImageMatrix(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.bringup = Path(self.tmp.name)
        (self.bringup / "config" / "least_cost").mkdir(parents=True)
        (self.bringup / "config" / "least_cost" / "node.param.yaml").write_text(PARAMS)

    def load(self, system=SYSTEM, expect=EXPECT):
        (self.bringup / "system.toml").write_text(textwrap.dedent(system))
        if expect is not None:
            (self.bringup / "expect.toml").write_text(textwrap.dedent(expect))
        return image_matrix.load(self.bringup / "system.toml")

    def test_every_image_with_its_board_and_resolved_expectations(self):
        self.assertEqual(
            self.load()["include"],
            [
                {
                    "image": "host",
                    "board": "linux",
                    "run": True,
                    "expect": ["heartbeat", "every 100 ms"],
                },
                {"image": "host_test_x", "board": "linux", "run": True, "expect": ["x: PASS"]},
                {"image": "host_freertos", "board": "freertos-posix", "run": False},
                {"image": "board", "board": "s32z270-freertos", "run": False},
            ],
        )

    def test_freertos_posix_image_runs_when_it_has_expectations(self):
        expect = EXPECT + '\n[image.host_freertos]\nexpect = ["heartbeat"]\n'
        entry = self.load(expect=expect)["include"][2]
        self.assertEqual(entry["run"], True)
        self.assertEqual(entry["expect"], ["heartbeat"])

    def test_qemu_image_runs_when_it_has_expectations(self):
        system = SYSTEM + '\n[image.qemu]\nboard = "mps3-an536-freertos"\n'
        expect = EXPECT + '\n[image.qemu]\nexpect = ["heartbeat"]\n'
        entry = self.load(system=system, expect=expect)["include"][4]
        self.assertEqual(
            entry,
            {"image": "qemu", "board": "mps3-an536-freertos", "run": True, "expect": ["heartbeat"]},
        )

    def test_expect_regex_is_passed_on(self):
        expect = EXPECT.replace(
            '["x: PASS"]', '["x: PASS"]\nexpect_regex = ["beat [1-9][0-9]{2,}"]'
        )
        entry = self.load(expect=expect)["include"][1]
        self.assertEqual(entry["expect_regex"], ["beat [1-9][0-9]{2,}"])
        self.assertNotIn("expect_regex", self.load()["include"][1])

    def test_bad_expect_regex_is_refused(self):
        with self.assertRaisesRegex(ValueError, "host_test_x: pattern"):
            self.load(expect=EXPECT.replace('["x: PASS"]', '["x: PASS"]\nexpect_regex = ["("]'))
        with self.assertRaisesRegex(ValueError, "empty or multi-line"):
            self.load(expect=EXPECT.replace('["x: PASS"]', '["x: PASS"]\nexpect_regex = [" "]'))

    def test_linux_image_without_expectations_is_refused(self):
        with self.assertRaisesRegex(ValueError, "host_test_x.*must be run"):
            self.load(expect='[image.host]\nexpect = ["heartbeat"]\n')
        with self.assertRaisesRegex(ValueError, "must be run"):
            self.load(expect=None)

    def test_expectations_for_a_missing_image_are_refused(self):
        with self.assertRaisesRegex(ValueError, "no such image.*gone"):
            self.load(expect=EXPECT + '\n[image.gone]\nexpect = ["x"]\n')

    def test_expectations_for_a_cross_image_are_refused(self):
        with self.assertRaisesRegex(ValueError, "does not run on the host"):
            self.load(expect=EXPECT + '\n[image.board]\nexpect = ["x"]\n')

    def test_empty_expect_is_refused(self):
        with self.assertRaisesRegex(ValueError, "empty `expect`"):
            self.load(expect=EXPECT.replace('["x: PASS"]', "[]"))
        with self.assertRaisesRegex(ValueError, "empty or multi-line"):
            self.load(expect=EXPECT.replace('"x: PASS"', '"a\\nb"'))

    def test_param_placeholder_needs_a_branch(self):
        with self.assertRaisesRegex(ValueError, "host_test_x.*branch"):
            self.load(expect=EXPECT.replace('"x: PASS"', '"{param:node.period_ms}"'))

    def test_param_key_must_be_set_once(self):
        with self.assertRaisesRegex(ValueError, "missing_ms is set 0 times"):
            self.load(expect=EXPECT.replace("period_ms", "missing_ms"))

    def test_malformed_placeholder_is_refused(self):
        with self.assertRaisesRegex(ValueError, "malformed placeholder"):
            self.load(expect=EXPECT.replace("{param:node.period_ms}", "{param:period_ms}"))

    def test_repository_system_toml(self):
        result = image_matrix.load(REPOSITORY / image_matrix.DEFAULT)
        images = {entry["image"]: entry for entry in result["include"]}
        self.assertEqual(images["host"]["expect"][1], "Publishing every 100 ms")
        self.assertEqual(images["host_maximum_safety"]["expect"][1], "Publishing every 200 ms")
        self.assertFalse(images["s32z2"]["run"])
        self.assertTrue(images["qemu_r52"]["run"])
        self.assertEqual(images["qemu_r52"]["expect"], images["host_qemu_timing"]["expect"])
        self.assertEqual(
            images["qemu_r52"]["expect_regex"], images["host_qemu_timing"]["expect_regex"]
        )


if __name__ == "__main__":
    unittest.main()
