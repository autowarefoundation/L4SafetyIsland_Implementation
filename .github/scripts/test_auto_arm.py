"""Tests of auto_arm.py: python3 -m unittest discover -s .github/scripts."""

import unittest

import auto_arm


class DecideTest(unittest.TestCase):
    def test_a_maintainer_within_the_cap_is_armed(self):
        for role in ("maintain", "admin"):
            for count in (1, auto_arm.CAP):
                with self.subTest(role=role, count=count):
                    self.assertEqual("arm", auto_arm.decide(role, count, False)["action"])

    def test_other_roles_are_skipped_whatever_the_count(self):
        for role in ("write", "triage", "read", "none", ""):
            with self.subTest(role=role):
                d = auto_arm.decide(role, 99, False)
                self.assertEqual("skip", d["action"])
                self.assertFalse(d["comment"])

    def test_past_the_cap_is_not_armed_and_comments(self):
        d = auto_arm.decide("maintain", auto_arm.CAP + 1, False)
        self.assertEqual("cap", d["action"])
        self.assertTrue(d["comment"])

    def test_the_comment_is_posted_once(self):
        d = auto_arm.decide("admin", auto_arm.CAP + 3, True)
        self.assertEqual("cap", d["action"])
        self.assertFalse(d["comment"])

    def test_the_cap_is_five(self):
        self.assertEqual(5, auto_arm.CAP)


class CommentTest(unittest.TestCase):
    def test_the_comment_carries_the_marker_and_the_numbers(self):
        text = auto_arm.cap_comment("alice", 42, 6)
        self.assertTrue(text.startswith(auto_arm.MARKER))
        self.assertIn("@alice", text)
        self.assertIn("6 open pull requests", text)
        self.assertIn("cap is 5", text)
        self.assertIn("gh pr merge --auto --squash 42", text)


if __name__ == "__main__":
    unittest.main()
