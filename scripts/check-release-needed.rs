#!/usr/bin/env rust-script
//! Check if a release is needed based on changelog fragments and version state
//!
//! This script checks:
//! 1. If there are changelog fragments to process
//! 2. If the current version has already been published to crates.io
//!
//! IMPORTANT: This script checks crates.io (the source of truth for Rust packages),
//! NOT git tags. This is critical because:
//! - Git tags can exist without the package being published
//! - GitHub releases create tags but don't publish to crates.io
//! - Only crates.io publication means users can actually install the package
//!
//! Supports both single-language and multi-language repository structures:
//! - Single-language: Cargo.toml in repository root
//! - Multi-language: Cargo.toml in rust/ subfolder
//!
//! Usage: rust-script scripts/check-release-needed.rs [--rust-root <path>]
//!
//! Environment variables:
//!   - HAS_FRAGMENTS: 'true' if changelog fragments exist (from get-bump-type.rs)
//!
//! Outputs (written to GITHUB_OUTPUT):
//!   - should_release: 'true' if a release should be created
//!   - skip_bump: 'true' if version bump should be skipped (version not yet released)
//!
//! ```cargo
//! [dependencies]
//! regex = "1.13.2"
//! ureq = "3.6.1"
//! serde_json = "1.0.157"
//! ```

use regex::Regex;
use std::env;
use std::fs;
use std::path::Path;
use std::process::exit;
#[path = "registry.rs"]
mod registry;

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
    if rust_root == "." { "./Cargo.toml".to_string() } else { format!("{}/Cargo.toml", rust_root) }
}

#[path = "github-output.rs"]
mod github_output;
use github_output::set_output;

fn get_current_version(cargo_toml_path: &str) -> Result<String, String> {
    let content = fs::read_to_string(cargo_toml_path)
        .map_err(|e| format!("Failed to read {}: {}", cargo_toml_path, e))?;

    let re = Regex::new(r#"(?m)^version\s*=\s*"([^"]+)""#).unwrap();

    if let Some(caps) = re.captures(&content) {
        Ok(caps.get(1).unwrap().as_str().to_string())
    } else {
        Err(format!("Could not find version in {}", cargo_toml_path))
    }
}

fn get_crate_name(cargo_toml_path: &str) -> Result<String, String> {
    let content = fs::read_to_string(cargo_toml_path)
        .map_err(|e| format!("Failed to read {}: {}", cargo_toml_path, e))?;

    let re = Regex::new(r#"(?m)^name\s*=\s*"([^"]+)""#).unwrap();

    if let Some(caps) = re.captures(&content) {
        Ok(caps.get(1).unwrap().as_str().to_string())
    } else {
        Err(format!("Could not find name in {}", cargo_toml_path))
    }
}

fn main() -> Result<(), String> {
    let manifest = get_cargo_toml_path(&get_rust_root());
    let name = get_crate_name(&manifest)?;
    let version = get_current_version(&manifest)?;
    let verify = env::args().any(|arg| arg == "--verify");
    let fragments = !verify && env::var("HAS_FRAGMENTS").as_deref() == Ok("true");
    if fragments {
        set_output("should_release", "true");
        set_output("skip_bump", "false");
        set_output("publish_crate", "true");
        return Ok(());
    }

    let repo = env::var("GITHUB_REPOSITORY").map_err(|e| e.to_string())?;
    let tag = format!("v{version}");
    for attempt in 1..=8 {
        let published = registry::version_exists(&name, &version)?;
        let released = registry::artifact_exists(
            &format!("https://api.github.com/repos/{repo}/releases/tags/{tag}"),
            &[],
            "tag_name",
            &tag,
            |data| data["draft"] == false && data["published_at"].is_string(),
        )?;
        println!(
            "{name} {version} on crates.io={published}, GitHub={released} (attempt {attempt})"
        );
        if !verify {
            set_output("should_release", if published && released { "false" } else { "true" });
            set_output("skip_bump", "true");
            set_output("publish_crate", if published { "false" } else { "true" });
            return Ok(());
        }
        if published && released {
            return Ok(());
        }
        if attempt < 8 {
            std::thread::sleep(std::time::Duration::from_secs(10));
        }
    }
    Err(format!("Could not verify public artifacts for {name} {version}"))
}
