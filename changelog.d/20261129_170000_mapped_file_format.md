---
bump: minor
---

### Changed

- Trim `FileMapped` files to their stored byte length on close and drop. Typed adoption reports invalid data for a trailing partial element. This shares the native, headerless format with C# and C++ Platform.Memory.
