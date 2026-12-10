"""Tests of claim.py: python3 -m unittest discover -s .github/scripts."""

import datetime
import unittest

import claim

NOW = datetime.datetime(2026, 12, 1, tzinfo=datetime.timezone.utc)


def days_ago(days):
    return NOW - datetime.timedelta(days=days)


def assigned(login, actor, days):
    return {"assignee": login, "actor": actor, "created_at": days_ago(days)}


class ExpiredClaimsTest(unittest.TestCase):
    def test_bot_claim_expires_after_the_limit(self):
        events = [assigned("alice", "github-actions", 14)]
        self.assertEqual(["alice"], claim.expired_claims(["alice"], events, False, NOW))

    def test_rest_bot_login_counts_as_the_bot(self):
        events = [assigned("alice", "github-actions[bot]", 20)]
        self.assertEqual(["alice"], claim.expired_claims(["alice"], events, False, NOW))

    def test_young_claim_stays(self):
        events = [assigned("alice", "github-actions", 13)]
        self.assertEqual([], claim.expired_claims(["alice"], events, False, NOW))

    def test_open_linked_pull_request_keeps_the_claim(self):
        events = [assigned("alice", "github-actions", 30)]
        self.assertEqual([], claim.expired_claims(["alice"], events, True, NOW))

    def test_assignment_by_a_person_never_expires(self):
        events = [assigned("alice", "maintainer", 30)]
        self.assertEqual([], claim.expired_claims(["alice"], events, False, NOW))

    def test_latest_assignment_counts(self):
        events = [assigned("alice", "github-actions", 30), assigned("alice", "maintainer", 2)]
        self.assertEqual([], claim.expired_claims(["alice"], events, False, NOW))

    def test_reclaim_restarts_the_clock(self):
        events = [assigned("alice", "github-actions", 30), assigned("alice", "github-actions", 1)]
        self.assertEqual([], claim.expired_claims(["alice"], events, False, NOW))

    def test_only_current_assignees_expire(self):
        events = [assigned("alice", "github-actions", 30)]
        self.assertEqual([], claim.expired_claims(["bob"], events, False, NOW))


if __name__ == "__main__":
    unittest.main()
