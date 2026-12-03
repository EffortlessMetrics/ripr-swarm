"""Exercise the local preflight using the effective paths from real Cargo metadata."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


CHECK = Path(__file__).with_name("local-cargo-proof.py").resolve()


class LocalCargoProof(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="parallel proof ")
        self.addCleanup(scratch.cleanup)
        root = Path(scratch.name)
        self.workspace = root / "worktree"
        self.owner = self.workspace / "target" / "lane"
        self.owner.mkdir(parents=True)
        self.shared = root / "shared"
        self.shared.mkdir()
        (self.workspace / "Cargo.toml").write_text(
            '[package]\nname="proof"\nversion="0.1.0"\nedition="2021"\n[lib]\npath="lib.rs"\n[workspace]\n',
            encoding="utf-8",
        )
        (self.workspace / "lib.rs").touch()
        subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=self.workspace, check=True)

    def preflight(self, target, build, owner=None, cwd=None):
        env = dict(os.environ, CARGO_TARGET_DIR=str(target), CARGO_BUILD_BUILD_DIR=str(build))
        return subprocess.run(
            [sys.executable, CHECK, "check", owner or self.owner],
            cwd=cwd or self.workspace, env=env, capture_output=True, text=True,
        )

    def test_allocations_are_exclusive(self):
        def allocate():
            path = subprocess.check_output(
                [sys.executable, CHECK, "allocate"], cwd=self.workspace, text=True,
            ).strip()
            return Path(path)
        first = allocate()
        second = allocate()
        self.assertEqual(first.parent, self.owner.parent.resolve())
        self.assertFalse(first.samefile(second))
        self.assertEqual(self.preflight(first, first, owner=first).returncode, 0)

    def test_allocation_refuses_a_redirected_parent_before_writing(self):
        self.owner.rmdir()
        self.owner.parent.rmdir()
        try:
            self.owner.parent.symlink_to(self.shared, target_is_directory=True)
        except OSError as error:
            self.skipTest(f"cannot create a directory symlink: {error}")
        result = subprocess.run(
            [sys.executable, CHECK, "allocate"], cwd=self.workspace, capture_output=True, text=True,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("physical worktree target", result.stderr)
        self.assertEqual(list(self.shared.iterdir()), [])

    def test_private_outputs(self):
        result = self.preflight(self.owner, self.owner)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("build_directory =", result.stdout)

    def test_each_output_must_belong_to_the_lane(self):
        for target, build, field in [
            (self.owner, self.shared, "build_directory"),
            (self.shared, self.owner, "target_directory"),
        ]:
            with self.subTest(field=field):
                result = self.preflight(target, build)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(f"{field} must identify", result.stderr)

    def test_shared_owner_cannot_attest_to_itself(self):
        result = self.preflight(self.shared, self.shared, owner=self.shared)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("directly under", result.stderr)

    def test_cargo_workspace_must_match_the_proof_root(self):
        nested = self.workspace / "nested"
        owner = nested / "target" / "lane"
        owner.mkdir(parents=True)
        result = self.preflight(owner, owner, owner=owner, cwd=nested)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("workspace_root must identify", result.stderr)

    def test_directory_aliases_are_compared_by_identity(self):
        alias = self.owner.parent / "alias"
        try:
            alias.symlink_to(self.shared, target_is_directory=True)
        except OSError as error:
            self.skipTest(f"cannot create a directory symlink: {error}")
        result = self.preflight(self.owner, alias)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("build_directory must identify", result.stderr)
        result = self.preflight(alias, alias, owner=alias)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("directly under", result.stderr)
        alias.unlink()
        alias.symlink_to(self.owner, target_is_directory=True)
        result = self.preflight(self.owner, alias)
        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
