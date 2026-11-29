---
bump: minor
---

### Added
- `RawMem::resize_zeroable` and `resize_zeroed` take a target element count and return the whole initialized slice.
- `RawMem::raw_view` and `raw_element` expose the initialized raw slice and check element addresses without creating references.
- `AsyncMem::grow_zeroable` forwards zero-initialized growth to its backend.
- Borrowed `ErasedMem` objects and `Send`-only erased boxes also implement `RawMem`.

### Fixed
- Zeroed file growth leaves known-zero reserved capacity sparse on Unix while preserving complete persisted items and clearing incomplete items.
- Manual file truncation discards stored elements beyond the new end so they are initialized on subsequent growth.
