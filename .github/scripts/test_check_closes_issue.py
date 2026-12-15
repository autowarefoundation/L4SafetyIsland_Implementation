"""Tests of check_closes_issue.py: python3 -m unittest discover -s .github/scripts."""

import unittest

from check_closes_issue import check
from check_closes_issue import closed_issues
from check_closes_issue import commit_type


class CommitTypeTest(unittest.TestCase):
    def test_type_with_scope_and_bang(self):
        self.assertEqual("feat", commit_type("feat(si-nodes)!: add the supervisor"))

    def test_type_is_lower_cased(self):
        self.assertEqual("fix", commit_type("Fix: a bug"))

    def test_no_type(self):
        self.assertIsNone(commit_type("Add the supervisor"))
        self.assertIsNone(commit_type(""))


class ClosedIssuesTest(unittest.TestCase):
    def test_every_keyword(self):
        for word in (
            "close",
            "closes",
            "closed",
            "fix",
            "fixes",
            "fixed",
            "resolve",
            "resolves",
            "resolved",
        ):
            with self.subTest(word=word):
                self.assertEqual(["#12"], closed_issues(f"{word} #12"))
                self.assertEqual(["#12"], closed_issues(f"{word.upper()}: #12"))

    def test_url_and_cross_repository_reference(self):
        url = "https://github.com/autowarefoundation/L4SafetyIsland_Implementation/issues/27"
        self.assertEqual([url], closed_issues(f"Closes {url}"))
        self.assertEqual(["o/n#3"], closed_issues("Resolves o/n#3"))

    def test_several(self):
        self.assertEqual(["#1", "#2"], closed_issues("Closes #1\n\n- fixes #2"))

    def test_mentions_are_not_closing(self):
        for body in (
            "Part of #12",
            "Related to #12",
            "closes issue 12",
            "closes #<number>",
            "encloses #12",
            "prefixes #12",
            "closes https://github.com/o/n/pull/12",
            "",
        ):
            with self.subTest(body=body):
                self.assertEqual([], closed_issues(body))

    def test_html_comments_do_not_count(self):
        self.assertEqual([], closed_issues("<!-- Closes #12 -->"))
        self.assertEqual([], closed_issues("text <!-- unterminated Closes #12"))
        self.assertEqual(["#13"], closed_issues("<!-- Closes #12 -->\nCloses #13"))


class CheckTest(unittest.TestCase):
    def test_feat_and_fix_need_an_issue(self):
        for title in ("feat: x", "fix(msgs): x", "feat!: x"):
            with self.subTest(title=title):
                self.assertIsNotNone(check(title, "Part of #12"))
                self.assertIsNone(check(title, "Closes #12"))

    def test_other_types_are_exempt(self):
        for title in ("docs: x", "ci: x", "chore(deps): x", "refactor: x", "build: x"):
            with self.subTest(title=title):
                self.assertIsNone(check(title, ""))

    def test_a_title_without_a_type_is_left_to_semantic_pull_request(self):
        self.assertIsNone(check("Add a thing", ""))

    def test_the_reason_names_the_type(self):
        self.assertIn("`fix`", check("fix: x", ""))


if __name__ == "__main__":
    unittest.main()
