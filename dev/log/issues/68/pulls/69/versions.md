# Registry comparison on 2026-12-27

Versions are stable releases available on the review date. The [Cargo table](crates.md) includes previous and updated locks, the scripts and every target-specific and transitive dependency. A dash means absent. Script dependencies had no committed prior lock.

## Rust

[Stable toolchain manifest](https://static.rust-lang.org/dist/channel-rust-stable.toml) and [Cargo index](https://index.crates.io/config.json). Cargo, rustfmt, Clippy, rustdoc and the test runner come from the same compiler distribution.

| Dependency | Previous requirement | Latest and selected |
| --- | --- | --- |
| Rust | stable, MSRV 1.85 in library only | 1.101.0 |
| Edition | 2024 | 2024 |
| allocator-api2 | 0.4 | 0.4.0 |
| bytemuck | 1 | 1.25.2 |
| page_size | 0.6 | 0.6.0 |
| log | 0.4 | 0.4.35 |
| memmap2 | 0.9 | 0.9.12 |
| mmap-rs | 0.7 | 0.7.0 |
| tempfile (both projects) | 3 | 3.27.0 |
| thiserror | 2 | 2.0.24 |
| tokio (optional and dev) | 1 | 1.55.0 |
| libc | 0.2 | 0.2.192 |
| windows-sys (Windows and dev) | 0.101 | 0.101.0 |
| quickcheck | 1 | 1.1.0 |
| quickcheck_macros | 1 | 1.2.0 |
| criterion | 0.8 | 0.8.2 |
| doublets | =0.21.0 | =0.21.0 |
| cargo-audit | 0.23.0 | 0.23.0 |
| rust-script | floating | 0.36.0 |
| cargo-edit (update tool only) | — | 0.13.14 |
| pulldown-cmark | 0.13 | 0.13.6 |
| regex | 1 | 1.13.2 |
| serde | 1 | 1.0.230 |
| serde_json | 1 | 1.0.157 |
| ureq | 2 | 3.6.1 |
| walkdir | 2 | 3.1.1 |
| chrono | 0.4 | 0.4.46 removed for [unmaintained status](https://rustsec.org/advisories/RUSTSEC-2026-0543) |
| time | — | 0.3.55 |

The [ureq migration guide](https://github.com/algesten/ureq/blob/main/MIGRATE-2-to-3.md) and [changes](https://github.com/algesten/ureq/blob/main/CHANGELOG.md) cover header construction, HTTP status errors and mutable response bodies. The release probe uses JSON decoding on the body and compares the returned version number. [walkdir 3](https://docs.rs/crate/walkdir/3.1.1/source/CHANGELOG.md) changes traversal internals. The size check uses entry filtering to prune build directories before descent. [r-efi 7](https://docs.rs/crate/r-efi/7.2.0/source/NEWS.md) changes EFI definitions used through getrandom. No project source builds EFI structures. The library uses checked_next_multiple_of with its existing zero policy, is_multiple_of and slice as_chunks in place of manual operations.

### Transitive constraints

The following rows account for older lines in the table. Cargo resolves incompatible ranges separately. Forcing unrelated major versions would require maintaining private forks of the listed parents.

| Affected packages | Published requirement or API constraint |
| --- | --- |
| anes 0.1, itertools 0.13, walkdir 2 | Criterion 0.8.2 uses these lines and criterion-plot also uses itertools. [Upstream work](https://github.com/criterion-rs/criterion.rs/pull/93) does not change the published manifest. |
| mach2 0.4, nix 0.30, sysctl 0.6, windows 0.48 | [mmap-rs 0.7 platform dependencies](https://github.com/StephanvanSchaik/mmap-rs/issues/48) select these versions for Apple, Unix and Windows. |
| enum-as-inner 0.6, thiserror and thiserror-impl 1, walkdir 2 | sysctl 0.6 uses these generations. thiserror pulls its matching derive implementation. |
| syn 2 | enum-as-inner, quickcheck_macros, thiserror-impl 1 and zerocopy-derive use the syn 2 macro API. Other macros resolve syn 3. |
| platform-data 2, local platform-mem 0.4 identity | [Published doublets 0.21.0](https://index.crates.io/do/ub/doublets) requires [platform-data 2](https://github.com/linksplatform/doublets-rs/issues/90#issuecomment-8118719347) and [platform-mem 0.4](https://github.com/linksplatform/doublets-rs/issues/95#issuecomment-8118721171). The unpublished patch re-exports this checkout, currently 0.10.0. CI verifies both paths. |
| windows-sys 0.61, windows-link 0.2 | [tempfile 3.27](https://github.com/Stebalien/tempfile/issues/475#issuecomment-8118905051), errno and winapi-util use the earlier binding line. rustix 1.1.7 can use 0.101 alongside our direct dependency. |
| windows-targets and all windows_* architecture crates | windows 0.48 selects matching 0.48 target packages. The script graph's ring 0.17 uses windows-sys 0.52 and matching 0.52 target packages. These are ABI-specific import libraries. |
| getrandom 0.2, wasi 0.11 | ring uses the older random API, which targets WASI Preview 1. wasi 0.14 targets a different interface. |
| smallvec 1 | The script URL stack uses idna and icu_normalizer, both requiring smallvec 1. |

## Python and JavaScript

| Component | Previous | Latest and selected | Registry |
| --- | --- | --- | --- |
| Python | unpinned python3 | 3.15.3 minimum | [Python releases](https://www.python.org/api/v2/downloads/release/) |
| Python third-party packages | none | none | standard library including unittest and tomllib |
| pip-audit (CI tool) | — | 2.10.1 | [PyPI](https://pypi.org/project/pip-audit/) |
| Node.js | unpinned | 26.15.1 | [Node distributions](https://nodejs.org/dist/index.json) |
| npm | unpinned | 12.2.3 | [npm latest](https://registry.npmjs.org/npm/latest) |
| npm third-party packages | none | none | private scripts only |

The [npm CLI changes](https://github.com/npm/cli/blob/latest/CHANGELOG.md) affect installation and dependency management. The private package uses explicit lint and test commands and has no install hooks or shrinkwrap. The workflow installs the manifest's npm version before using the generated lock.

## C# and .NET

The previous graph came from restoring the original project under .NET 10. The comparison uses the [SDK release index](https://builds.dotnet.microsoft.com/dotnet/release-metadata/releases-index.json) and NuGet's [flat container](https://api.nuget.org/v3-flatcontainer/platform.memory/index.json) for each lower-case package ID.

| Component | Previous | Latest and selected |
| --- | --- | --- |
| SDK | 10 family, unpinned | 11.0.101 |
| Framework | net10.0 | net11.0 (runtime 11.0.1) |
| Platform.Memory | 0.4.1 | 0.4.1 |
| Platform.Collections | 0.4.0 | 0.4.0 |
| Platform.Converters | 0.4.0 | 0.4.0 |
| Platform.Disposables | 0.4.0 | 0.4.0 |
| Platform.Exceptions | 0.5.0 | 0.5.0 |
| Platform.Interfaces | 0.5.0 | 0.5.0 |
| Platform.IO | 0.5.1 | 0.5.1 |
| Platform.Numbers | 0.7.0 | 0.9.0 |
| Platform.Random | 0.3.0 | 0.3.0 |
| Platform.Ranges | 0.5.0 | 0.5.0 |
| Platform.Reflection | 0.7.0 | 0.7.0 |
| Platform.Threading | 0.5.0 | 0.5.0 |
| Platform.Unsafe | 0.6.1 | 0.6.2 |

Reviewed [.NET 11 compatibility](https://github.com/dotnet/docs/blob/main/docs/core/compatibility/11.md), [release notes](https://github.com/dotnet/core/tree/main/release-notes/11.0/11.0.1) and [Platform.Unsafe](https://www.nuget.org/packages/Platform.Unsafe/0.6.2) generic math dependencies. [Platform.IO 0.5.1](https://github.com/linksplatform/IO/issues/102) allows the older pair. One explicit Platform.Unsafe reference upgrades both. The SDK provides System.Runtime.CompilerServices.Unsafe and prunes it from the package graph. Adding a reference would produce NU1510.

## GitHub Actions

The release links are the sources for the selected tags. The Rust action publishes a [v1 ref](https://github.com/dtolnay/rust-toolchain/tree/v1) at `d915a31d3cb64096b97269d1c7dd6373c82e7d31` on the review date. Its toolchain input selects stable or the explicit minimum.

| Action | Previous | Latest and selected |
| --- | --- | --- |
| actions/checkout | v6 | [v7.0.1](https://github.com/actions/checkout/releases/tag/v7.0.1) |
| actions/cache | v5 | [v6.1.0](https://github.com/actions/cache/releases/tag/v6.1.0) |
| dtolnay/rust-toolchain | stable and 1.85.0 | v1 |
| taiki-e/install-action | v2 | [v2.91.10](https://github.com/taiki-e/install-action/releases/tag/v2.91.10) |
| peaceiris/actions-gh-pages | v4 | [v4.1.0](https://github.com/peaceiris/actions-gh-pages/releases/tag/v4.1.0) |
| peter-evans/create-pull-request | v8 | [v8.1.4](https://github.com/peter-evans/create-pull-request/releases/tag/v8.1.4) |
| actions/setup-node | — | [v7.2.0](https://github.com/actions/setup-node/releases/tag/v7.2.0) |
| actions/setup-python | — | [v7.1.0](https://github.com/actions/setup-python/releases/tag/v7.1.0) |
| actions/setup-dotnet | — | [v6.1.0](https://github.com/actions/setup-dotnet/releases/tag/v6.1.0) |
| Hosted runners | ubuntu-latest, windows-latest, macos-15, macos-26-intel | ubuntu-latest, windows-latest, macos-26, macos-26-intel |

[Checkout 7](https://github.com/actions/checkout/releases/tag/v7.0.0) changes trust checks for pull_request_target and workflow_run. This workflow uses pull_request. [Cache 6](https://github.com/actions/cache/releases/tag/v6.0.0) changes module packaging and supports the existing key and path inputs. The workflow uses the action directly. No custom Node import needs migration.
