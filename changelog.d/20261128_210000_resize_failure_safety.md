---
bump: patch
---

### Fixed
- `FileMapped::grow` and `FileMapped::shrink` no longer leave a dangling view when resizing or remapping the file fails. On Unix the new view is mapped before the old one is released, and `shrink` truncates the file only after the smaller view is live. On Windows, where a mapped file cannot be resized, the old view is restored after a failure, or the elements are detached without being dropped if even that fails.
- `RawMem::shrink` lowers the length before dropping the tail, like `Vec::truncate`, so a panicking destructor leaks the remaining tail instead of dropping values twice. A `FileMapped` also stops treating the dropped tail as initialized file data.

### Changed
- The doublets persistence example now uses doublets 0.21.0, which depends on platform-mem 0.4, so its `[patch]` applies again. CI fails with an explicit message if the example stops using the local crate.
