"""Regression checks for issue 70. Run from the repository root."""

from pathlib import Path
import re
import tomllib
import unittest
import datetime as dt
import sys
import subprocess

sys.path.insert(0, str(Path("scripts").resolve()))
from check_dependabot import stuck

WORKFLOW = Path(".github/workflows/release.yml").read_text()


class Configuration(unittest.TestCase):
    def test_stuck_updates(self):
        now = dt.datetime.now(dt.UTC)
        pull = dict(
            user=dict(login="dependabot[bot]"), created_at=now.isoformat(), body=""
        )
        self.assertFalse(stuck(pull, now))
        self.assertTrue(stuck(pull, now + dt.timedelta(days=15)))
        self.assertTrue(
            stuck(pull | dict(body="Dependabot is rebasing this PR" * 3), now)
        )

    def test_lockfile_inventory(self):
        locks = subprocess.check_output(
            [
                "git",
                "ls-files",
                "*/Cargo.lock",
                "Cargo.lock",
                "*package-lock.json",
                "*packages.lock.json",
            ],
            text=True,
        )
        self.assertEqual(
            set(locks.splitlines()),
            {
                "Cargo.lock",
                "examples/doublets_persistence/Cargo.lock",
                "package-lock.json",
                "examples/platform_memory_fixtures/packages.lock.json",
            },
            "Cover each new lockfile with a scheduled audit",
        )
        self.assertIn(
            "cargo audit --file examples/doublets_persistence/Cargo.lock", WORKFLOW
        )
        self.assertIn("npm audit --package-lock-only --audit-level=", WORKFLOW)
        self.assertIn("dotnet package list --vulnerable --include-transitive", WORKFLOW)

    def test_every_job_has_a_bound_and_a_gate(self):
        for workflow in Path(".github/workflows").glob("*.yml"):
            jobs = re.split(
                r"^  ([\w-]+):$", workflow.read_text().split("\njobs:\n")[1], flags=re.M
            )
            for name, body in zip(jobs[1::2], jobs[2::2], strict=True):
                bound = re.search(r"^    timeout-minutes: (\d+)$", body, re.M)
                self.assertIsNotNone(bound, name)
                self.assertTrue(0 < int(bound[1]) <= 30, name)
            if "pipeline-status" in jobs:
                gate = jobs[jobs.index("pipeline-status") + 1]
                covered = re.search(r"needs: \[(.*)\]", gate)[1].split(", ")
                self.assertEqual(set(covered), set(jobs[1::2]) - {"pipeline-status"})

    def test_python_supports_dependabot_image(self):
        project = tomllib.loads(Path("pyproject.toml").read_text())["project"]
        # The graph updater checks a concrete patch, despite reporting 3.15.*.
        self.assertEqual(project["requires-python"], ">=3.15")
        self.assertRegex(Path(".python-version").read_text().strip(), r"^3\.15\.\d+$")
        self.assertNotIn("python-version-file: pyproject.toml", WORKFLOW)

    def test_audit_uses_the_pinned_compiler(self):
        audit = WORKFLOW.split("\n  audit:")[1].split("\n  fixtures:")[0]
        self.assertIn("uses: dtolnay/rust-toolchain@", audit)
        self.assertLess(audit.index("rust-toolchain@"), audit.index("cargo audit"))

    def test_codeql_uses_python3_and_scans_beyond_the_compare_api_limit(self):
        codeql = WORKFLOW.split("\n  codeql:")[1].split("\n  preflight:")[0]
        self.assertIn('LGTM_PYTHON_SETUP_VERSION: "3"', codeql)
        self.assertIn(
            "CODEQL_EXTRACTOR_PYTHON_OPTION_PYTHON_EXECUTABLE_NAME: python3", codeql
        )
        self.assertIn("CODEQL_EXTRACTOR_PYTHON_ENABLE_SITE:", codeql)
        self.assertIn('PYTHONNOUSERSITE: "1"', codeql)
        self.assertIn("python3 -s -c 'import gzip'", codeql)
        self.assertIn('CODEQL_ACTION_DIFF_INFORMED_QUERIES: "false"', codeql)

    def test_codeql_traces_the_locked_fixture_build(self):
        codeql = WORKFLOW.split("\n  codeql:")[1].split("\n  preflight:")[0]
        self.assertIn("matrix.language == 'csharp' && 'manual'", codeql)
        self.assertIn(
            "CODEQL_OVERLAY_DATABASE_MODE: ${{ matrix.language == 'csharp' && 'none' || '' }}",
            codeql,
        )
        self.assertIn("dotnet restore --locked-mode -warnaserror", codeql)
        self.assertLess(
            codeql.index("codeql-action/init"), codeql.index("dotnet build")
        )
        self.assertLess(
            codeql.index("dotnet build"), codeql.index("codeql-action/analyze")
        )

    def test_explicit_rust_toolchain_and_distinct_caches(self):
        channel = tomllib.loads(Path("rust-toolchain.toml").read_text())["toolchain"][
            "channel"
        ]
        versions = re.findall(r"^ +toolchain: (.*)$", WORKFLOW, re.M)
        self.assertTrue(versions)
        self.assertEqual(set(versions), {channel})
        keys = re.findall(r"^ +key: (.*)$", WORKFLOW, re.M)
        self.assertTrue(all("${{ github.job }}" in key for key in keys))


if __name__ == "__main__":
    unittest.main()
