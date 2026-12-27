//! Shared PR diff policy. Use both sides of moves for change detection, but
//! count only genuinely new files when checking for a changelog fragment.
use std::env;
use std::process::Command;

pub fn diff(added: bool) -> Vec<String> {
    let base = env::var("GITHUB_BASE_SHA").unwrap_or_else(|_| {
        format!("origin/{}", env::var("GITHUB_BASE_REF").unwrap_or_else(|_| "main".into()))
    });
    let comparison = format!("{base}...HEAD");
    let mut command = Command::new("git");
    command.args(["diff", "--name-only", "-z"]);
    if added {
        command.args(["--find-renames=100%", "--diff-filter=A"]);
    } else {
        command.arg("--no-renames");
    }
    let output = command.args([&comparison, "--"]).output().expect("git diff");
    assert!(
        output.status.success(),
        "Failed to compare {comparison}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("Non-UTF8 path in diff")
        .split_terminator('\0')
        .map(String::from)
        .collect()
}

pub fn source(path: &str) -> bool {
    !path.ends_with(".md")
        && (path.starts_with("src/")
            || path.starts_with("scripts/")
            || path.starts_with("tests/")
            || path.starts_with("benches/")
            || matches!(path, "Cargo.toml" | "Cargo.lock" | "rust-toolchain.toml"))
}

#[test]
fn fragment_scope() {
    for path in ["src/lib.rs", "scripts/check.sh", "Cargo.lock", "tests/data.bin"] {
        assert!(source(path));
    }
    for path in ["src/README.md", "dev/log/data.json", "experiments/demo.py"] {
        assert!(!source(path));
    }
}
