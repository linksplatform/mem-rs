"""Print the issue 68 Cargo inventory from the repository root after script audits."""

from concurrent.futures import ThreadPoolExecutor
from http.client import HTTPSConnection
import json
from pathlib import Path
import subprocess
import tomllib

LOCKS = ["Cargo.lock", "examples/doublets_persistence/Cargo.lock"]
BASE = "7b4983540d3f5296252678941334bfd0ae33a75e"


def versions(paths, ref=None):
    result = {}
    for path in paths:
        if ref:
            raw = subprocess.check_output(["git", "show", f"{ref}:{path}"]).decode()
        else:
            raw = Path(path).read_text()
        for pkg in tomllib.loads(raw)["package"]:
            if "source" in pkg:
                result.setdefault(pkg["name"], set()).add(pkg["version"])
    return {n: ", ".join(sorted(vs)) for n, vs in result.items()}


def script_locks():
    for script in [*Path("scripts").glob("*.rs"), Path("experiments/test_changelog_regex.rs")]:
        if "//! [dependencies]" in script.read_text():
            project = subprocess.check_output(["rust-script", "--package", script], text=True)
            yield Path(project.strip()) / "Cargo.lock"


def latest(name):
    if len(name) < 3:
        prefix = str(len(name))
    elif len(name) == 3:
        prefix = "3/" + name[0]
    else:
        prefix = name[:2] + "/" + name[2:4]
    connection = HTTPSConnection("index.crates.io")
    try:
        connection.request("GET", f"/{prefix}/{name}")
        with connection.getresponse() as data:
            if data.status != 200:
                raise RuntimeError(f"Cannot read index for {name} (HTTP {data.status})")
            rows = [json.loads(line) for line in data]
    finally:
        connection.close()
    return max(
        (row["vers"] for row in rows if not row["yanked"] and "-" not in row["vers"].split("+")[0]),
        key=lambda v: tuple(map(int, v.split("+")[0].split("."))),
    )


if __name__ == "__main__":
    before = versions(LOCKS, BASE)
    after = versions(LOCKS)
    scripts = versions(script_locks())
    names = sorted(before.keys() | after.keys() | scripts.keys() | {"chrono"})
    print("| Crate | Prior locks | Latest stable | Updated locks | Script resolutions |")
    print("| --- | --- | --- | --- | --- |")
    with ThreadPoolExecutor(4) as pool:
        for name, new in zip(names, pool.map(latest, names)):
            print(f"| {name} | {before.get(name, '—')} | {new} | "
                  f"{after.get(name, '—')} | {scripts.get(name, '—')} |", flush=True)
