"""Wrap README rust blocks that end with a hidden `# Ok::<...>(())` line in an explicit fn main."""
import re, sys
path = sys.argv[1]
text = open(path).read()
def wrap(m):
    body = m.group(1)
    lines = body.rstrip("\n").split("\n")
    last = lines[-1]
    ok = re.fullmatch(r"# Ok::<_, (.+)>\(\(\)\)", last)
    if not ok or any(l.startswith("# tokio") for l in lines):
        return m.group(0)
    err = ok.group(1)
    ret = "platform_mem::Result<()>" if err == "platform_mem::Error" else "Result<(), Box<dyn std::error::Error>>"
    uses = [l for l in lines[:-1] if l.startswith("use ")]
    rest = lines[len(uses):-1]
    while rest and rest[0] == "":
        rest = rest[1:]
    inner = "\n".join(("    " + l) if l else "" for l in rest)
    head = "\n".join(uses) + ("\n\n" if uses else "")
    return f"```rust\n{head}fn main() -> {ret} {{\n{inner}\n    Ok(())\n}}\n```"
text = re.sub(r"```rust\n(.*?)```", wrap, text, flags=re.S)
open(path, "w").write(text)
