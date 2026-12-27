"""Run offline probes against three local template clones. All writes are mocked."""

import importlib
from pathlib import Path
import subprocess
import sys
from types import SimpleNamespace
from unittest.mock import patch

root = Path(sys.argv[1]).resolve()
sys.path.insert(0, str(root / "rust/scripts"))
rust = importlib.import_module("unacquired-jobs")
opts = SimpleNamespace(
    repository="a/b", run_id=100, attempt=1, max_attempts=3, dry_run=False
)
current = dict(
    workflow_id=42,
    head_branch="main",
    event="push",
    run_attempt=2,
    status="completed",
    conclusion="failure",
)
with (
    patch.object(rust, "fetch_unacquired", return_value=["macOS"]),
    patch.object(
        rust, "gh_json", side_effect=[current, {"workflow_runs": [{"id": 100}]}]
    ),
    patch.object(rust, "gh") as post,
):
    rust.command_rerun(opts)
    print("Rust replay of obsolete attempt 1", post.call_args, flush=True)

sys.path.insert(0, str(root / "python/scripts"))
python = importlib.import_module("rerun_unacquired")
msg = "The job was not acquired by Runner of type hosted even after multiple attempts"
job = dict(
    name="macOS",
    runner_name="",
    steps=[],
    conclusion="cancelled",
    check_run_url="runs/5",
)
run = dict(id=100, run_attempt=1, conclusion="failure", status="completed")
with (
    patch.object(
        python,
        "github_json",
        side_effect=[[{"total_count": 2, "jobs": [job]}], [[{"message": msg}]], run],
    ),
    patch.object(python, "run_gh") as post,
):
    post.return_value.stderr = ""
    python.rerun("a/b", run)
    print("Python partial response", post.call_args, flush=True)

subprocess.run(
    [
        "node",
        "--input-type=module",
        "-e",
        """
import {listJobs} from './scripts/rerun-unacquired.mjs';
const batch = await listJobs(async () => ({total_count:2,jobs:[{id:5}]}),
  {repository:'a/b', runId:100, attempt:1});
console.log("JS jobs returned from incomplete response", batch);
""",
    ],
    cwd=root / "js",
    check=True,
)
