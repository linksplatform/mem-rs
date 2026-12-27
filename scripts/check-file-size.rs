#!/usr/bin/env rust-script
//! Check for files exceeding the maximum allowed line count
//! Exits with error code 1 if any files exceed the limit
//!
//! Usage: rust-script scripts/check-file-size.rs
//!
//! ```cargo
//! [dependencies]
//! walkdir = "3.1.1"
//! ```

use std::fs;
use std::path::Path;
use std::process::exit;
use walkdir::WalkDir;

const MAX_LINES: usize = 1000;
const MAX_DOC_LINES: usize = 2500;

fn count_lines(path: &Path) -> Result<usize, std::io::Error> {
    let content = fs::read_to_string(path)?;
    Ok(content.lines().count())
}

struct Violation {
    file: String,
    lines: usize,
    limit: usize,
}

fn main() {
    println!("\nChecking source files for maximum {} lines...\n", MAX_LINES);

    let cwd = std::env::current_dir().expect("Failed to get current directory");
    let mut violations: Vec<Violation> = Vec::new();

    for entry in WalkDir::new(&cwd)
        .into_iter()
        .filter_entry(|entry| {
            entry.depth() == 0
                || !matches!(entry.file_name().to_str(), Some("target" | ".git" | "node_modules"))
        })
        .map(|entry| entry.expect("Walk source tree"))
        .filter(|e| e.file_type().is_file())
    {
        let path = entry.path();

        let limit = match path.extension().and_then(|ext| ext.to_str()) {
            Some("md") => MAX_DOC_LINES,
            Some("rs" | "py" | "sh" | "cs" | "mjs" | "yml" | "yaml") => MAX_LINES,
            _ => continue,
        };

        match count_lines(path) {
            Ok(line_count) => {
                if line_count > limit {
                    let relative_path = path
                        .strip_prefix(&cwd)
                        .unwrap_or(path)
                        .to_string_lossy()
                        .to_string();
                    violations.push(Violation {
                        file: relative_path,
                        lines: line_count,
                        limit,
                    });
                }
            }
            Err(e) => {
                panic!("Could not read {}: {}", path.display(), e);
            }
        }
    }

    if violations.is_empty() {
        println!("All files are within the line limit\n");
        exit(0);
    } else {
        println!("Found files exceeding the line limit:\n");
        for violation in &violations {
            println!(
                "  {}: {} lines (exceeds {})",
                violation.file, violation.lines, violation.limit
            );
        }

        exit(1);
    }
}
