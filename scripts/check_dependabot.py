"""Detect stuck updates that a successful Dependabot job can conceal."""

import datetime as dt
import json
import sys


def stuck(pull, now):
    return pull["user"]["login"] == "dependabot[bot]" and (
        now - dt.datetime.fromisoformat(pull["created_at"]) > dt.timedelta(days=14)
        or (pull["body"] or "").count("Dependabot is rebasing this PR") > 2
    )


if __name__ == "__main__":
    pages = json.load(sys.stdin)
    if not pages or not all(isinstance(page, list) for page in pages):
        sys.exit("Missing open PR data")
    now = dt.datetime.now(dt.UTC)
    stalled = [int(pr["number"]) for page in pages for pr in page if stuck(pr, now)]
    if stalled:
        sys.exit(f"Review or close stalled Dependabot pull requests {stalled}")
