"""Retry only confirmed GitHub capacity failures, using trusted API data.

Adapted from the Rust, Python and JS pipeline templates. No checkout, logs
or artifacts from the triggering run are used by the privileged workflow.
"""

import json
import os
import subprocess
import sys
import time
from urllib.parse import urlencode

NOT_ACQUIRED = (
    "The job was not acquired by Runner of type hosted even after multiple attempts"
)
GATE = "Pipeline Status"
DIAGNOSTIC = "Hosted runner not acquired"


def read(endpoint, pages=False):
    args = ["gh", "api"]
    if pages:
        args.extend(["--paginate", "--slurp"])
    for attempt in range(3):
        if os.getenv("CI_VERBOSE") == "1":
            print(f"Reading {endpoint!r}, attempt {attempt + 1}", file=sys.stderr)
        result = subprocess.run([*args, endpoint], text=True, capture_output=True)
        if result.returncode == 0:
            try:
                return json.loads(result.stdout)
            except json.JSONDecodeError:
                if attempt == 2:
                    raise
        elif attempt == 2 or not any(
            error in result.stderr.lower()
            for error in (
                "http 5",
                "http 429",
                "connection reset",
                "unexpected end",
                "timeout",
            )
        ):
            raise RuntimeError(result.stderr)
        time.sleep(2**attempt)


def classify(jobs, annotations):
    missing = []
    gate_message = None
    for job in jobs:
        result = job["conclusion"]
        if job["name"] == GATE and job.get("status") == "in_progress":
            continue
        if result in ("success", "skipped"):
            continue
        if result not in ("cancelled", "failure"):
            return []
        if not job.get("runner_id") and not job["runner_name"] and job["steps"] == []:
            if any(
                a["message"].strip().rstrip(".") == NOT_ACQUIRED
                for a in annotations(job)
            ):
                missing.append(job["name"])
                continue
        if job["name"] == GATE and result == "failure" and gate_message is None:
            # As in the JS template, a checkout or cleanup failure is independent
            # even if the status step also reported a runner shortage.
            problems = [
                (step["name"], step["conclusion"])
                for step in job["steps"]
                if step["conclusion"] not in ("success", "skipped")
            ]
            if problems != [("Check all job results", "failure")]:
                return []
            diagnostics = [
                a["message"] for a in annotations(job) if a["title"] == DIAGNOSTIC
            ]
            if len(diagnostics) == 1:
                gate_message = diagnostics[0]
                continue
        return []
    # The gate and workflow_run listener fetch the job list independently.
    missing.sort()
    if gate_message is not None and ", ".join(missing) != gate_message:
        return []
    return missing


def inspect_run(repo, run_id, attempt):
    pages = read(
        f"{repo}/actions/runs/{run_id}/attempts/{attempt}/jobs?per_page=100", True
    )
    jobs = [job for page in pages for job in page["jobs"]]
    if (
        not jobs
        or any(page["total_count"] != len(jobs) for page in pages)
        or len({job["id"] for job in jobs}) != len(jobs)
    ):
        raise ValueError("Incomplete job list")

    def annotations(job):
        pages = read(
            f"{repo}/check-runs/{int(job['id'])}/annotations?per_page=100", True
        )
        return [item for page in pages for item in page]

    return classify(jobs, annotations)


def recover(repo, run_id, attempt, *, apply=False):
    endpoint = f"{repo}/actions/runs/{run_id}"
    names = inspect_run(repo, run_id, attempt)
    if not names:
        print("No isolated runner acquisition failure.")
        return
    run = read(endpoint)
    if (
        run["status"] != "completed"
        or run["conclusion"] != "failure"
        or run["run_attempt"] != attempt
    ):
        print("Attempt already restarted or no longer failed.")
        return
    query = urlencode(dict(branch=run["head_branch"], event=run["event"], per_page=1))
    latest = read(f"{repo}/actions/workflows/{run['workflow_id']}/runs?{query}")
    if latest["workflow_runs"][0]["id"] != run_id:
        print("A newer run supersedes this one.")
        return
    if attempt >= 3:
        raise SystemExit(
            f"No runner for {names!r} after {attempt} attempts. Rerun {run_id} when capacity returns."
        )
    print(f"Retry eligible for run {run_id}, attempt {attempt}, jobs {names!r}")
    if apply:
        # A lost response can hide a successful write. Never repeat the POST.
        subprocess.run(
            ["gh", "api", "-X", "POST", f"{endpoint}/rerun-failed-jobs"], check=True
        )


def required_jobs(event, mode, checks):
    required = {"detect-changes", "workflow-lint"}
    if event != "schedule":
        required.add("lint")
    if checks or event != "pull_request":
        required.update(["audit", "fixtures", "codeql"])
        if event != "schedule":
            required.update(["test", "msrv", "build"])
    if event == "push":
        required.update(["preflight", "auto-release", "deploy-docs"])
    elif event == "workflow_dispatch":
        if mode == "instant":
            required.update(["preflight", "manual-release", "deploy-docs"])
        elif mode == "changelog-pr":
            required.add("changelog-pr")
        elif mode != "checks":
            raise ValueError("Unknown dispatch mode")
    return required


def status(needs, repo, run_id, attempt):
    if not needs:
        raise ValueError("Missing job results")
    problems = [
        k for k, v in needs.items() if v["result"] not in ("success", "skipped")
    ]
    if problems:
        print(f"Failed or cancelled jobs {problems}")
        names = inspect_run(repo, run_id, attempt)
        if names:
            print(f"::error title={DIAGNOSTIC}::{', '.join(names)}")
        return 1
    skipped = [k for k, v in needs.items() if v["result"] == "skipped"]
    checks = needs["detect-changes"]["outputs"]["checks"]
    if checks not in ("true", "false"):
        raise ValueError("Invalid change detection result")
    required = required_jobs(
        os.environ["GITHUB_EVENT_NAME"], os.getenv("RELEASE_MODE"), checks == "true"
    )
    missing = required - {
        job for job, result in needs.items() if result["result"] == "success"
    }
    if missing:
        print(f"::error::Missing required checks {sorted(missing)}")
        return 1
    event = os.environ["GITHUB_EVENT_NAME"]
    print(
        f"::notice::All selected checks passed for {event}, mode={os.getenv('RELEASE_MODE') or 'automatic'}, build inputs changed={checks}. Skipped jobs {skipped}"
    )
    return 0


if __name__ == "__main__":
    target = (
        "repos/" + os.environ["GITHUB_REPOSITORY"],
        int(os.environ["RUN_ID"]),
        int(os.environ["ATTEMPT"]),
    )
    if sys.argv[1:] == ["status"]:
        sys.exit(status(json.loads(os.environ["NEEDS_JSON"]), *target))
    if sys.argv[1:] not in ([], ["--apply"]):
        sys.exit("Use status, --apply or no arguments for a dry run")
    recover(*target, apply="--apply" in sys.argv)
