---
bump: minor
---

### Added
- Pluggable mmap backends behind the `map::Mapper` and `map::View` traits:
  - `map::Memmap2` uses memmap2. It is behind the `memmap2` feature, which is on by default.
  - `map::MmapRs` uses mmap-rs (the `mmap-rs` feature).
  - `map::Native` needs no dependency. It uses `mmap` on Unix and `CreateFileMappingW`/`MapViewOfFile` on Windows.
  - `map::DefaultMapper` is the first enabled of these.
  - The mapper is chosen by a new type parameter: `FileMapped<T, M>`, `TempFile<T, M>`, `VirtualMem<T, M>`, `VirtualSlots<T, M>` and `AsyncFileMem<T, M>`.
  - New constructors: `with_mapper`, `from_path_with_mapper` and `open_with_mapper`.
  - All backends read and write the same files.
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
