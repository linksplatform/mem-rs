# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

<!-- changelog-insert-here -->
## [0.11.0] - 2026-12-27

### Changed
- Require Rust 1.101.0 and refresh library, example and development dependencies. The C# fixture generator now targets .NET 11.

### Security
- Replace unmaintained chrono in release scripts and include script dependencies in the weekly advisory check.

### Fixed
- Restore Python dependency graph updates and distinguish hosted runner shortages from failed tests. Harden release and pull request checks.

## [0.10.0] - 2026-12-27

### Added
- Map exact read-only and fixed writable files and schedule cancellable periodic syncs.
- Reserve stable virtual addresses, commit pages on access and reclaim zero pages with optional raw-file persistence.
- Compute indexed values on demand and explicitly write contiguous snapshots back to indexed storage.
- Configure growth steps, observe pointer and capacity changes, and manage reservations through shared, segmented and async memory.

### Changed
- Use windows-sys 0.101 for Windows builds and tests and refresh audited Serde dependencies.
- Keep standalone release optimization settings in repository-local Cargo configuration and omit redundant homepage metadata for workspace consumers.

## [0.9.0] - 2026-12-04

### Security
- Refresh the library and persistence example lockfiles to patched dependency versions and remove the unused, unmaintained `paste` test dependency.
- Require dependency audits, including informational advisories and yanked versions, before package builds and releases, and verify the committed dependency graph in CI.

### Added

- `FileMapped::close_truncated()` flushes and releases the mapping, truncates the file to the logical element byte length, and syncs it without remapping. This supports headerless native-endian exchange with C# and C++, including empty arrays and short arrays ending in zero. Existing `close()` and drop behavior still preserve the reservation.

## [0.8.0] - 2026-12-03

### Fixed

- `FileMapped` growth through `grow`, `grow_filled`, `grow_with`, `grow_zeroed`, and `grow_zeroable` initializes every added element by default. Safe code can no longer read stale file bytes as `bool`, `String`, or other types with invalid bit patterns.

### Added

- `FileMapped::preserving` makes growth adopt stored elements as it reaches them, for types that implement `bytemuck::AnyBitPattern`. `FileMapped::preserving_unchecked` is its `unsafe` form for other plain-data types, such as `LinkPart<u32>` from Doublets.

### Changed

- Opening a file with `from_path`, `new`, or `with_mapper` no longer preserves its data on growth. Use `FileMapped::open` or `adopt_stored` to adopt the stored elements at once, or `preserving` to adopt them during staged growth.

## [0.7.1] - 2026-11-29

### Fixed

- Clarify which backends provide direct slice access and document how to use the positional, segmented, shared and async APIs.
- Keep the README installation examples in sync with the package version and prevent repeated entries and spacing errors in the changelog.

## [0.7.0] - 2026-11-29

### Fixed

- Serialize `FileArray` appends, extending writes, and resizes so concurrent appends keep distinct indices and their data.
- Compute `FileArray` byte offsets in `u64` so 32-bit builds can access files past 4 GiB.

### Changed

- `FileArray`, `Shared`, and `AsyncMem` now report `Error::OutOfBounds` for out-of-bounds slice reads.

### Fixed
- Warn when `FileMapped::open` or `adopt_stored` ignores a trailing partial element.

### Added
- Document the `FileMapped` layout and test it against fixtures written by C# `Platform.Memory`.

## [0.6.3] - 2026-11-29

### Fixed

- Preserve persisted data when `FileMapped::shrink(0)`, `clear()`, or `truncate(0)` is called on an empty reopened view. Logical shrinking retains the mapping and file size. Explicit capacity reductions honor the minimum file size and preserve unadopted bytes.

## [0.6.2] - 2026-11-29

### Fixed

- Keep zeroed `FileMapped` growth sparse on Windows filesystems that support sparse ranges.

## [0.6.1] - 2026-11-29

### Fixed

- Restore Rust 1.85 compatibility for `RawPlace::current_memory` and check the library on that toolchain in CI.

## [0.6.0] - 2026-11-29

### Added

- `RawMem::resize_zeroable` and `resize_zeroed` take a target element count and return the whole initialized slice.
- `RawMem::raw_view` and `raw_element` expose the initialized raw slice and check element addresses without creating references.
- `AsyncMem::grow_zeroable` forwards zero-initialized growth to its backend.
- Borrowed `ErasedMem` objects and `Send`-only erased boxes also implement `RawMem`.

### Fixed

- Zeroed file growth leaves known-zero reserved capacity sparse on Unix while preserving complete persisted items and clearing incomplete items.
- Manual file truncation discards stored elements beyond the new end so they are initialized on subsequent growth.

## [0.5.0] - 2026-11-28

### Fixed

- `FileMapped::grow` and `FileMapped::shrink` no longer leave a dangling view when resizing or remapping the file fails. On Unix the new view is mapped before the old one is released, and `shrink` truncates the file only after the smaller view is live. On Windows, where a mapped file cannot be resized, the old view is restored after a failure, or the elements are detached without being dropped if even that fails.
- `RawMem::shrink` lowers the length before dropping the tail, like `Vec::truncate`, so a panicking destructor leaks the remaining tail instead of dropping values twice. A `FileMapped` also stops treating the dropped tail as initialized file data.

### Changed

- The doublets persistence example now uses doublets 0.21.0, which depends on platform-mem 0.4, so its `[patch]` applies again. CI fails with an explicit message if the example stops using the local crate.

### Added

- Backends matching the C# `Platform.Memory` library:
  - `ArrayMem<T, S>`, with `InlineMem`, `SliceMem`, `VirtualArray` and boxed slots, is fixed-capacity memory that never reallocates (`ArrayMemory`, Memory#48).
  - `VirtualMem<T>` is growable memory in anonymous pages (`VirtualResizableDirectMemory`, Memory#11).
  - `FileArray<T>` reads and writes file elements with positional I/O instead of a mapping (`FileArrayMemory`).
  - `Segmented<M, F>` spreads one array over memories created on demand, for example files on several drives (`DistributedDirectMemory`, Memory#21).
- The `Resizable` trait (`capacity`, `set_capacity`, `reserve`, `reserve_exact`, `shrink_to_fit`, `spare_capacity`) covers growable contiguous backends and matches `IResizableDirectMemory`. Lowering the capacity below the used length fails with the new `Error::CapacityBelowUsed`.
- `RawMem` gains `len`, `is_empty`, `truncate`, `clear`, `resize`, `resize_with` and a safe `grow_zeroable` for `bytemuck::Zeroable` items.
- The built-in contiguous backends dereference to slices and implement `AsRef`, `AsMut` and `IntoIterator`. Custom memory types get the same through the exported `impl_slice_access!`.
- Public building blocks:
  - `RawPlace`, `Slots`, `uninit`, `CallOnce` and `FillFn`.
  - `utils::{fill_slots, truncate_slots, shrunk_len, range}`.
  - `capacity::{page_size, round_up, bytes_of, page_elements, grown}`.
  - `virtual_mem::map_anonymous`.
  - `file_array::{read_at, write_at, read_exact_at, write_all_at, byte_offset}`.
  - `segmented::{locate, SegmentFactory}`.
  - `async_mem::{spawn_io_thread, Task, broken_pipe}`.
  - The `FileMapped` remap primitives with `sync`, `close` and `stored_len`.
- `AsyncMem<M>` runs any backend on its own I/O thread. `with` runs arbitrary operations on that thread and `shutdown` waits for the thread to finish. A panicking task no longer stops the thread.
- Opening, syncing and remapping files, reallocations, the I/O thread lifetime and recovered failures are logged through `log`.
- The README maps every open issue of the C# library to its Rust counterpart, and its examples now run as doctests.

### Changed

- **Breaking:**
  - The inherent `capacity`, `reserve` and `shrink_to_fit` methods of `Global`, `System` and `Alloc` moved to the `Resizable` trait. Import `platform_mem::Resizable` to call them.
  - The unused and unsound `PreAlloc` draft was removed; use `ArrayMem` or `SliceMem` instead.
  - `AsyncFileMem<T>` is now an alias of `AsyncMem<FileMapped<T>>`.
  - The out-of-bounds `read_slice` and `write_slice` of `AsyncMem`/`AsyncFileMem` now return `Error::OverGrow`.
- `grow_zeroed_exact`, `grow_with_exact` and `grow_filled_exact` are deprecated aliases of `grow_zeroed`, `grow_with` and `grow_filled`.

### Fixed

- `Alloc` keeps the old allocation when the allocator fails to reallocate, so the allocation is freed with the layout it was allocated with (Memory#92).
- Lowering the reserved capacity of an empty memory works on every backend (Memory#93).

### Added

- Pluggable mmap backends behind the `map::Mapper` and `map::View` traits:
  - `map::Memmap2` uses memmap2. It is behind the `memmap2` feature, which is on by default.
  - `map::MmapRs` uses mmap-rs (the `mmap-rs` feature).
  - `map::Native` needs no dependency. It uses `mmap` on Unix and `CreateFileMappingW`/`MapViewOfFile` on Windows.
  - `map::DefaultMapper` is the first enabled of these.
  - The mapper is chosen by a new type parameter: `FileMapped<T, M>`, `TempFile<T, M>`, `VirtualMem<T, M>`, `VirtualSlots<T, M>` and `AsyncFileMem<T, M>`.
  - New constructors: `with_mapper`, `from_path_with_mapper` and `open_with_mapper`.
  - The file-backed types can read and write the same files with each mapper.
- On Windows, the mmap-rs and native backends grow a mapped file by creating a larger mapping (`Mapper::EXTENDS_FILE`). This works even while another view of the file is open.
- `Shared<M>` and `WeakShared<M>` share any memory between threads behind a reader-writer lock. The lock keeps working after a holder panics. They provide `get`, `set`, `read_slice`, `write_slice`, `grow_filled`, `grow_from_slice`, `shrink`, `with` and `with_mut`.
- `FileMapped::open` adopts every stored element of a file.
- Flushing:
  - `FileMapped` gains `flush`, `flush_async` and `flush_range`.
  - A `Flusher` flushes from another thread, and fails with `BrokenPipe` once the memory is gone.
  - `TempFile` forwards the flush methods and exposes its `FileMapped`.
- `AsyncFileMem` gains `open`, `flush`, `sync` and `flusher`.
- CI runs clippy and the tests with only the native mapper and with only the mmap-rs mapper, on Linux, macOS and Windows.

### Changed

- **Breaking:**
  - `memmap2` is now an optional dependency (on by default). With `default-features = false`, the native mapper is used.
  - `FileMapped::view` and `MappedFile::view` return a read-only `ViewGuard`, so safe code can no longer get a mutable view through `&self`. Use the `unsafe` `MappedFile::view_mut` instead.
  - `FileMapped::mapped` returns `&MappedFile`.
  - The following now take or return an `Option` of the mapper's view, with `None` for an empty mapping: `FileMapped::map` and `adopt_view`, `virtual_mem::map_anonymous::<M>`, and `VirtualMem::view`.
  - A `FileMapped` keeps its file a whole number of pages long. Reopening adopts the elements past the written ones as zeros.

### Fixed

- Bytes cut by a shrink, and reused file bytes, read as zeros when `grow_zeroed` grows over them again, on every mapper.
- The mmap-rs flush checks its range even when it is empty, and an empty flush at the end of a memmap2 view no longer fails on Windows (`FlushViewOfFile` treats a zero length as "to the end").

## [0.4.0] - 2026-10-28

### Fixed

- Preserve already-initialized elements in `RawMem::grow_filled`, `grow_zeroed`, and `grow_with`, so reopening a `FileMapped` or `AsyncFileMem` keeps persisted data, including doublets stores.
- Initialize fresh file padding with the requested values while preserving existing complete file elements across repeated growth and truncation.
- Keep `grow_zeroed_exact` writes within the uninitialized tail instead of writing past the grown region.

## [0.3.0] - 2026-04-13

### Fixed

- Fixed GitHub Release creation failure caused by unsupported look-ahead regex in `create-github-release.rs` (Rust's `regex` crate does not support look-around assertions)
- Added crates.io and docs.rs badges to GitHub Release notes, matching the template repository best practices

## [0.2.0] - 2026-04-13

### Changed

- **Migrated from Rust nightly to stable Rust** - The crate now works on stable Rust!
- Added `allocator-api2` dependency for allocator API functionality on stable Rust
- Replaced unstable `fn_traits`/`unboxed_closures` features with a custom `FillFn` trait
- Replaced unstable `slice_ptr_get`/`ptr_as_uninit` features with manual pointer arithmetic
- Replaced unstable `slice_range` with a manual bounds-checking implementation
- Implemented stable alternatives for `MaybeUninit` slice methods in `uninit` module:
  - Added `uninit::assume_init_mut()` as stable alternative to `MaybeUninit::slice_assume_init_mut()`
  - Added `uninit::write_clone_of_slice()` as stable alternative to `MaybeUninit::write_slice_cloned()`
- Updated CI workflow to use `dtolnay/rust-toolchain@stable`

### Updated

- Updated dependencies to latest versions:
  - `memmap2`: 0.7 -> 0.9
  - `tempfile`: 3.3 -> 3
  - `thiserror`: 1.0 -> 2
- Updated documentation to reflect stable Rust compatibility

### Changed

- Upgraded to Rust edition 2024 with proper unsafe block handling
- Updated allocator-api2 from 0.2 to 0.4
- Updated criterion from 0.5 to 0.8
- Updated rustfmt.toml to stable-only options

### Fixed

- Fixed 8 clippy warnings (missing Safety docs, suspicious_open_options, is_multiple_of, io_other_error)
- Fixed Error::OverAlloc bug in prealloc.rs (variant didn't exist, corrected to OverGrow)
- Fixed PreAlloc::grow() signature to match RawMem trait
- Fixed broken intra-doc links

### Added

- Comprehensive doc comments for all public types and methods
- Crate-level documentation with examples and feature table
- Automated documentation deployment to GitHub Pages via CI/CD
- Moved async_mem tests from src/ to tests/ directory
- Case study document for issue #28

### Fixed

- Fixed CI/CD Auto Release failure caused by version regex not handling SemVer pre-release versions (e.g., `0.1.0-pre+beta.2`)
- Verified all repository files use Unlicense (public domain) — no LGPL references found

### Changed

- Replaced Node.js (.mjs) CI/CD scripts with Rust (.rs) scripts using rust-script, matching the template at link-foundation/rust-ai-driven-development-pipeline-template
- Updated GitHub Actions workflow with lint checks (clippy, rustfmt), change detection, version modification guard, crates.io publishing, and changelog PR support
- Updated action versions to latest (actions/checkout@v6, actions/cache@v5, peter-evans/create-pull-request@v8)
- Added `RUSTFLAGS: -Dwarnings` to treat warnings as errors in CI

### Fixed

- Fixed version from `0.1.0-pre+beta.2` (pre-release/beta) to `0.1.0` (proper SemVer) to enable crates.io publishing
- Added missing Cargo.toml metadata required for crates.io: `readme`, `keywords`, `categories`, `rust-version`, `[lib]`, `[lints]`, `[profile.release]`
