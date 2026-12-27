"""Wrap README rust blocks that end with a hidden `# Ok::<...>(())` line in an explicit fn main."""
import re
import sys
from pathlib import Path

path = Path(sys.argv[1])
text = path.read_text(encoding="utf-8")
def wrap(m):
    body = m.group(1)
    lines = body.rstrip("\n").split("\n")
    last = lines[-1]
    ok = re.fullmatch(r"# Ok::<_, (.+)>\(\(\)\)", last)
    if not ok or any(line.startswith("# tokio") for line in lines):
        return m.group(0)
    err = ok.group(1)
    ret = "platform_mem::Result<()>" if err == "platform_mem::Error" else "Result<(), Box<dyn std::error::Error>>"
    uses = [line for line in lines[:-1] if line.startswith("use ")]
    rest = lines[len(uses):-1]
    while rest and rest[0] == "":
        rest = rest[1:]
    inner = "\n".join(("    " + line) if line else "" for line in rest)
    head = "\n".join(uses) + ("\n\n" if uses else "")
    return f"```rust\n{head}fn main() -> {ret} {{\n{inner}\n    Ok(())\n}}\n```"
text = re.sub(r"```rust\n(.*?)```", wrap, text, flags=re.S)
path.write_text(text, encoding="utf-8")
