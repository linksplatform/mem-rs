#!/usr/bin/env rust-script
//! Require a new, usable fragment for source changes. A pending fragment
//! edited, deleted or moved by the PR cannot satisfy this check.

#[path = "changes.rs"]
mod changes;
use std::path::Path;

fn fragment(path: &Path) -> bool {
    path.parent() == Some(Path::new("changelog.d"))
        && path.extension().is_some_and(|ext| ext == "md")
        && path.file_name().is_some_and(|name| name != "README.md")
}

fn valid(content: &str) -> bool {
    let mut lines = content.lines();
    matches!(lines.next(), Some("---"))
        && matches!(lines.next(), Some("bump: patch" | "bump: minor" | "bump: major"))
        && lines.next() == Some("---")
        && lines.any(|line| !line.trim().is_empty())
}

fn main() {
    let mut found = false;
    for file in changes::diff(true) {
        let path = Path::new(&file);
        if fragment(path) {
            assert!(
                !path.is_symlink() && valid(&std::fs::read_to_string(path).expect("Read fragment")),
                "Invalid fragment {file:?}. See changelog.d/README.md"
            );
            found = true;
        }
    }
    if !found
        && changes::diff(false).iter().any(|p| changes::source(p))
        && std::env::var("PR_AUTHOR").as_deref() != Ok("dependabot[bot]")
    {
        eprintln!(
            "::error::Add a new release fragment in changelog.d/ (see changelog.d/README.md)."
        );
        std::process::exit(1);
    }
}

#[test]
fn fragment_matches_release_layout() {
    assert!(fragment(Path::new("changelog.d/fix.md")));
    assert!(!fragment(Path::new("changelog.d/subdir/fix.md")));
    assert!(!fragment(Path::new("changelog.d/README.md")));
    assert!(valid("---\nbump: patch\n---\nFix"));
    assert!(!valid("---\nbump: invalid\n---\nFix"));
    assert!(!valid("---\nbump: patch\n---\n"));
}
