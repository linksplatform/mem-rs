---
bump: patch
---

### Fixed

- Preserve persisted data when `FileMapped::shrink(0)`, `clear()`, or `truncate(0)` is called on an empty reopened view. Logical shrinking retains the mapping and file size. Explicit capacity reductions honor the minimum file size and preserve unadopted bytes.
