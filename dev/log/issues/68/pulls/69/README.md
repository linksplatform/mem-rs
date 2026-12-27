# Dependency review for issue 68

[Issue 68](https://github.com/linksplatform/mem-rs/issues/68) · [Pull request 69](https://github.com/linksplatform/mem-rs/pull/69) · [Base 7b49835](https://github.com/linksplatform/mem-rs/commit/7b4983540d3f5296252678941334bfd0ae33a75e) · 2026-12-27

The issue had no comments or sub-issues. The draft had no conversation comments, inline comments or reviews at intake. [PR 58](https://github.com/linksplatform/mem-rs/pull/58) established the lockfile audit and release checks. [PR 67](https://github.com/linksplatform/mem-rs/pull/67) added storage APIs and test coverage that the update must retain.

## Requirements and implementation plan

| Requirement | Options and chosen approach | Verification |
| --- | --- | --- |
| Refresh Rust first, including tests, benchmarks and platform targets | Use stable [cargo-edit](https://github.com/killercup/cargo-edit) with `cargo upgrade --incompatible`, then `cargo update` in both independent workspaces. Raise all three compiler floors before resolving. Cargo-edit with 1.85 proposed a Criterion downgrade. | Compare [all registry entries](crates.md), run locked builds, test the three mapper combinations, Clippy on all targets and the persistence example. |
| Update the compiler, edition and repeated pins | Use the stable distribution with the latest stable edition. Keep the same floors for Tokio, tempfile and windows-sys across target and dev sections. Copy the pin into the temporary workspace test. | The minimum compiler job checks four feature sets on Linux, Windows and macOS. Check formatting, docs and consumer warnings separately. |
| Include build and maintenance tools | Inspect embedded manifests as well as Cargo.toml. Resolve each script project with rust-script, update HTTP and traversal APIs and replace the unmaintained clock dependency. | Test release response decoding, UTC timestamps, changelog extraction, docs and the repository file limit. Audit each generated graph. |
| Check Python and JS for missing manifests and upper bounds | Both sets of experiments use only standard modules. Declare the runtimes and empty dependency sets in pyproject.toml and private package.json. Use npm's lockfile. There is no TypeScript build, Python package lock, Poetry, uv or pip-tools input. | Compile Python with warnings as errors, exercise the README helper and three isolated release layouts, run pip-audit. Run npm ci, syntax check, five version cases and npm audit. |
| Update .NET, including indirect packages | Pin the SDK, target net11.0 and use NuGet's direct reference precedence to lift the two stale transitive packages. Generate packages.lock.json. | Restore locked, build with warnings as errors, verify formatting, check outdated and vulnerable packages including transitives, regenerate and compare all three binaries. |
| Update every workflow and action | Check all uses against releases and the Rust action's published ref. Use the current hosted macOS ARM and Intel images. No composite actions, container images, submodules or other package managers were found. | Run actionlint and check the PR pipeline including release safeguards and package build. |
| Cross major versions, remove redundant logic, preserve existing behavior | Review the [migration notes and dependency tables](versions.md). Use Rust primitives for alignment and fixed width slices and dependency APIs for traversal and JSON. | Existing capacity, file mapping and paging tests cover the library changes. The new script tests exercise the migrated behavior. |
| Record latest versions, reasons for constraints and upstream work | Compare released stable versions to both locks and transient script graphs. Preserve compatible third-party releases and public backends. Search existing upstream issues before reporting reproducible limitations. | See [constraints and reports](versions.md#transitive-constraints) and the [complete Cargo comparison](crates.md). |
| Keep dependencies current, audit the final tree and prepare a release | Use the six weekly Dependabot entries from the issue. Group Cargo and Actions updates. [Renovate](https://docs.renovatebot.com/) is an alternative for custom managers. A Monday schedule also runs security and fixture checks. | Dependabot validates the configuration on the PR. The build depends on dependency and fixture checks. A minor changelog fragment drives automated versioning after merge. |
| Complete in one PR | Keep history on the issue branch and link the upstream reports. Follow the [dependency update guide](https://github.com/link-assistant/hive-mind/blob/main/docs/DEPENDENCY-UPDATE-BEST-PRACTICES.md). | [Current checks and review](https://github.com/linksplatform/mem-rs/pull/69/checks) track the latest head. |

## Reproduction and evidence

At the base revision, the library and example locks had older versions of libc and thiserror. The scripts had separate embedded requirements outside both lockfiles. The original C# project resolved Platform.Unsafe 0.6.1 and Platform.Numbers 0.7.0 on a clean restore. Compare the two Cargo locks and run `dotnet package list --outdated --include-transitive` from the generator directory.

To reproduce the advisory, use rust-script 0.36.0 at the base revision and run the following commands from the root.

```sh
project=$(rust-script --package scripts/create-changelog-fragment.rs)
cargo generate-lockfile --manifest-path "$project/Cargo.toml"
cargo audit --file "$project/Cargo.lock" --deny warnings
```

The base script resolved chrono 0.4.46 and triggered [RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543). There was no patched release. The updated script uses time. The same strict audit passed for both repository locks and all 15 embedded manifests with 1,691 advisories in [the database snapshot](https://github.com/RustSec/advisory-db/tree/3efcfee55d810116c8a14adfd04077b56cf006b0). No advisories were suppressed.

To regenerate the Cargo table, use a checkout containing the base commit, run the embedded-manifest audit loop in [.github/workflows/release.yml](../../../../../../.github/workflows/release.yml) and run `python3 experiments/issue-68/inventory.py` from the repository root. The script queries the [crates.io sparse index](https://index.crates.io/config.json). It ignores yanked releases and prereleases and preserves build metadata. The generated rust-script projects live in the user's cache and refer to absolute local paths. Their resolutions are recorded separately from the two versioned locks.

Local verification included a locked release build, package listing, the workspace regression, rustfmt, strict Clippy and rustdoc. The Rust test matrix passed 841 cases across all features, native only, mmap-rs with async and default doc tests, including repeated tests. The default test run added 246 passes. The persistence example reopened two links, appended one and reopened three. NuGet reported no outdated or vulnerable packages. The generator is a console app with no test assembly, so the binary comparisons are its functional test. npm and pip-audit reported no vulnerabilities.

The [initial workflow](https://github.com/linksplatform/mem-rs/actions/runs/52097475685/job/161090731886) failed before the hosted runner acquired the macOS 15 job. GitHub's annotation on `.github` line 1 cited ARM capacity. The [runner image list](https://github.com/actions/runner-images#available-images) identifies macOS 26 as the current ARM release.
