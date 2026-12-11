"""Tests of check_safety_review.py: python3 -m unittest discover -s .github/scripts."""

from pathlib import Path
import unittest

import check_safety_review as csr

CORE_TOML = Path(__file__).resolve().parent.parent / "safety-core.toml"
GLOBS = csr.load_core(CORE_TOML.read_text(encoding="utf-8"))
HEAD = "head"
OLD = "old"
WRITERS = {"alice", "bob", "carol"}


def can_write(user):
    return user in WRITERS


def review(user, state, commit=HEAD):
    return {"user": {"login": user}, "state": state, "commit_id": commit}


def decide(paths, reviews, author="author"):
    return csr.decide(paths, GLOBS, reviews, author, HEAD, can_write)


class GlobTest(unittest.TestCase):
    def test_double_star_spans_segments(self):
        self.assertTrue(csr.glob_regex("a/**").match("a/b/c.rs"))

    def test_double_star_slash_matches_zero_segments(self):
        r = csr.glob_regex("launch/**/*.contract.yaml")
        self.assertTrue(r.match("launch/x.contract.yaml"))
        self.assertTrue(r.match("launch/nodes/x.contract.yaml"))

    def test_star_stays_in_one_segment(self):
        self.assertFalse(csr.glob_regex("config/*/x.yaml").match("config/a/b/x.yaml"))

    def test_match_is_anchored(self):
        self.assertFalse(csr.glob_regex("scripts/check_e2e.py").match("scripts/check_e2e.py.bak"))


class SafetyCoreTest(unittest.TestCase):
    def core(self, path):
        return csr.touched([path], GLOBS) == [path]

    def test_p0_node_paths(self):
        for path in [
            "crates/si-nodes/src/hpc_supervisor.rs",
            "crates/si-nodes/src/fault_manager/table.rs",
            "src/autoware_si_safety_gateway/src/lib.rs",
            "src/autoware_mrm_handler/src/mrm_handler/mrm_handler_core.cpp",
            "src/autoware_golf_cart_interface/package.xml",
            "src/autoware_safety_island_bringup/launch/nodes/si_state_machine.launch.xml",
            "src/autoware_safety_island_bringup/launch/expect/mrm_handler.autoware.param.yaml",
            "src/autoware_safety_island_bringup/config/least_cost/si_hpc_supervisor.param.yaml",
        ]:
            self.assertTrue(self.core(path), path)

    def test_contracts_system_platform_e2e(self):
        for path in [
            "src/autoware_safety_island_bringup/launch/safety_floor.contract.yaml",
            "src/autoware_safety_island_bringup/launch/nodes/si_sensor_health.contract.yaml",
            "src/autoware_safety_island_bringup/launch/system.launch.xml",
            "src/autoware_safety_island_bringup/system.toml",
            "src/autoware_safety_island_bringup/config/e2e.yaml",
            "platforms/s32z2/src/lib.rs",
            "crates/si-core/src/fault_code.rs",
            ".github/safety-core.toml",
        ]:
            self.assertTrue(self.core(path), path)

    def test_non_p0_paths(self):
        for path in [
            "crates/si-nodes/src/lib.rs",
            "crates/si-nodes/src/corridor_monitor.rs",
            "src/autoware_si_sensor_health/src/lib.rs",
            "src/autoware_safety_island_bringup/launch/nodes/si_sensor_health.launch.xml",
            "src/autoware_safety_island_bringup/config/least_cost/si_placeholder_rust.param.yaml",
            "platforms/host/src/lib.rs",
            "docs/testing.md",
            "README.md",
        ]:
            self.assertFalse(self.core(path), path)


class PlanTest(unittest.TestCase):
    def test_nodes_match_the_p0_partition_of_the_plan(self):
        plan = CORE_TOML.parent.parent / "docs" / "PLAN-S32Z2.md"
        text = plan.read_text(encoding="utf-8").split("### 1.3")[0]
        p0 = set()
        for line in text.splitlines():
            cells = [c.strip() for c in line.strip().strip("|").split("|")]
            if len(cells) >= 4 and "P0" in cells[3].split("/"):
                p0.add(cells[0])
        listed = {n["id"] for n in csr.tomllib.loads(CORE_TOML.read_text(encoding="utf-8"))["node"]}
        self.assertEqual(p0, listed)


class ChangedPathsTest(unittest.TestCase):
    def test_rename_counts_both_paths(self):
        files = [{"filename": "b.rs", "previous_filename": "a.rs"}, {"filename": "c.rs"}]
        self.assertEqual(["b.rs", "a.rs", "c.rs"], csr.changed_paths(files))

    def test_moving_a_file_out_of_the_core_touches_it(self):
        files = [{"filename": "attic/x.rs", "previous_filename": "crates/si-core/src/lib.rs"}]
        self.assertFalse(decide(csr.changed_paths(files), [])[0])


class HasWriteTest(unittest.TestCase):
    def test_roles(self):
        for role in ("admin", "maintain", "write"):
            self.assertTrue(csr.has_write({"role_name": role, "permission": "read"}))
        for role in ("triage", "read"):
            self.assertFalse(csr.has_write({"role_name": role, "permission": "read"}))

    def test_legacy_permission_field(self):
        self.assertTrue(csr.has_write({"role_name": "custom", "permission": "write"}))
        self.assertFalse(csr.has_write({"permission": "none"}))


class DecideTest(unittest.TestCase):
    CORE = ["src/autoware_mrm_handler/src/x.cpp"]

    def test_no_core_path_passes_without_review(self):
        self.assertTrue(decide(["docs/testing.md"], [])[0])

    def test_core_path_without_review_fails_and_names_files(self):
        ok, msg = decide(self.CORE + ["docs/testing.md"], [])
        self.assertFalse(ok)
        self.assertIn("src/autoware_mrm_handler/src/x.cpp", msg)
        self.assertNotIn("docs/testing.md", msg)
        self.assertIn("assign a reviewer on the pull request", msg)

    def test_approval_of_head_by_writer_passes(self):
        ok, msg = decide(self.CORE, [review("alice", "APPROVED")])
        self.assertTrue(ok)
        self.assertIn("alice", msg)

    def test_stale_approval_fails(self):
        self.assertFalse(decide(self.CORE, [review("alice", "APPROVED", OLD)])[0])

    def test_author_approval_does_not_count(self):
        self.assertFalse(decide(self.CORE, [review("alice", "APPROVED")], author="Alice")[0])

    def test_reviewer_without_write_does_not_count(self):
        self.assertFalse(decide(self.CORE, [review("outsider", "APPROVED")])[0])

    def test_later_changes_requested_revokes(self):
        reviews = [review("alice", "APPROVED"), review("alice", "CHANGES_REQUESTED")]
        self.assertFalse(decide(self.CORE, reviews)[0])

    def test_dismissed_approval_fails(self):
        reviews = [review("alice", "APPROVED"), review("alice", "DISMISSED")]
        self.assertFalse(decide(self.CORE, reviews)[0])

    def test_comment_after_approval_keeps_it(self):
        reviews = [review("alice", "APPROVED"), review("alice", "COMMENTED")]
        self.assertTrue(decide(self.CORE, reviews)[0])

    def test_one_qualifying_approval_is_enough(self):
        reviews = [review("bob", "CHANGES_REQUESTED"), review("alice", "APPROVED")]
        self.assertTrue(decide(self.CORE, reviews)[0])

    def test_pending_review_is_ignored(self):
        self.assertFalse(decide(self.CORE, [review("alice", "PENDING")])[0])

    def test_incomplete_file_list_needs_review(self):
        args = (["docs/testing.md"], GLOBS, [], "author", HEAD, can_write)
        ok, msg = csr.decide(*args, complete=False)
        self.assertFalse(ok)
        self.assertIn("incomplete", msg)
        self.assertTrue(csr.decide(*args, complete=True)[0])


class LoadCoreTest(unittest.TestCase):
    def test_node_without_package_is_rejected(self):
        with self.assertRaises(ValueError):
            csr.load_core('[[node]]\nid = "N1"\nname = "x"\n')

    def test_empty_file_is_rejected(self):
        with self.assertRaises(ValueError):
            csr.load_core("")

    def test_i_node_has_no_crate_module(self):
        globs = csr.load_core('[[node]]\nid = "I1"\nname = "g"\npackage = "autoware_g"\n')
        self.assertFalse(any(g.startswith("crates/") for g in globs))


if __name__ == "__main__":
    unittest.main()
