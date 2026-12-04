# Release dependency audit regression

Issue: https://github.com/linksplatform/mem-rs/issues/57
Pull request: https://github.com/linksplatform/mem-rs/pull/58

## Reproduction

With cargo-audit 0.23.0 installed:

```sh
git show v0.8.0:Cargo.lock > /tmp/platform-mem-v0.8.0.Cargo.lock
cargo audit --file /tmp/platform-mem-v0.8.0.Cargo.lock --deny warnings
```

The original lock exits with status 1. On 2026-12-04, RustSec database commit
`8dd68b7c17215d78c6e099d5b13e1443128276df` reported all seven issue findings:

| Package | Original | Updated | Finding |
| --- | --- | --- | --- |
| crossbeam-epoch | 0.9.18 | 0.9.21 | RUSTSEC-2026-0204 |
| anyhow | 1.0.102 | Removed by resolution | RUSTSEC-2026-0190 |
| memmap2 | 0.9.10 | 0.9.12 | RUSTSEC-2026-0186 |
| rustix | 1.1.4 | 1.1.6 | RUSTSEC-2026-0486 |
| tokio | 1.51.1 | 1.54.1 | RUSTSEC-2026-0386 |
| pin-project-lite | 0.2.17 | 0.2.19 | Yanked |
| paste | 1.0.15 | Removed unused dev dependency | RUSTSEC-2024-0436 |

`paste` had no source usages; the existing macro accepts explicit identifiers.
No test macros or runtime APIs needed replacement.

## Automated verification

```sh
cargo audit --file Cargo.lock --deny warnings
cargo audit --file examples/doublets_persistence/Cargo.lock --deny warnings
CARGO_BUILD_JOBS=1 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 \
  cargo test --locked --test tests
python3 experiments/issue-57/test_release_lockfiles.py
```

Both updated locks exit successfully with zero vulnerabilities and zero warnings.
The focused integration target passes all three tests, including the generated
`grow_from_slice` and `miri` tests. The CI audit job runs on every workflow event,
checks all targets and development dependencies without advisory exceptions, and
gates the package build and both release paths. CI uses `--locked` for tests,
lint, documentation, builds, packaging, and the persistence example. Publishing
also uses `--locked`.

The release regression uses three isolated Git repositories: a root package with
an example, a `rust/` package with an example, and a package without the optional
example. It invokes the actual release script, intercepts pushes, and checks
that every lockfile records the new local version, retains other package
resolutions, is committed, and passes `cargo metadata --offline --locked`.
Against the v0.8.0 release script, both example cases fail because their lockfile
still contains the old package version. All three cases pass with the fix. CI
runs this regression in the lint job; its fixtures need no external dependencies.

The patch changelog fragment triggers the automatic release after merge.
Published tags are retained. The existing CI prohibition on manual version
changes is respected.
