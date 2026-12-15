import contextlib
import io
import subprocess
import tempfile
import unittest
from pathlib import Path

from tools import release_check

LOCK = """[[package]]
name = "fixed"
version = "{}"
"""


class Repository:
    """A throwaway repository shaped like the workspace's simulation."""

    def __init__(self, root: Path):
        self.root = root
        self.git("init", "-q")
        self.write("sim/src/lib.rs", "pub const SIM_VERSION: u32 = 1;\n")
        self.write("sim/src/rules.rs", "// rules\n")
        self.write("Cargo.lock", LOCK.format("1.0.0"))
        self.commit("first release")
        self.git("tag", "v0.1.0")

    def git(self, *args: str) -> None:
        subprocess.run(
            [
                "git",
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "tag.gpgsign=false",
                *args,
            ],
            cwd=self.root,
            check=True,
            capture_output=True,
        )

    def write(self, name: str, text: str) -> None:
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def commit(self, message: str) -> None:
        self.git("add", "-A")
        self.git("commit", "-q", "--allow-empty", "-m", message)

    def check(self) -> tuple[int, str]:
        errors = io.StringIO()
        with contextlib.redirect_stderr(errors):
            code = release_check.main(["--root", str(self.root)])
        return code, errors.getvalue()


class ReleaseCheckTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.repo = Repository(Path(directory.name))

    def test_the_first_release_has_nothing_to_compare(self):
        self.repo.git("tag", "-d", "v0.1.0")
        self.repo.write("sim/src/rules.rs", "// changed rules\n")
        self.repo.commit("change the rules")
        self.assertEqual(self.repo.check(), (0, ""))

    def test_a_release_that_left_the_simulation_alone_passes(self):
        self.repo.write("shell/src/menu.rs", "// a menu change\n")
        self.repo.commit("shell only")
        self.assertEqual(self.repo.check(), (0, ""))

    def test_test_and_doc_changes_are_not_rule_changes(self):
        self.repo.write("sim/src/rules/tests.rs", "// a test\n")
        self.repo.write("sim/tests/integration/main.rs", "// a suite\n")
        self.repo.write("sim/README.md", "notes\n")
        self.repo.commit("tests and docs")
        self.assertEqual(self.repo.check(), (0, ""))

    def test_a_rule_change_without_a_bump_fails_and_names_the_file(self):
        self.repo.write("sim/src/rules.rs", "// changed rules\n")
        self.repo.commit("change the rules")
        code, errors = self.repo.check()
        self.assertEqual(code, 1)
        self.assertIn("sim/src/rules.rs", errors)
        self.assertIn("SIM_VERSION is still 1", errors)

    def test_a_rule_change_with_a_bump_passes(self):
        self.repo.write("sim/src/rules.rs", "// changed rules\n")
        self.repo.write("sim/src/lib.rs", "pub const SIM_VERSION: u32 = 2;\n")
        self.repo.commit("change the rules")
        self.assertEqual(self.repo.check(), (0, ""))

    def test_a_confirmation_vouches_for_unchanged_rules(self):
        self.repo.write("sim/src/rules.rs", "// refactored rules\n")
        self.repo.commit("refactor\n\nsim-rules: unchanged")
        self.assertEqual(self.repo.check(), (0, ""))

    def test_a_new_fixed_point_crate_counts_as_a_rule_change(self):
        self.repo.write("Cargo.lock", LOCK.format("1.1.0"))
        self.repo.commit("update fixed")
        code, errors = self.repo.check()
        self.assertEqual(code, 1)
        self.assertIn("fixed 1.0.0 -> 1.1.0", errors)

    def test_a_confirmation_does_not_cover_a_later_rule_change(self):
        self.repo.write("sim/src/rules.rs", "// refactored rules\n")
        self.repo.commit("refactor\n\nsim-rules: unchanged")
        self.repo.write("sim/src/rules.rs", "// more damage\n")
        self.repo.commit("more damage")
        code, errors = self.repo.check()
        self.assertEqual(code, 1)
        self.assertIn("sim/src/rules.rs", errors)

    def test_a_patch_release_merged_back_is_the_one_compared(self):
        self.repo.git("checkout", "-q", "-b", "release/0.1")
        self.repo.write("sim/src/fix.rs", "// patch fix\n")
        self.repo.write("sim/src/lib.rs", "pub const SIM_VERSION: u32 = 2;\n")
        self.repo.commit("patch")
        self.repo.git("tag", "v0.1.1")
        self.repo.git("checkout", "-q", "-")
        self.repo.write("sim/src/rules.rs", "// changed on main\n")
        self.repo.commit("change the rules")
        self.repo.git("merge", "-q", "--no-edit", "release/0.1")
        code, errors = self.repo.check()
        self.assertEqual(code, 1)
        self.assertIn("since v0.1.1", errors)

    def test_a_tag_on_the_candidate_itself_is_not_the_previous_release(self):
        self.repo.write("sim/src/rules.rs", "// changed rules\n")
        self.repo.commit("change the rules")
        self.repo.git("tag", "v0.2.0")
        code, errors = self.repo.check()
        self.assertEqual(code, 1)
        self.assertIn("since v0.1.0", errors)

    def test_a_shallow_clone_cannot_vouch_for_a_release(self):
        clone = self.repo.root / "clone"
        self.repo.git(
            "clone", "-q", "--depth", "1", f"file://{self.repo.root}", str(clone)
        )
        errors = io.StringIO()
        with contextlib.redirect_stderr(errors):
            code = release_check.main(["--root", str(clone)])
        self.assertEqual(code, 1)
        self.assertIn("full history", errors.getvalue())

    def test_uncommitted_changes_to_the_app_fail(self):
        self.repo.write("shell/src/menu.rs", "// not committed\n")
        code, errors = self.repo.check()
        self.assertEqual(code, 1)
        self.assertIn("shell/src/menu.rs", errors)

    def test_files_outside_the_app_do_not_block(self):
        self.repo.write("NOTES.md", "scratch\n")
        self.assertEqual(self.repo.check(), (0, ""))


if __name__ == "__main__":
    unittest.main()
