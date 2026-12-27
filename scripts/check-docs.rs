#!/usr/bin/env rust-script
//! Check the README installation version and the release history.
//!
//! Usage: rust-script scripts/check-docs.rs
//!
//! ```cargo
//! [dependencies]
//! pulldown-cmark = { version = "0.13.6", default-features = false }
//! regex = "1.13.2"
//! ```

use pulldown_cmark::{Event, HeadingLevel, Parser, Tag};
use regex::Regex;
use std::collections::HashMap;
use std::fs;
use std::process::ExitCode;

#[path = "readme-version.rs"]
pub mod readme_version;

fn check_readme(manifest: &str, readme: &str) -> Result<(), String> {
    let version_pattern = Regex::new(r#"(?m)^version[ \t]*=[ \t]*"([^"\r\n]+)""#)
        .expect("valid package version pattern");
    let (_, [version]) = version_pattern
        .captures(manifest)
        .ok_or("Could not find the package version in Cargo.toml")?
        .extract();
    match readme_version::with_version(readme, version) {
        Some(updated) if updated == readme => Ok(()),
        Some(_) => Err(format!(
            "README.md installation examples must use platform-mem = \"{version}\" from Cargo.toml"
        )),
        None => Err("Could not find a platform-mem installation example in README.md".to_owned()),
    }
}

fn check_changelog(changelog: &str) -> Result<(), String> {
    let mut release = "";
    let mut first_seen = HashMap::new();
    let mut duplicates = Vec::new();
    for (event, range) in Parser::new(changelog).into_offset_iter() {
        let markdown = &changelog[range.clone()];
        match event {
            Event::Start(Tag::Heading { level: HeadingLevel::H2, .. }) => {
                release = markdown
                    .strip_prefix("## [")
                    .and_then(|heading| heading.split_once(']'))
                    .map_or("", |(version, _)| version);
            }
            Event::Start(Tag::Item) if !release.is_empty() => {
                let Some((_, item)) = markdown.trim_start().split_once(char::is_whitespace) else {
                    continue;
                };
                let item = item.split_whitespace().collect::<Vec<_>>().join(" ");
                if let Some(&(previous, offset)) = first_seen.get(&item) {
                    if previous != release {
                        let line = |offset| {
                            changelog[..offset].bytes().filter(|&byte| byte == b'\n').count() + 1
                        };
                        duplicates.push(format!(
                            "CHANGELOG.md:{} release [{release}] repeats a bullet from [{previous}] on line {}: {item}",
                            line(range.start),
                            line(offset)
                        ));
                    }
                } else {
                    first_seen.insert(item, (release, range.start));
                }
            }
            _ => {}
        }
    }
    if duplicates.is_empty() { Ok(()) } else { Err(duplicates.join("\n")) }
}

fn check_files() -> Result<(), String> {
    let read =
        |path| fs::read_to_string(path).map_err(|error| format!("Could not read {path}: {error}"));
    let readme = read("README.md")?;
    for section in ["## Installation", "## Usage", "## License"] {
        if !readme.lines().any(|line| line == section) {
            return Err(format!("Missing README section {section}"));
        }
    }
    check_readme(&read("Cargo.toml")?, &readme)?;
    check_changelog(&read("CHANGELOG.md")?)
}

fn main() -> ExitCode {
    if let Err(error) = check_files() {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    println!("README installation versions and changelog release bullets are valid");
    ExitCode::SUCCESS
}

#[cfg(test)]
#[path = "changelog-entry.rs"]
mod changelog_entry;

#[cfg(test)]
mod tests {
    use super::{check_changelog, check_readme};
    use crate::changelog_entry::prepend_release;

    #[test]
    fn rejects_outdated_commented_installation_alternatives() {
        let manifest = "[package]\nversion = \"0.6.2\"\n";
        let readme = "[dependencies]\nplatform-mem = \"0.6.2\"\n\
            # platform-mem = { version = \"0.6.2\", features = [\"async\"] }\n\
            # platform-mem = { default-features = false, version = \"0.5\" }\n";
        let error = check_readme(manifest, readme).unwrap_err();
        assert!(error.contains("\"0.6.2\""), "{error}");
        assert!(check_readme(manifest, &readme.replace("0.5", "0.6.2")).is_ok());
    }

    #[test]
    fn requires_an_installation_example() {
        let manifest = "[package]\nversion = \"0.6.2\"\n";
        assert!(check_readme(manifest, "# platform-mem\n").is_err());
    }

    #[test]
    fn repeated_release_insertion_keeps_one_separator_between_releases() {
        let original = "# Changelog\n\n<!-- changelog-insert-here -->\n\n\n\n\
            ## [0.1.0] - 2026-01-01\n\n- Original\n";
        let next = prepend_release(original, "0.2.0", "2026-01-02", "- First addition");
        let actual = prepend_release(&next, "0.3.0", "2026-01-03", "- Second addition");
        assert_eq!(
            actual,
            "# Changelog\n\n<!-- changelog-insert-here -->\n\
             ## [0.3.0] - 2026-01-03\n\n- Second addition\n\n\
             ## [0.2.0] - 2026-01-02\n\n- First addition\n\n\
             ## [0.1.0] - 2026-01-01\n\n- Original\n"
        );
    }

    #[test]
    fn reports_repeated_items_even_when_a_nested_item_wraps() {
        let changelog = "## [0.2.0]\n\n- Updated I/O\n  - Keep the existing\n    data\n\n\
            ## [0.1.0]\n\n* Keep the existing data\n";
        let error = check_changelog(changelog).unwrap_err();
        assert!(
            error
                .contains("CHANGELOG.md:9 release [0.1.0] repeats a bullet from [0.2.0] on line 4"),
            "{error}"
        );
    }

    #[test]
    fn accepts_distinct_release_notes_and_ignores_code_block_examples() {
        let changelog = "## [0.2.0]\n\n- First change\n- First change\n\n\
            ```markdown\n## [x]\n- Second change\n```\n\n\
            ## [0.1.0]\n\n- Second change\n";
        assert!(check_changelog(changelog).is_ok());
    }
}
