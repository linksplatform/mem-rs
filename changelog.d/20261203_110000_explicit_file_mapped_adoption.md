---
bump: minor
---

### Fixed

- `FileMapped` growth through `grow`, `grow_filled`, `grow_with`, `grow_zeroed`, and `grow_zeroable` initializes every added element by default. Safe code can no longer read stale file bytes as `bool`, `String`, or other types with invalid bit patterns.

### Added

- `FileMapped::preserving` makes growth adopt stored elements as it reaches them, for types that implement `bytemuck::AnyBitPattern`. `FileMapped::preserving_unchecked` is its `unsafe` form for other plain-data types, such as `LinkPart<u32>` from Doublets.

### Changed

- Opening a file with `from_path`, `new`, or `with_mapper` no longer preserves its data on growth. Use `FileMapped::open` or `adopt_stored` to adopt the stored elements at once, or `preserving` to adopt them during staged growth.
