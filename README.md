# platform-mem

[![Crates.io](https://img.shields.io/crates/v/platform-mem.svg)](https://crates.io/crates/platform-mem)
[![Docs.rs](https://docs.rs/platform-mem/badge.svg)](https://docs.rs/platform-mem)
[![License](https://img.shields.io/crates/l/platform-mem.svg)](LICENSE)

Low-level memory for [LinksPlatform](https://github.com/linksplatform): one
`RawMem` trait over heap allocations, memory-mapped files, anonymous virtual
memory, fixed buffers, positional file I/O and memories spread over several
files or drives. It is the Rust counterpart of the C#
[Platform.Memory](https://github.com/linksplatform/Memory) library and works
on Linux, Windows and macOS.

## Installation

```toml
[dependencies]
platform-mem = "0.5"
# Or, for AsyncMem / AsyncFileMem:
# platform-mem = { version = "0.5", features = ["async"] }
```

The crate works on stable Rust (edition 2024, Rust 1.85 or newer).

## Backends

| Rust type | Storage | C# `Platform.Memory` counterpart |
|-----------|---------|----------------------------------|
| `Global<T>`, `System<T>` | Global or system allocator | `HeapResizableDirectMemory` |
| `Alloc<T, A>` | Any `allocator_api2` allocator | — |
| `FileMapped<T>` | Memory-mapped file | `FileMappedResizableDirectMemory` |
| `TempFile<T>` | Memory-mapped temporary file | `TemporaryFileMappedResizableDirectMemory` |
| `VirtualMem<T>` | Anonymous virtual memory pages | `VirtualResizableDirectMemory` ([Memory#11]) |
| `ArrayMem<T, S>`: `InlineMem<T, N>`, `SliceMem<T>`, `VirtualArray<T>`, boxed | Fixed-capacity slots | `ArrayMemory`, non-resizable memory ([Memory#48]) |
| `FileArray<T>` | File read and written element by element, without mapping | `FileArrayMemory` |
| `Segmented<M, F>` | One array over many memories, e.g. files on several drives | `DistributedDirectMemory` ([Memory#21]) |
| `AsyncMem<M>`, `AsyncFileMem<T>` | Any memory on a dedicated I/O thread (`async` feature) | — |

| C# interface | Rust |
|--------------|------|
| `IMemory.Size` | `RawMem::len` (and `Resizable::capacity`) |
| `IArrayMemory<T>` indexer | `Deref<Target = [T]>`: `mem[i]`, `mem.get(i)`, `mem.iter()` |
| `IDirectMemory.Pointer` | `mem.as_ptr()`, `mem.as_mut_ptr()` |
| `IResizableDirectMemory.ReservedCapacity` | `Resizable::capacity`, `set_capacity`, `reserve`, `shrink_to_fit` |
| `IResizableDirectMemory.UsedCapacity` | `RawMem::len`, `grow_*`, `shrink`, `truncate`, `resize` |
| `DirectMemoryAsArrayMemoryAdapter` ([Memory#22]) | Not needed: every memory is already a slice |

## Usage

Every backend is grown and shrunk through `RawMem` and accessed as a slice:

```rust
use platform_mem::{Global, RawMem};

fn main() -> platform_mem::Result<()> {
    let mut mem = Global::<u64>::new();
    mem.grow_filled(10, 42)?;
    mem.grow_from_slice(&[1, 2, 3])?;
    mem[0] = 7;
    assert_eq!(mem.len(), 13);
    assert_eq!(mem.iter().sum::<u64>(), 7 + 9 * 42 + 6);

    mem.shrink(5)?;
    mem.truncate(2)?;
    assert_eq!(mem[..], [7, 42]);
    Ok(())
}
```

Code written against `RawMem` works with any backend:

```rust
use platform_mem::{FileMapped, Global, RawMem, VirtualMem};

fn numbers(mut mem: impl RawMem<Item = u32>) -> platform_mem::Result<u32> {
    mem.grow_with(100, || 1)?;
    for (i, slot) in mem.allocated_mut().iter_mut().enumerate() {
        *slot += i as u32;
    }
    Ok(mem.allocated().iter().sum())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(numbers(Global::new())?, 5050);
    assert_eq!(numbers(VirtualMem::new())?, 5050);
    assert_eq!(numbers(FileMapped::new(tempfile::tempfile()?)?)?, 5050);
    Ok(())
}
```

### Files

`FileMapped` maps a file. Elements the file already stores are kept by
`grow_filled`, `grow_zeroed` and `grow_with`, which initialize only the new
tail, and can be adopted as they are with `grow_assumed`:

```rust
use platform_mem::{FileMapped, RawMem};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("data.bin");
    {
        let mut mem = FileMapped::<u64>::from_path(&path)?;
        mem.grow_from_slice(&[1, 2, 3])?;
    } // Synced and unmapped on drop.

    let mut mem = FileMapped::<u64>::from_path(&path)?;
    // SAFETY: the file stores valid `u64`s.
    assert_eq!(unsafe { mem.grow_assumed(3)? }, [1, 2, 3]);
    Ok(())
}
```

The file length determines the stored extent, so applications track their
logical element count themselves; see the
[doublets persistence example](examples/doublets_persistence).

`FileArray` reads and writes elements of plain-data types without mapping,
which suits network drives and huge files:

```rust
use platform_mem::FileArray;

fn main() -> platform_mem::Result<()> {
    let array = FileArray::<u32>::temp()?;
    array.set(2, 7)?; // Extends the file with zeroed elements.
    assert_eq!(array.to_vec()?, [0, 0, 7]);
    assert_eq!(array.get(3)?, None);
    Ok(())
}
```

### Capacity

Growable backends implement `Resizable`, like `Vec`:

```rust
use platform_mem::{Global, RawMem, Resizable, capacity};

fn main() -> platform_mem::Result<()> {
    let mut mem = Global::<u8>::new();
    mem.reserve_exact(capacity::page_size())?;
    mem.grow_filled(10, 0)?;
    assert!(mem.capacity() >= 4096 && mem.len() == 10);
    mem.shrink_to_fit()?;
    assert_eq!(mem.capacity(), 10);
    Ok(())
}
```

### Fixed and preallocated memory

`ArrayMem` never reallocates, so pointers into it stay valid while it grows.
Its slots can be inline, boxed, borrowed or virtual memory:

```rust
use platform_mem::{ArrayMem, Error, InlineMem, RawMem, SliceMem};
use std::mem::MaybeUninit;

fn main() -> platform_mem::Result<()> {
    let mut inline = InlineMem::<u8, 4>::new_inline();
    inline.grow_from_slice(b"abc")?;
    assert!(matches!(inline.grow_filled(2, 0), Err(Error::OverGrow { .. })));

    let mut buffer = [MaybeUninit::uninit(); 8];
    let mut borrowed: SliceMem<u16> = ArrayMem::new(&mut buffer[..]);
    borrowed.grow_filled(8, 1)?;
    assert_eq!(borrowed.iter().sum::<u16>(), 8);
    Ok(())
}
```

### Memory over several files or drives

```rust
use platform_mem::{FileMapped, RawMem, Segmented};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let drives = [tempfile::tempdir()?, tempfile::tempdir()?];
    let mut mem = Segmented::new(1024, |segment: usize| {
        let drive = &drives[segment % drives.len()];
        FileMapped::<u64>::from_path(drive.path().join(format!("{segment}.bin")))
    });
    mem.grow_filled(3000, 1)?;
    mem[2999] = 2;
    assert_eq!(mem.segments().len(), 3);
    assert_eq!(mem.iter().sum::<u64>(), 3001);
    Ok(())
}
```

### Dynamic dispatch

```rust
use platform_mem::{ErasedMem, Global, RawMem, TempFile};

fn main() -> platform_mem::Result<()> {
    let mut memories: Vec<Box<dyn ErasedMem<Item = u64>>> =
        vec![Box::new(Global::new()), Box::new(TempFile::new()?)];
    for mem in &mut memories {
        mem.grow_filled(5, 0)?;
    }
    Ok(())
}
```

### Async (requires the `async` feature)

`AsyncMem` moves any memory to its own I/O thread, so page faults of a mapped
file never block async tasks. `with` runs any operation of the backend:

```rust
use platform_mem::{AsyncFileMem, RawMem};

#[tokio::main]
async fn main() -> platform_mem::Result<()> {
    let mut mem = AsyncFileMem::<u64>::temp()?;
    mem.grow_filled(100, 42).await?;
    mem.set(0, 123).await?;
    assert_eq!(mem.get(0).await?, Some(123));
    let sum = mem.with(|mem| mem.iter().sum::<u64>()).await?;
    assert_eq!(sum, 123 + 99 * 42);
    mem.shutdown().await // Or drop it, which blocks until the file is synced.
}
```

## Building blocks

Every type is assembled from public parts, so custom backends and
workarounds reuse them instead of copying code:

| Module or item | Provides |
|----------------|----------|
| `RawPlace<T>` | Pointer, length and capacity with their invariants; `fill_tail`, `truncate`, `set_len` |
| `utils` | `fill_slots`, `truncate_slots`, `shrunk_len`, `range` |
| `uninit` | Stable `MaybeUninit` slice helpers |
| `capacity` | `page_size`, `round_up`, `bytes_of`, `page_elements`, `grown` |
| `Slots` | Storage trait of `ArrayMem`, for custom buffers |
| `virtual_mem::map_anonymous` | Anonymous page mapping |
| `file_array::{read_at, write_at, read_exact_at, write_all_at, byte_offset}` | Positional file I/O on every platform |
| `FileMapped::{remap, map, adopt_view, sync, close, stored_len}` | Manual file mapping control |
| `async_mem::{spawn_io_thread, Task, broken_pipe}` | The I/O thread of `AsyncMem` |
| `segmented::{locate, SegmentFactory}` | Index arithmetic and segment creation of `Segmented` |
| `impl_slice_access!` | Slice access (`Deref`, `AsRef`, `IntoIterator`) for custom memory types |

## Errors

`Error` covers capacity overflow (`CapacityOverflow`), growing past a fixed
capacity (`OverGrow`), lowering the capacity below the used length
(`CapacityBelowUsed`), allocator failures (`AllocError`) and I/O errors
(`System`). Failed operations leave the memory valid: `FileMapped` keeps a
mapped view when resizing fails, and a panicking destructor or initializer
leaks elements instead of dropping them twice.

Opening, syncing and remapping files, reallocations, the I/O thread lifetime
and recovered failures are logged through the [`log`](https://crates.io/crates/log)
crate.

## Issues of the C# library

The open issues of [linksplatform/Memory](https://github.com/linksplatform/Memory/issues)
and how this crate handles them:

| Issue | Status here |
|-------|-------------|
| [Memory#93] Shrinking the reserved capacity of an empty memory throws or zero-fills a negative length | `set_capacity` below the current capacity only releases room; growth fills only the new tail (tested in `tests/resizable.rs`) |
| [Memory#92] C++ heap memory pairs `malloc`/`realloc` with `delete` | `Alloc` allocates, reallocates and frees through one allocator with the matching layout, and keeps the old block if reallocation fails |
| [Memory#90] Range checks in `ResizableDirectMemoryBase` | `utils::range`, `utils::shrunk_len` and `resizable::check_capacity` check every bound |
| [Memory#89] `const operator[]` in `IArrayMemory` | `Index` through `Deref` to slices, plus the non-panicking `get` |
| [Memory#88] `Close()` of the file-mapped memory | `FileMapped::close(self)` consumes the memory, syncs and reports errors; drop does the same |
| [Memory#87] Capacity rounding overshoots by a page | `capacity::round_up` rounds to the next multiple without adding a page for exact multiples |
| [Memory#75] Static polymorphism instead of interface inheritance | Generic `RawMem`/`Resizable` traits, with `ErasedMem` for dynamic dispatch |
| [Memory#48] Non-resizable memory implementations | `ArrayMem`, `InlineMem`, `SliceMem`, `VirtualArray` |
| [Memory#22] Convert `IArrayMemory` into `IDirectMemory` | Every memory is both a slice and a pointer |
| [Memory#21] `DistributedDirectMemory` | `Segmented` |
| [Memory#11] `VirtualResizableDirectMemory` | `VirtualMem`, `VirtualArray` |
| [Memory#24] (closed) Page size | `capacity::page_size` |
| [Memory#67], [Memory#49], [Memory#16] Documentation | Rustdoc for every public item, built with `-D warnings` in CI; README examples are doctests |
| [Memory#42], [Memory#15] C++ translation, issue tracking | Not applicable to Rust |

[Memory#11]: https://github.com/linksplatform/Memory/issues/11
[Memory#15]: https://github.com/linksplatform/Memory/issues/15
[Memory#16]: https://github.com/linksplatform/Memory/issues/16
[Memory#21]: https://github.com/linksplatform/Memory/issues/21
[Memory#22]: https://github.com/linksplatform/Memory/issues/22
[Memory#24]: https://github.com/linksplatform/Memory/issues/24
[Memory#42]: https://github.com/linksplatform/Memory/issues/42
[Memory#48]: https://github.com/linksplatform/Memory/issues/48
[Memory#49]: https://github.com/linksplatform/Memory/issues/49
[Memory#67]: https://github.com/linksplatform/Memory/issues/67
[Memory#75]: https://github.com/linksplatform/Memory/issues/75
[Memory#87]: https://github.com/linksplatform/Memory/issues/87
[Memory#88]: https://github.com/linksplatform/Memory/issues/88
[Memory#89]: https://github.com/linksplatform/Memory/issues/89
[Memory#90]: https://github.com/linksplatform/Memory/issues/90
[Memory#92]: https://github.com/linksplatform/Memory/issues/92
[Memory#93]: https://github.com/linksplatform/Memory/issues/93

## License

Released into the public domain under the [Unlicense](LICENSE).

## Related projects

- [doublets-rs](https://github.com/linksplatform/doublets-rs): doublet links stored in this memory
- [Platform.Memory](https://github.com/linksplatform/Memory): the C# and C++ library
