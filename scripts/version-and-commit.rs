#!/usr/bin/env rust-script
//! Bump the package and README versions and commit changes
//! Used by the CI/CD pipeline for releases
//!
//! Supports both single-language and multi-language repository structures:
//! - Single-language: Cargo.toml and changelog.d/ in repository root
//! - Multi-language: Cargo.toml and changelog.d/ in rust/ subfolder
//!
//! Usage: rust-script scripts/version-and-commit.rs --bump-type <major|minor|patch> [--description <desc>] [--rust-root <path>]
//!
//! ```cargo
//! [dependencies]
//! regex = "1.13.2"
//! time = "0.3.55"
//! ```

use std::env;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, exit};
use regex::Regex;
use time::UtcDateTime;

#[path = "changelog-entry.rs"]
mod changelog_entry;
#[path = "readme-version.rs"]
mod readme_version;

fn get_arg(name: &str) -> Option<String> {
    let args: Vec<String> = env::args().collect();
    let flag = format!("--{}", name);

    if let Some(idx) = args.iter().position(|a| a == &flag) {
        return args.get(idx + 1).cloned();
    }

    let env_name = name.to_uppercase().replace('-', "_");
    env::var(&env_name).ok().filter(|s| !s.is_empty())
}

fn get_rust_root() -> String {
    if let Some(root) = get_arg("rust-root") {
        eprintln!("Using explicitly configured Rust root: {}", root);
        return root;
    }

    if Path::new("./Cargo.toml").exists() {
        eprintln!("Detected single-language repository (Cargo.toml in root)");
        return ".".to_string();
    }

    if Path::new("./rust/Cargo.toml").exists() {
        eprintln!("Detected multi-language repository (Cargo.toml in rust/)");
        return "rust".to_string();
    }

    eprintln!("Error: Could not find Cargo.toml in expected locations");
    exit(1);
}

fn get_cargo_toml_path(rust_root: &str) -> String {
    if rust_root == "." {
        "./Cargo.toml".to_string()
    } else {
        format!("{}/Cargo.toml", rust_root)
    }
}

fn get_changelog_dir(rust_root: &str) -> String {
    if rust_root == "." {
        "./changelog.d".to_string()
    } else {
        format!("{}/changelog.d", rust_root)
    }
}

fn get_changelog_path(rust_root: &str) -> String {
    if rust_root == "." {
        "./CHANGELOG.md".to_string()
    } else {
        format!("{}/CHANGELOG.md", rust_root)
    }
}

fn set_output(key: &str, value: &str) {
    if let Ok(output_file) = env::var("GITHUB_OUTPUT") {
        if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&output_file) {
            let _ = writeln!(file, "{}={}", key, value);
        }
    }
    println!("Output: {}={}", key, value);
}

fn exec(command: &str, args: &[&str]) -> Result<String, String> {
    match Command::new(command).args(args).output() {
        Ok(output) => {
            if output.status.success() {
                Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
            } else {
                let stderr = String::from_utf8_lossy(&output.stderr);
                Err(format!("Command failed: {}", stderr))
            }
        }
        Err(e) => Err(format!("Failed to execute: {}", e)),
    }
}

fn exec_check(command: &str, args: &[&str]) -> bool {
    Command::new(command)
        .args(args)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

struct Version {
    major: u32,
    minor: u32,
    patch: u32,
    pre_release: bool,
}

impl Version {
    fn parse(content: &str) -> Option<Version> {
        let re = Regex::new(r#"(?m)^version\s*=\s*"(\d+)\.(\d+)\.(\d+)([^"]*)?""#).ok()?;
        let caps = re.captures(content)?;
        let suffix = caps.get(4).map_or("", |m| m.as_str());
        Some(Version {
            major: caps.get(1)?.as_str().parse().ok()?,
            minor: caps.get(2)?.as_str().parse().ok()?,
            patch: caps.get(3)?.as_str().parse().ok()?,
            pre_release: !suffix.is_empty(),
        })
    }

    fn bump(&self, bump_type: &str) -> String {
        if self.pre_release {
            match bump_type {
                "major" => format!("{}.0.0", self.major + 1),
                "minor" => format!("{}.{}.0", self.major, self.minor + 1),
                _ => format!("{}.{}.{}", self.major, self.minor, self.patch),
            }
        } else {
            match bump_type {
                "major" => format!("{}.0.0", self.major + 1),
                "minor" => format!("{}.{}.0", self.major, self.minor + 1),
                _ => format!("{}.{}.{}", self.major, self.minor, self.patch + 1),
            }
        }
    }
}

fn update_cargo_toml(cargo_toml_path: &str, new_version: &str) -> Result<(), String> {
    let content = fs::read_to_string(cargo_toml_path)
        .map_err(|e| format!("Failed to read {}: {}", cargo_toml_path, e))?;

    let re = Regex::new(r#"(?m)^(version\s*=\s*")[^"]+(")"#).unwrap();
    let new_content = re.replace(&content, format!("${{1}}{}${{2}}", new_version).as_str());

    fs::write(cargo_toml_path, new_content.as_ref())
        .map_err(|e| format!("Failed to write {}: {}", cargo_toml_path, e))?;

    println!("Updated {} to version {}", cargo_toml_path, new_version);
    Ok(())
}

fn check_tag_exists(version: &str) -> bool {
    exec_check("git", &["rev-parse", &format!("v{}", version)])
}

fn strip_frontmatter(content: &str) -> String {
    let re = Regex::new(r"(?s)^---\s*\n.*?\n---\s*\n(.*)$").unwrap();
    if let Some(caps) = re.captures(content) {
        caps.get(1).unwrap().as_str().trim().to_string()
    } else {
        content.trim().to_string()
    }
}

fn collect_changelog(changelog_dir: &str, changelog_file: &str, version: &str) -> Result<(), String> {
    let dir_path = Path::new(changelog_dir);
    let entries = match fs::read_dir(dir_path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("Could not read {changelog_dir}: {error}")),
    };
    let mut files: Vec<_> = entries
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("Could not list {changelog_dir}: {error}"))?
        .into_iter()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "md")
                && path.file_name().is_some_and(|name| name != "README.md")
        })
        .collect();

    if files.is_empty() {
        return Ok(());
    }

    files.sort();

    let fragments: Vec<String> = files
        .iter()
        .map(|path| {
            fs::read_to_string(path)
                .map(|content| strip_frontmatter(&content))
                .map_err(|error| format!("Could not read {}: {error}", path.display()))
        })
        .collect::<Result<_, _>>()?;
    let fragments: Vec<_> = fragments.into_iter().filter(|body| !body.is_empty()).collect();

    if !fragments.is_empty() {
        let date = UtcDateTime::now().date().to_string();
        let content = match fs::read_to_string(changelog_file) {
            Ok(content) => content,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(format!("Could not read {changelog_file}: {error}")),
        };
        let content = changelog_entry::prepend_release(&content, version, &date, &fragments.join("\n\n"));
        fs::write(changelog_file, content)
            .map_err(|error| format!("Could not write {changelog_file}: {error}"))?;
    }

    // Keep the changelog entry and its consumed fragments in the same release commit.
    let status = Command::new("git")
        .args(["rm", "--"])
        .args(&files)
        .status()
        .map_err(|error| format!("Could not run git rm: {error}"))?;
    if !status.success() {
        return Err(format!("Could not stage removal of changelog fragments: {status}"));
    }

    println!("Collected {} changelog fragment(s)", files.len());
    Ok(())
}

fn main() {
    let bump_type = match get_arg("bump-type") {
        Some(bt) => bt,
        None => {
            eprintln!("Usage: rust-script scripts/version-and-commit.rs --bump-type <major|minor|patch> [--description <desc>] [--rust-root <path>]");
            exit(1);
        }
    };

    if !["major", "minor", "patch"].contains(&bump_type.as_str()) {
        eprintln!("Invalid bump type: {}. Must be major, minor, or patch.", bump_type);
        exit(1);
    }

    let description = get_arg("description");
    let rust_root = get_rust_root();
    let cargo_toml = get_cargo_toml_path(&rust_root);
    let changelog_dir = get_changelog_dir(&rust_root);
    let changelog_file = get_changelog_path(&rust_root);

    // Configure git
    let _ = exec("git", &["config", "user.name", "github-actions[bot]"]);
    let _ = exec("git", &["config", "user.email", "github-actions[bot]@users.noreply.github.com"]);

    // Get current version
    let content = match fs::read_to_string(&cargo_toml) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error reading {}: {}", cargo_toml, e);
            exit(1);
        }
    };

    let current = match Version::parse(&content) {
        Some(v) => v,
        None => {
            eprintln!("Error: Could not parse version from {}", cargo_toml);
            exit(1);
        }
    };

    let new_version = current.bump(&bump_type);

    // Check if this version was already released
    if check_tag_exists(&new_version) {
        println!("Tag v{} already exists", new_version);
        set_output("already_released", "true");
        set_output("new_version", &new_version);
        return;
    }

    // Update version in Cargo.toml
    if let Err(e) = update_cargo_toml(&cargo_toml, &new_version) {
        eprintln!("Error: {}", e);
        exit(1);
    }

    let mut stage_args = vec!["add", "--", &cargo_toml, &changelog_file];
    let readme = match readme_version::update(&rust_root, &new_version) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("Error updating README: {error}");
            exit(1);
        }
    };
    if let Some(path) = &readme {
        stage_args.push(path);
    }
    // The standalone example also locks the local package's version. Preserve
    // its audited registry resolutions while updating that version for release.
    let manifests = [
        cargo_toml.clone(),
        format!("{rust_root}/examples/doublets_persistence/Cargo.toml"),
    ];
    let mut lockfiles = Vec::new();
    for manifest in &manifests {
        let lockfile = Path::new(manifest).with_file_name("Cargo.lock");
        if Path::new(manifest).is_file() && lockfile.is_file() {
            if let Err(error) = exec("cargo", &["update", "--workspace", "--manifest-path", manifest]) {
                eprintln!("Error updating {}: {error}", lockfile.display());
                exit(1);
            }
            lockfiles.push(lockfile.to_string_lossy().into_owned());
        }
    }
    stage_args.extend(lockfiles.iter().map(String::as_str));

    // Collect changelog fragments
    if let Err(error) = collect_changelog(&changelog_dir, &changelog_file, &new_version) {
        eprintln!("Error collecting changelog: {error}");
        exit(1);
    }

    if let Err(error) = exec("git", &stage_args) {
        eprintln!("Error staging release files: {error}");
        exit(1);
    }

    // Check if there are changes to commit
    if exec_check("git", &["diff", "--cached", "--quiet"]) {
        // No changes to commit
        println!("No changes to commit");
        set_output("version_committed", "false");
        set_output("new_version", &new_version);
        return;
    }

    // Commit changes
    let commit_msg = match &description {
        Some(desc) => format!("chore: release v{}\n\n{}", new_version, desc),
        None => format!("chore: release v{}", new_version),
    };

    if let Err(e) = exec("git", &["commit", "-m", &commit_msg]) {
        eprintln!("Error committing: {}", e);
        exit(1);
    }
    println!("Committed version {}", new_version);

    // Create tag
    let tag_msg = match &description {
        Some(desc) => format!("Release v{}\n\n{}", new_version, desc),
        None => format!("Release v{}", new_version),
    };

    if let Err(e) = exec("git", &["tag", "-a", &format!("v{}", new_version), "-m", &tag_msg]) {
        eprintln!("Error creating tag: {}", e);
        exit(1);
    }
    println!("Created tag v{}", new_version);

    // Push changes and tag
    if let Err(e) = exec("git", &["push"]) {
        eprintln!("Error pushing: {}", e);
        exit(1);
    }

    if let Err(e) = exec("git", &["push", "--tags"]) {
        eprintln!("Error pushing tags: {}", e);
        exit(1);
    }
    println!("Pushed changes and tags");

    set_output("version_committed", "true");
    set_output("new_version", &new_version);
}
