---
bump: minor
---

### Fixed

- Serialize `FileArray` appends, extending writes, and resizes so concurrent appends keep distinct indices and their data.
- Compute `FileArray` byte offsets in `u64` so 32-bit builds can access files past 4 GiB.

### Changed

- `FileArray`, `Shared`, and `AsyncMem` now report `Error::OutOfBounds` for out-of-bounds slice reads.
