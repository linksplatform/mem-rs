#!/usr/bin/env rust-script
//! Compare the validated PR merge tree with its base. Main and manual runs
//! always validate the entire repository, including changes since a red push.

#[path = "changes.rs"]
mod changes;
#[path = "github-output.rs"]
mod github_output;

fn needs_checks(path: &str) -> bool {
    !(path.ends_with(".md") || path.ends_with(".gitkeep") || path.starts_with("dev/log/"))
}

fn main() {
    let pr = std::env::var("GITHUB_EVENT_NAME").as_deref() == Ok("pull_request");
    let paths = if pr { changes::diff(false) } else { Vec::new() };
    for path in &paths {
        println!("Changed {path:?}");
    }
    for (key, predicate) in [
        ("rs-changed", (|p: &str| p.ends_with(".rs")) as fn(&str) -> bool),
        ("toml-changed", |p| p.ends_with(".toml") || p.ends_with("Cargo.lock")),
        ("mjs-changed", |p| p.ends_with(".mjs")),
        ("docs-changed", |p| p.ends_with(".md")),
        ("workflow-changed", |p| p.starts_with(".github/")),
        ("any-code-changed", changes::source),
        ("checks", needs_checks),
    ] {
        let changed = !pr || paths.iter().any(|path| predicate(path));
        github_output::set_output(key, if changed { "true" } else { "false" });
    }
}

#[test]
fn only_known_documentation_and_evidence_can_skip_builds() {
    for path in [
        "Cargo.lock",
        "examples/app/Cargo.lock",
        "package-lock.json",
        ".github/dependabot.yml",
        "unknown",
        "experiments/demo.py",
    ] {
        assert!(needs_checks(path));
    }
    assert!(!needs_checks("README.md"));
    assert!(!needs_checks("dev/log/issues/70/record.json"));
}
