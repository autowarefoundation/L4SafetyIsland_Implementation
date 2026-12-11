"""Tests of the issue-workflow tools: python3 -m unittest discover -s .github/scripts.

Each tool's own self-test runs twice, as nano-ros#6210 proposes: once with
this repository's roles (.github/dev-workflow.toml) and once with the
defaults, nano-ros's label names, so a name hard-coded in a tool fails one of
the two.
"""

import contextlib
import io
import unittest

import board_gql
import board_status
import dev_workflow
import issue_claim
import issue_needs_triage

ROLE_MAPS = {"repository": dev_workflow.load(), "defaults": dev_workflow.Roles()}


def quietly(fn, *args, **kwargs):
    with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
        return fn(*args, **kwargs)


class SelfTests(unittest.TestCase):
    def test_role_dependent_self_tests(self):
        for name, roles in ROLE_MAPS.items():
            for tool in (issue_claim, board_status, issue_needs_triage):
                with self.subTest(tool=tool.__name__, roles=name):
                    self.assertEqual(0, quietly(tool.self_test, roles=roles))

    def test_role_free_self_tests(self):
        for tool in (board_gql,):
            with self.subTest(tool=tool.__name__):
                self.assertEqual(0, quietly(tool.self_test))


class RolesTest(unittest.TestCase):
    def test_the_repository_names_its_labels(self):
        roles = dev_workflow.load()
        self.assertEqual("status:ready", roles.ready)
        self.assertEqual("component:", roles.area)
        self.assertIn("status:blocked", roles.hold)

    def test_every_named_label_exists_in_labels_yaml(self):
        with open(dev_workflow.PATH.parent / "labels.yaml", encoding="utf-8") as f:
            text = f.read()
        roles = dev_workflow.load()
        for label in (*roles.hold, roles.triage, roles.ready, *(x for x, _ in roles.severity)):
            with self.subTest(label=label):
                self.assertIn(f"- name: {label}\n", text)

    def test_an_open_blocker_holds_here_but_not_by_default(self):
        self.assertTrue(dev_workflow.load().open_blocker_holds)
        self.assertFalse(dev_workflow.Roles().open_blocker_holds)

    def test_open_blocker_holds_takes_a_boolean(self):
        with self.assertRaises(ValueError):
            dev_workflow.parse('[roles]\nopen_blocker_holds = "yes"\n')

    def test_an_unknown_role_is_refused(self):
        with self.assertRaises(ValueError):
            dev_workflow.parse('[roles]\nunknown = ["x"]\n')

    def test_an_absent_role_keeps_its_default(self):
        roles = dev_workflow.parse('[roles]\narea = "component:"\n')
        self.assertEqual("component:", roles.area)
        self.assertEqual(dev_workflow.Roles().hold, roles.hold)

    def test_severity_pairs_keep_their_order(self):
        roles = dev_workflow.parse('[roles]\nseverity = [["p:0", "Critical"], ["p:1", "High"]]\n')
        self.assertEqual("Critical", roles.severity_of(["P:1", "p:0"]))
        self.assertIsNone(roles.severity_of(["x"]))
        self.assertIsNone(dev_workflow.Roles().severity_of(["p:0"]))

    def test_a_severity_entry_that_is_not_a_pair_is_refused(self):
        with self.assertRaises(ValueError):
            dev_workflow.parse('[roles]\nseverity = [["p:0"]]\n')

    def test_release_takes_the_highest(self):
        roles = dev_workflow.Roles()
        self.assertEqual("nros14", roles.release_of(["R-nros9", "R-nros14", "R-blocker"]))
        self.assertIsNone(dev_workflow.Roles(release="").release_of(["R-nros14"]))


if __name__ == "__main__":
    unittest.main()
