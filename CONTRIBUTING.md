# Contributing to platform-mem

Thank you for your interest in contributing! This document provides guidelines and instructions for contributing to this project.

## Development Setup

1. **Fork and clone the repository**

   ```bash
   git clone https://github.com/YOUR-USERNAME/mem-rs.git
   cd mem-rs
   ```

2. **Install Rust**

   This project works on stable Rust. Install Rust using rustup:

   ```bash
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   ```

   The pinned stable toolchain will be automatically used when you build the project (configured in `rust-toolchain.toml`).

3. **Build the project**

   ```bash
   cargo build
   ```

### Local CI checks

With pre-commit, Rustfmt, Ruff, Node and actionlint on your PATH, run
`pre-commit install` to check staged files. Run `pre-commit run --all-files`
to check the entire checkout. Review and stage formatter edits before retrying.
CI also checks the standalone example, markdown links, documentation sections,
and line limits of 1,000 for source files and 2,500 for Markdown.

## Development Workflow

1. **Create a feature branch**

   ```bash
   git checkout -b feature/my-feature
   ```

2. **Make your changes**

   - Write code following the project's style guidelines
   - Add tests for any new functionality
   - Update documentation as needed

3. **Run tests**

   ```bash
   # Run all tests
   cargo test

   # Run tests with verbose output
   cargo test --verbose

   # Run doc tests
   cargo test --doc

   # Run a specific test
   cargo test test_name
   ```

   After changing dependencies, refresh and audit both committed lockfiles:

   ```bash
   cargo update
   cargo update --manifest-path examples/doublets_persistence/Cargo.toml
   cargo install cargo-audit --version 0.23.0 --locked
   cargo audit --file Cargo.lock --deny warnings
   cargo audit --file examples/doublets_persistence/Cargo.lock --deny warnings
   ```

   CI rejects security advisories, unsound or unmaintained dependencies, and
   yanked versions before building the package or running either release path.
   Keep the library and example checks on the audited graph with `--locked`.

4. **Add a changelog fragment**

   For any user-facing changes, create a changelog fragment:

   ```bash
   # Create a new file in changelog.d/
   # Format: YYYYMMDD_HHMMSS_description.md
   touch changelog.d/$(date +%Y%m%d_%H%M%S)_my_change.md
   ```

   Edit the file to document your changes:

   ```markdown
   ---
   bump: patch
   ---

   ### Added
   - Description of new feature

   ### Fixed
   - Description of bug fix
   ```

   **Why fragments?** This prevents merge conflicts in CHANGELOG.md when multiple PRs are open simultaneously.

5. **Commit your changes**

   ```bash
   git add .
   git commit -m "feat: add new feature"
   ```

6. **Push and create a Pull Request**

   ```bash
   git push origin feature/my-feature
   ```

   Then create a Pull Request on GitHub.

## Code Style Guidelines

This project uses:

- **Stable Rust** with the `allocator-api2` crate for allocator API functionality
- **cargo test** for testing

### Code Standards

- Follow Rust idioms and best practices
- Use documentation comments (`///`) for all public APIs
- Write tests for all new functionality
- Keep functions focused and reasonably sized
- Keep files under 1000 lines
- Use meaningful variable and function names

### Documentation Format

Use Rust documentation comments:

```rust
/// Brief description of the function.
///
/// Longer description if needed.
///
/// # Arguments
///
/// * `arg1` - Description of arg1
/// * `arg2` - Description of arg2
///
/// # Returns
///
/// Description of return value
///
/// # Errors
///
/// Description of when errors are returned
///
/// # Examples
///
/// ```
/// use platform_mem::example_function;
/// let result = example_function(1, 2);
/// assert_eq!(result, 3);
/// ```
pub fn example_function(arg1: i32, arg2: i32) -> i32 {
    arg1 + arg2
}
```

## Testing Guidelines

- Write tests for all new features
- Maintain or improve test coverage
- Use descriptive test names
- Organize tests in modules when appropriate
- Use `#[cfg(test)]` for test-only code

Example test structure:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    mod my_feature_tests {
        use super::*;

        #[test]
        fn test_basic_functionality() {
            assert_eq!(my_function(), expected_result);
        }

        #[test]
        fn test_edge_case() {
            assert_eq!(my_function(edge_case_input), expected_result);
        }
    }
}
```

## Pull Request Process

1. Ensure all tests pass locally
2. Update documentation if needed
3. Add a changelog fragment (see step 4 in Development Workflow)
4. Ensure the PR description clearly describes the changes
5. Link any related issues in the PR description
6. Wait for CI checks to pass
7. Address any review feedback

## Changelog Management

This project uses a fragment-based changelog system similar to [Scriv](https://scriv.readthedocs.io/) (Python) and [Changesets](https://github.com/changesets/changesets) (JavaScript).

### Creating a Fragment

```bash
# Create a new fragment with timestamp
touch changelog.d/$(date +%Y%m%d_%H%M%S)_description.md
```

### Fragment Categories

Use these categories in your fragments:

- **Added**: New features
- **Changed**: Changes to existing functionality
- **Deprecated**: Features that will be removed in future
- **Removed**: Features that were removed
- **Fixed**: Bug fixes
- **Security**: Security-related changes

### During Release

Fragments are automatically collected into CHANGELOG.md during the release process. The release workflow:

1. Collects all fragments
2. Updates CHANGELOG.md with the new version entry
3. Removes processed fragment files
4. Bumps the version in Cargo.toml
5. Creates a git tag and GitHub release

## Project Structure

```
.
├── .github/workflows/    # GitHub Actions CI/CD
├── changelog.d/          # Changelog fragments
│   ├── README.md         # Fragment instructions
│   └── *.md              # Individual changelog fragments
├── experiments/          # Example and experiment scripts
├── scripts/              # Utility scripts for releases
├── src/
│   ├── lib.rs            # Library entry point
│   ├── alloc.rs          # Memory allocation
│   ├── file_mapped.rs    # File-mapped memory
│   ├── raw_mem.rs        # Raw memory trait
│   ├── raw_place.rs      # Raw place utilities
│   └── utils.rs          # Utility functions
├── tests/                # Integration tests
├── .gitignore            # Git ignore patterns
├── Cargo.toml            # Project configuration
├── CHANGELOG.md          # Project changelog
├── CONTRIBUTING.md       # This file
├── LICENSE               # Unlicense (public domain)
├── README.md             # Project README
└── rust-toolchain.toml   # Rust toolchain configuration
```

## Release Process

This project uses semantic versioning (MAJOR.MINOR.PATCH):

- **MAJOR**: Breaking changes
- **MINOR**: New features (backward compatible)
- **PATCH**: Bug fixes (backward compatible)

Releases are managed through GitHub releases. The CI/CD pipeline automatically:

1. Runs tests on all platforms (Ubuntu, macOS, Windows)
2. Collects changelog fragments on merge to main
3. Bumps version based on fragment bump types
4. Creates GitHub releases

### CI and release recovery

Drafts run the Linux test suite and cross-platform compiler checks. Marking a PR
ready starts the full native test matrix. Documentation-only changes still run
the merge, workflow, documentation and lint checks. Scheduled checks also review
remote links, open Dependabot updates and the dependency graph. Use the manual
`checks` mode for full validation without publishing.

Only the validated tip of main may publish. For trusted publishing, register
`linksplatform/mem-rs` and `release.yml` on crates.io before setting the repository
variable `CRATES_IO_TRUSTED_PUBLISHING=true`. Otherwise configure a scoped
`CARGO_REGISTRY_TOKEN` or `CARGO_TOKEN` secret. The preflight sends metadata
without a crate archive. A rejected push needs a review of branch rules or a
fresh validation of the new tip. If publication stops after the tag lands,
the next main push without pending fragments checks both public artifacts and
resumes the missing step at the existing version. Check public state before
using `instant`, which requests a new version.

For a slow compiler check, inspect the four feature steps separately. Set the
repository variable `CI_VERBOSE=1` for Cargo command details in the MSRV matrix
and API request paths in runner recovery. Remove it to restore normal logging.

For a failed GitHub-hosted job, inspect check annotations and runner assignment.
After merge, the default-branch recovery workflow retries isolated capacity
failures twice. The pipeline stays red until required jobs succeed. For a
read-only diagnosis with an authenticated GitHub CLI, substitute the failed
run number and attempt below. Omit `CI_VERBOSE` for normal output.

```sh
GITHUB_REPOSITORY=linksplatform/mem-rs RUN_ID=52103459770 ATTEMPT=1 CI_VERBOSE=1 python3 scripts/runner_recovery.py
```

## Getting Help

- Open an issue for bugs or feature requests
- Use discussions for questions and general help
- Check existing issues and PRs before creating new ones

## Code of Conduct

- Be respectful and inclusive
- Provide constructive feedback
- Focus on what is best for the community
- Show empathy towards other community members

Thank you for contributing!
