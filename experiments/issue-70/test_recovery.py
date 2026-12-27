"""Replay job records without issuing any GitHub writes."""

import json
import os
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path("scripts").resolve()))
import runner_recovery as recovery

MISSING = dict(name="Test (macos-26)", conclusion="cancelled", runner_name="", steps=[])
NOTICE = dict(message=recovery.NOT_ACQUIRED, title="")
GATE = dict(
    name=recovery.GATE,
    conclusion="failure",
    runner_name="hosted",
    steps=[dict(name="Check all job results", conclusion="failure")],
)


class Recovery(unittest.TestCase):
    def test_pr_capacity_failure_and_independent_gate_failure(self):
        evidence = Path("dev/log/issues/70/pulls/71")
        jobs = json.loads((evidence / "52116832019.json").read_text())["jobs"]

        def annotations(job):
            return json.loads((evidence / f"{job['id']}-annotations.json").read_text())

        self.assertEqual(recovery.classify(jobs, annotations), ["Test (macos-26)"])
        # The diagnostic survives a later checkout cleanup failure. Retrying
        # every failed job would then also rerun an independent failure.
        gate = next(job for job in jobs if job["name"] == recovery.GATE)
        cleanup = next(s for s in gate["steps"] if s["name"].startswith("Post Run"))
        cleanup["conclusion"] = "failure"
        self.assertFalse(recovery.classify(jobs, annotations))

    def test_gate_matches_multiple_shortages_across_job_list_orderings(self):
        second = MISSING | dict(name="Test (windows-2025)")
        diagnostic = dict(
            title=recovery.DIAGNOSTIC,
            message="Test (macos-26), Test (windows-2025)",
        )
        self.assertEqual(
            recovery.classify(
                [second, GATE, MISSING],
                lambda job: [diagnostic] if job == GATE else [NOTICE],
            ),
            [MISSING["name"], second["name"]],
        )

    def test_incident_annotations(self):
        evidence = Path("dev/log/issues/70/pulls/71")
        job = json.loads((evidence / "macos-job.json").read_text())
        annotations = json.loads((evidence / "macos-annotations.json").read_text())
        self.assertEqual(
            recovery.classify([job], lambda _: annotations), ["Test (macos-26)"]
        )
        # The capacity notice alone is insufficient.
        notices = [a for a in annotations if a["annotation_level"] == "notice"]
        self.assertFalse(recovery.classify([job], lambda _: notices))

    @patch.dict(os.environ, GITHUB_EVENT_NAME="pull_request")
    @patch("builtins.print")
    def test_required_job_skip_fails_the_gate(self, _print):
        needs = {
            job: dict(result="success")
            for job in recovery.required_jobs("pull_request", "", True)
        }
        needs["detect-changes"]["outputs"] = dict(checks="true")
        self.assertEqual(recovery.status(needs, "unused", 1, 1), 0)
        needs["build"]["result"] = "skipped"
        self.assertEqual(recovery.status(needs, "unused", 1, 1), 1)
        needs["detect-changes"]["outputs"] = dict(checks="false")
        self.assertEqual(recovery.status(needs, "unused", 1, 1), 0)

    def test_only_confirmed_acquisition_failure(self):
        def classify(*jobs):
            return recovery.classify(jobs, lambda job: [NOTICE])

        self.assertEqual(classify(MISSING), [MISSING["name"]])
        for change in (
            dict(runner_name="hosted"),
            dict(runner_id=42),
            dict(steps=[{}]),
            dict(conclusion="timed_out"),
        ):
            self.assertFalse(classify(MISSING | change))
        self.assertFalse(recovery.classify([MISSING], lambda job: []))
        self.assertFalse(classify(MISSING, GATE))
        self.assertFalse(classify(MISSING, GATE | dict(name="Lint")))
        gate_notice = dict(title=recovery.DIAGNOSTIC, message=MISSING["name"])
        self.assertTrue(
            recovery.classify([MISSING, GATE], lambda job: [NOTICE, gate_notice])
        )

    @patch.object(recovery, "read", return_value=[dict(total_count=2, jobs=[MISSING])])
    def test_missing_pages_abort(self, _read):
        with self.assertRaises(ValueError):
            recovery.inspect_run("repo", 1, 1)

    def test_required_jobs(self):
        jobs = recovery.required_jobs
        self.assertNotIn("build", jobs("pull_request", "", False))
        self.assertIn("build", jobs("pull_request", "", True))
        self.assertIn("auto-release", jobs("push", "", False))
        self.assertIn("manual-release", jobs("workflow_dispatch", "instant", True))
        self.assertNotIn("preflight", jobs("workflow_dispatch", "checks", True))
        self.assertEqual(
            jobs("schedule", "", True),
            {"detect-changes", "workflow-lint", "audit", "fixtures", "codeql"},
        )

    @patch.object(recovery, "inspect_run", return_value=["macOS"])
    @patch.object(recovery, "read")
    @patch.object(recovery.subprocess, "run")
    def test_only_current_attempt_can_retry(self, post, read, _inspect):
        def attempt(number=1, latest=100, current=1):
            run = dict(
                conclusion="failure",
                run_attempt=current,
                status="completed",
                workflow_id=42,
                head_branch="main",
                event="push",
            )
            read.side_effect = [run, dict(workflow_runs=[dict(id=latest)])]
            recovery.recover("repo", 100, number, apply=True)

        attempt(latest=101)
        attempt(current=2)
        with self.assertRaises(SystemExit):
            attempt(3, current=3)
        post.assert_not_called()
        attempt()
        post.assert_called_once()
        self.assertIn("repo/actions/runs/100/rerun-failed-jobs", post.call_args.args[0])
