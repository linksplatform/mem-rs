"""Compare all four Git trees and index the pipeline entry points, offline.

Run from the project root with a directory containing rust, python and js
template checkouts at the commits recorded in the issue report.
"""

from collections import Counter
from pathlib import Path
import re
import subprocess
import sys

OUT = Path("dev/log/issues/70/pulls/71")
BASE = "bff939a547e83afc36b68ef814a05aee0ea73ec9"


def tree(root, revision):
    data = subprocess.check_output(
        ["git", "ls-tree", "-r", revision], cwd=root, text=True
    )
    return {
        name: meta for meta, name in (line.split("\t", 1) for line in data.splitlines())
    }


def entry_points(path, content):
    if path.startswith(".github/workflows/"):
        return re.findall(r"^  ([\w-]+):\s*$", content.split("\njobs:")[-1], re.M)
    return re.findall(
        r"^(?:(?:export |pub |async )*(?:def |fn |function )([\w-]+))",
        content,
        re.M,
    )


def compare(root, label, base, local):
    inventory = tree(root, "HEAD")
    if (OUT / f"{label}-tree.txt").read_text().splitlines() != [
        f"{meta}\t{name}" for name, meta in inventory.items()
    ]:
        raise ValueError(f"Different {label} checkout")
    differences = Counter()
    for name in sorted(base.keys() | inventory.keys()):
        if name not in inventory:
            differences["mem-only"] += 1
            continue
        match = (
            "template-only"
            if name not in base
            else ("same" if base[name] == inventory[name] else "modified")
        )
        differences[match] += 1
        if not (
            name.startswith((".github/", "scripts/", ".husky/"))
            or name.endswith((".sh", ".yml", ".yaml"))
            or name
            in {
                "Cargo.toml",
                "package.json",
                "pyproject.toml",
                "rust-toolchain.toml",
                ".python-version",
            }
        ):
            continue
        with (root / name).open(errors="replace") as source:
            content = "".join(source)
        names = entry_points(name, content)
        similarity = (
            "absent"
            if name not in local
            else ("identical" if local[name] == inventory[name] else "adapted path")
        )
        print(
            label,
            name,
            match,
            similarity,
            len(content.splitlines()),
            ", ".join(names) or "-",
            sep="\t",
        )
    print(label, len(inventory), dict(differences), file=sys.stderr)


if __name__ == "__main__":
    base = tree(".", BASE)
    local = tree(".", "HEAD")
    print("template\tfile\tbase comparison\tPR same path\tlines\tjobs or functions")
    for label in ("rust", "python", "js"):
        compare(Path(sys.argv[1]) / label, label, base, local)
