"""Exercise the pre-commit hook against a real Git index and rustfmt."""

from pathlib import Path
import subprocess
import tempfile
import unittest


HOOKS = Path(__file__).resolve().parents[1]


class RustHookTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.git("init", "--quiet")
        self.git("config", "core.hooksPath", str(HOOKS))

    def git(self, *args, check=True):
        return subprocess.run(
            ["git", *args], cwd=self.root, capture_output=True, text=True, check=check,
        )

    def test_partial_staging_checks_only_the_index(self):
        for name in ("crates/example/src/with space.rs", "desktop-egui/build.rs"):
            with self.subTest(name=name):
                source = self.root / name
                source.parent.mkdir(parents=True, exist_ok=True)
                source.write_text("fn example( ){}\n")
                self.git("add", name)
                source.write_text("fn example() {}\n")
                result = self.git("hook", "run", "pre-commit", check=False)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(name, result.stderr)

                self.git("add", name)
                source.write_text("fn example( ){}\n")
                self.git("hook", "run", "pre-commit")
                self.assertEqual(source.read_text(), "fn example( ){}\n")

    def test_syntax_error_fails_and_staged_deletion_passes(self):
        source = self.root / "desktop-egui/src/main.rs"
        source.parent.mkdir(parents=True)
        source.write_text("fn main(\n")
        self.git("add", ".")
        result = self.git("hook", "run", "pre-commit", check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("desktop-egui/src/main.rs", result.stderr)
        self.git("-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false",
                 "commit", "--quiet", "--no-verify", "-m", "fixture")
        self.git("rm", "desktop-egui/src/main.rs")
        self.git("hook", "run", "pre-commit")
