---
bump: minor
---

### Fixed
- `FileMapped` growth initializes every added element, preventing stale file bytes from being exposed as `bool`, `String`, or other types with validity restrictions.

### Changed
- To keep existing file data before growing, use `FileMapped::open` or call `adopt_stored` for `AnyBitPattern` element types. Ordinary growth overwrites any preexisting bytes in the added region.
