"""Exercise the release script in isolated, dependency-free Git repositories.

Run with: python3 experiments/issue-57/test_release_lockfiles.py
Requires cargo, git, and rust-script. Git pushes are intercepted locally.
"""

import os
from pathlib import Path
import shlex
import shutil
import subprocess
import tempfile
import tomllib
import unittest


RELEASE_SCRIPT = Path(
    os.environ.get(
        "RELEASE_SCRIPT",
        Path(__file__).resolve().parents[2] / "scripts/version-and-commit.rs",
    )
).resolve()


class ReleaseLockfiles(unittest.TestCase):
    def test_release_keeps_each_lockfile_synchronized(self):
        for rust_root, with_example in [(".", True), ("rust", True), (".", False)]:
            with self.subTest(rust_root=rust_root, with_example=with_example):
                self.check_release(rust_root, with_example)

    def check_release(self, rust_root, with_example):
        with tempfile.TemporaryDirectory(prefix="mem-rs-release-") as temporary:
            repo = Path(temporary)
            env = os.environ.copy()
            env["CARGO_BUILD_JOBS"] = "1"

            def run(*args):
                result = subprocess.run(
                    args, cwd=repo, env=env, text=True, capture_output=True
                )
                self.assertEqual(
                    result.returncode, 0, result.stdout + result.stderr
                )
                return result.stdout.strip()

            def write(path, content):
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content)

            run("git", "init", "--initial-branch=issue-57-90e4a28c8106")
            run("git", "config", "user.name", "Release test")
            run("git", "config", "user.email", "release-test@example.invalid")
            # Only intercept network writes; all other git operations are real.
            real_git = shutil.which("git")
            wrapper = repo / ".git/test-bin/git"
            write(
                wrapper,
                '#!/bin/sh\nif [ "$1" = push ]; then exit 0; fi\n'
                f'exec {shlex.quote(real_git)} "$@"\n',
            )
            wrapper.chmod(0o755)
            env["PATH"] = str(wrapper.parent) + os.pathsep + env["PATH"]

            root = repo / rust_root
            write(
                root / "Cargo.toml",
                '[package]\nname = "platform-mem"\nversion = "0.8.0"\n'
                'edition = "2021"\n[dependencies]\n'
                'fixture-marker = { path = "marker" }\n',
            )
            write(root / "src/lib.rs", "")
            write(
                root / "marker/Cargo.toml",
                '[package]\nname = "fixture-marker"\nversion = "1.0.0"\n',
            )
            write(root / "marker/src/lib.rs", "")
            write(
                root / "changelog.d/patch.md",
                "---\nbump: patch\n---\n\n### Security\n- Audit dependencies.\n",
            )
            manifests = [root / "Cargo.toml"]
            if with_example:
                example = root / "examples/doublets_persistence"
                write(
                    example / "Cargo.toml",
                    '[package]\nname = "example"\nversion = "0.0.0"\n'
                    '[workspace]\n[dependencies]\n'
                    'platform-mem = { path = "../.." }\n',
                )
                write(example / "src/main.rs", "fn main() {}\n")
                manifests.append(example / "Cargo.toml")

            def packages(lockfile):
                return tomllib.loads(lockfile.read_text())["package"]

            locks = [manifest.with_name("Cargo.lock") for manifest in manifests]
            for manifest in manifests:
                run("cargo", "generate-lockfile", "--offline", "--manifest-path", str(manifest))
            before = [packages(lock) for lock in locks]
            run("git", "add", ".")
            run("git", "commit", "-m", "Release fixture")
            run(
                "rust-script", "--debug", str(RELEASE_SCRIPT),
                "--bump-type", "patch", "--rust-root", rust_root,
            )

            for lock, old_packages in zip(locks, before):
                expected = [dict(package) for package in old_packages]
                for package in expected:
                    if package["name"] == "platform-mem":
                        package["version"] = "0.8.1"
                self.assertEqual(packages(lock), expected, str(lock))
                self.assertEqual(
                    run("git", "show", f"HEAD:{lock.relative_to(repo)}"),
                    lock.read_text().strip(),
                )
            for manifest in manifests:
                run("cargo", "metadata", "--offline", "--locked", "--format-version", "1",
                    "--manifest-path", str(manifest))
            self.assertEqual(run("git", "status", "--porcelain"), "")
            self.assertEqual(run("git", "tag", "--list", "v0.8.1"), "v0.8.1")


if __name__ == "__main__":
    unittest.main()
