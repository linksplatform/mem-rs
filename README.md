# platform-mem

[![Crates.io](https://img.shields.io/crates/v/platform-mem.svg)](https://crates.io/crates/platform-mem)
[![Docs.rs](https://docs.rs/platform-mem/badge.svg)](https://docs.rs/platform-mem)
[![License](https://img.shields.io/crates/l/platform-mem.svg)](LICENSE)

Low-level memory for [LinksPlatform](https://github.com/linksplatform).
`RawMem` provides a common API for contiguous memory. The crate also
supports positional file I/O, segmented storage, and shared and async
access. It is the Rust counterpart of the C#
[Platform.Memory](https://github.com/linksplatform/Memory) library and works
on Linux, Windows and macOS.

## Installation

```toml
[dependencies]
platform-mem = "0.11.0"
# Or, for AsyncMem / AsyncFileMem:
# platform-mem = { version = "0.11.0", features = ["async"] }
# Or, mapping with mmap-rs instead of memmap2:
# platform-mem = { version = "0.11.0", default-features = false, features = ["mmap-rs"] }
```

| Feature | Enables |
|---------|---------|
| `memmap2` (default) | `map::Memmap2`, mapping through [memmap2](https://crates.io/crates/memmap2) |
| `mmap-rs` | `map::MmapRs`, mapping through [mmap-rs](https://crates.io/crates/mmap-rs) |
| `async` | `AsyncMem` and `AsyncFileMem` (through tokio's channels, usable from any runtime) |

Without any feature, the dependency-free `map::Native` backend maps memory
with `mmap` on Unix and `CreateFileMappingW` on Windows.

The crate works on stable Rust (edition 2024, Rust 1.101.0 or newer).

## Backends

| Rust type | Storage | C# `Platform.Memory` counterpart |
|-----------|---------|----------------------------------|
| `Global<T>`, `System<T>` | Global or system allocator | `HeapResizableDirectMemory` |
| `Alloc<T, A>` | Any `allocator_api2` allocator | — |
| `FileMapped<T>` | Memory-mapped file | `FileMappedResizableDirectMemory` |
| `TempFile<T>` | Memory-mapped temporary file | `TemporaryFileMappedResizableDirectMemory` |
| `VirtualMem<T>` | Anonymous virtual memory pages | `VirtualResizableDirectMemory` ([Memory#11]) |
| `ArrayMem<T, S>`: `InlineMem<T, N>`, `SliceMem<T>`, `VirtualArray<T>`, boxed | Fixed-capacity slots | `ArrayMemory`, non-resizable memory ([Memory#48]) |
| `ReadOnlyFile<T>` | Exact immutable native mapping | `FileMappedResizableDirectMemory (read-only)` |
| `FixedFile<T>` | Exact writable mapping | `FileMappedFixedDirectMemory` |
| `StableVirtualMem<T>` | Bounded in-place growth | `VirtualResizableDirectMemory` |
| `DemandPagedMemory` | Scoped byte access | `DemandPagedMemory` |
| `DynamicMemory` | Zero-page reclamation and optional raw storage | `DynamicMemory` |
| `FunctionArray` | Computed indexed values | `FunctionArrayMemory` |
| `Snapshot` | Owned contiguous copy | `ArrayMemoryAsDirectMemoryAdapterGeneral` |
| `FileArray<T>` | File read and written with positional I/O | `FileArrayMemory` |
| `Segmented<M, F>` | One array over many memories, e.g. files on several drives | `DistributedDirectMemory` ([Memory#21]) |
| `Shared<M>`, `WeakShared<M>` | Shared access behind a reader-writer lock and weak handles to it | `SharedMemory` |
| `AsyncMem<M>`, `AsyncFileMem<T, M>` | Access through a dedicated I/O thread (`async` feature) | `AsyncMemory` |

| C# interface | Rust for contiguous memory |
|--------------|------|
| `IMemory.Size` | `RawMem::len` (and `Resizable::capacity`) |
| `IArrayMemory<T>` indexer | `Deref<Target = [T]>`: `mem[i]`, `mem.get(i)`, `mem.iter()` |
| `IDirectMemory.Pointer` | `mem.as_ptr()`, `mem.as_mut_ptr()` |
| `IResizableDirectMemory.ReservedCapacity` | `Resizable::capacity`, `set_capacity`, `reserve`, `shrink_to_fit` |
| `IResizableDirectMemory.UsedCapacity` | `RawMem::len`, `grow_*`, `shrink`, `truncate`, `resize` |
| `DirectMemoryAsArrayMemoryAdapter` ([Memory#22]) | Built-in slice access on contiguous backends |

## Usage

`Alloc`, `Global`, `System`, `FileMapped`, `TempFile`, `VirtualMem`, `StableVirtualMem`, `FixedFile`, `Growth` and
`ArrayMem` (including its aliases) implement `RawMem` and dereference to
slices. Mutable borrows of `RawMem` and boxed or mutably borrowed
`dyn ErasedMem` also implement `RawMem`. Generic code can use
`allocated()` and `allocated_mut()` to access the initialized slice.

`FileArray` uses positional reads and writes. `Segmented` indexes and
iterates across separate segments. `Shared` uses lock guards and closures,
and `WeakShared` upgrades to a `Shared` while it is still alive.
`AsyncMem` and `AsyncFileMem` use async methods that run work on the I/O thread.

A contiguous backend such as `Global` supports both `RawMem` growth methods
and normal slice operations.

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

Generic code can use any implementation of `RawMem`.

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

### Exact file lengths and periodic sync

Use `ReadOnlyFile<T>` to open an existing file with read permission alone.
It exposes every byte via `bytes()` and only complete `AnyBitPattern` elements
through the slice. `FixedFile<T>` requires `Pod` for writable elements and
rejects changes to the initialized length. Both handle empty files, leave
partial elements intact and keep the file size on drop. The constructors
are unsafe because another file handle could invalidate a live mapping.

`Flusher::periodic_sync` works with fixed, resizable and temporary mappings.
Keep the handle alive. Call `stop()` to interrupt the wait, join any in-flight
sync and receive worker errors. Release view locks first. Call `sync()`
separately for a final durability barrier.

```rust
use platform_mem::{FixedFile, ReadOnlyFile};
use std::time::Duration;

let dir = tempfile::tempdir()?;
let path = dir.path().join("records");
std::fs::write(&path, [0, 0, 99])?;
// SAFETY: only this scope accesses the private file, with one mapping at a time.
{
    let mut data = unsafe { FixedFile::<u16>::open(&path)? };
    let worker = data.flusher().periodic_sync(Duration::from_secs(1))?;
    data[0] = 42;
    worker.stop()?;
    data.sync()?;
}
let data = unsafe { ReadOnlyFile::<u16>::open(&path)? };
assert_eq!(&data[..], &[42]);
assert_eq!(data.bytes()[2], 99);
# Ok::<_, platform_mem::Error>(())
```

### Files

`FileMapped::from_path` and `FileMapped::new` start with an empty logical
slice. `grow_filled`, `grow_with` and `grow_zeroed` initialize every added
element, overwriting any file bytes in that region.

`FileMapped::open` adopts every complete stored element at once, including
any minimum-size padding or reserved space in the file. `adopt_stored` does
the same on an existing mapping. Both require `bytemuck::AnyBitPattern`.
Applications that need the number of elements in use track it themselves,
as shown in the [doublets persistence example](examples/doublets_persistence).
To adopt stored elements as staged growth reaches them, opt in with
`preserving()`, or with `unsafe preserving_unchecked()` for plain data that
does not implement `AnyBitPattern`:

```rust
use platform_mem::{FileMapped, RawMem};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("data.bin");
    FileMapped::<u64>::from_path(&path)?.grow_from_slice(&[1, 2, 3])?;

    let mut mem = FileMapped::<u64>::from_path(&path)?.preserving();
    assert_eq!(mem.grow_filled(2, 9)?, [1, 2]);
    assert_eq!(mem.grow_filled(1, 9)?, [3]);
    Ok(())
}
```

```rust
use platform_mem::{FileMapped, RawMem};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("data.bin");
    FileMapped::<u64>::from_path(&path)?.grow_from_slice(&[1, 2, 3])?;

    let mem = FileMapped::<u64>::open(&path)?;
    assert_eq!(mem[..4], [1, 2, 3, 0]);
    Ok(())
}
```

`grow_zeroable` and `resize_zeroable` require `bytemuck::Zeroable`, which
guarantees that zero bytes are a valid representation of a new element.
To initialize with a type's default value, pass `T::default()` to
`grow_filled` or `resize`. Use `unsafe grow_assumed` only when you can
guarantee that the requested region contains valid elements.

On Unix, `FileMapped` and `TempFile` leave known-zero file extensions
untouched during zeroed growth, including extensions reserved in advance.
On Windows, they use sparse file operations where the filesystem supports them.
Borrowed and type-erased backends forward the operation, and
`AsyncMem::grow_zeroable` uses the same backend behavior.
When the backend cannot guarantee zero bytes, growth initializes the tail
explicitly.

`flush`, `flush_async`, `flush_range` and `sync` write the elements back
without closing the file, and a `Flusher` does so from another thread:

```rust
use platform_mem::{RawMem, TempFile};
use std::thread;

fn main() -> platform_mem::Result<()> {
    let mut mem = TempFile::<u8>::new()?;
    mem.grow_filled(4096, 1)?;
    mem.flush_range(..100)?;
    let flusher = mem.as_file_mapped().flusher();
    thread::spawn(move || flusher.flush()).join().unwrap()?;
    Ok(())
}
```

#### On-disk format

`FileMapped<T>` stores the contiguous native-endian bytes of `T` in a
headerless array. Little-endian hosts write little-endian bytes. Writers and
readers must agree on the element size, layout, and endianness.

On reopen, the stored length for a non-zero-sized `T` is the file length
divided by `size_of::<T>()`, rounded down to whole elements. `FileMapped::open`
and `adopt_stored` emit a warning through `log` about trailing bytes from an
incomplete element and leave those bytes on disk.

Opening a short file extends it to `MIN_FILE_SIZE` (4096 bytes). The opening
instance excludes the bytes it just added from its stored length. Fresh
minimum-size or page padding reads as zero. Logical shrink, `close()`, and
drop keep the current file length. A later open counts every complete
element within that length, including existing padding and reserved space.
Applications can store the original used length in their own metadata.
See the [Doublets persistence example](examples/doublets_persistence).

Use `close_truncated()` when the file length must describe the logical array.
It drops the elements, flushes and releases the mapping, truncates to
`len() * size_of::<T>()` bytes, and syncs the file without creating another
mapping. Empty arrays produce empty files. Unused reservation and unadopted
stored bytes are discarded; adopt the data you want to keep before closing.

```rust
use platform_mem::{FileMapped, RawMem, Resizable};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = tempfile::NamedTempFile::new()?.into_temp_path();
    let mut mem = FileMapped::<u64>::from_path(&path)?;
    mem.set_capacity(512)?;
    mem.grow_from_slice(&[0x0102_0304_0506_0708, 2, 0])?;
    mem.close_truncated()?;
    assert_eq!(std::fs::metadata(&path)?.len(), 24);
    Ok(())
}
```

C# `Platform.Memory`'s `FileMappedResizableDirectMemory` truncates the file to
`UsedCapacity` bytes on disposal. Rust reads an exact array when that length
is a whole number of matching elements. For example, 24 bytes from three C#
`ulong` values open as three Rust `u64` values. If C# leaves 26 bytes, Rust
adopts those three values and warns about the two trailing bytes. When C# opens
a file written by Rust, its `UsedCapacity` is the entire file length in bytes,
including any padding. See the [C# fixtures](tests/fixtures/platform-memory).

### Mmap backends

Every mapped type takes a `Mapper` that chooses how pages are mapped:
`FileMapped<T, M>`, `TempFile<T, M>`, `VirtualMem<T, M>`, `VirtualArray<T, M>`
and `AsyncFileMem<T, M>`. `M` defaults to `DefaultMapper`, the first enabled
of `Memmap2`, `MmapRs` and `Native`. The file-backed types use the same
file format with every mapper.

```rust
use platform_mem::{FileMapped, RawMem, VirtualMem, map::{Mapper, Native}};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut native = VirtualMem::<u64, Native>::with_mapper();
    native.grow_filled(1000, 7)?;
    println!("mapped by {}", Native::NAME);

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("data.bin");
    FileMapped::<u32, Native>::from_path_with_mapper(&path)?.grow_filled(3, 5)?;
    // Read back with the default mapper.
    assert_eq!(FileMapped::<u32>::open(&path)?[..3], [5, 5, 5]);
    Ok(())
}
```

A custom backend implements `Mapper` and the `unsafe` `View` trait.

### Threads

`Shared` lets threads read and grow the same memory, with many readers or
one writer at a time. Its lock remains usable after a thread panics while
holding it.

```rust
use platform_mem::{FileMapped, RawMem, Shared};
use std::thread;

fn main() -> platform_mem::Result<()> {
    let mem = Shared::new(FileMapped::<u64>::new(tempfile::tempfile()?)?);
    let threads: Vec<_> = (0..4)
        .map(|i| {
            let mem = mem.clone();
            thread::spawn(move || mem.grow_filled(10, i))
        })
        .collect();
    for thread in threads {
        thread.join().unwrap()?;
    }
    assert_eq!(mem.len(), 40);
    assert_eq!(mem.get(0), mem.read().first().copied());
    mem.with(|file| file.sync())?;
    Ok(())
}
```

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

`RawMem::resize`, `resize_with` and `resize_zeroable` take a target element
count and return the whole initialized slice. The addition-based `grow`
methods return the added region.

Use `RawMem::raw_view` when a consumer needs to keep a raw pointer to the
initialized slice. `raw_element` checks an index against the view's length
without borrowing the slice. Reacquire the view after a resize attempt.
The caller is responsible for the validity and aliasing of any references
created from the raw pointers.

For growable contiguous backends, `Resizable` manages reserved capacity.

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

### Growth and notifications

Wrap a `Resizable` backend in `Growth` to receive changes after reservation,
including moves during failed recovery. A pointer event precedes a capacity
event when both change. Addresses are for comparison only. Reacquire the
slice after a resize attempt. An increment is relative to the current
capacity and counts elements. `set_capacity` and `reserve_exact` bypass it.

```rust
use platform_mem::{Global, Growth, GrowthPolicy, RawMem, Resizable};
use std::num::NonZeroUsize;

let policy = GrowthPolicy::Increment(NonZeroUsize::new(8).unwrap());
let mut memory = Growth::new(Global::<u64>::new(), policy, |event| println!("{event:?}"));
memory.resize(3, 7)?;
assert_eq!((memory.len(), memory.capacity()), (3, 8));
# Ok::<_, platform_mem::Error>(())
```

`Shared` and `AsyncMem` expose `capacity`, `reserve`, `reserve_exact`,
`set_capacity`, `resize` and `shrink_to_fit` under one lock or as one
queued operation. `Segmented::reserve` creates enough empty segments for
additional elements. `reserve_segments` takes a total segment count.
Explicitly reserved segments survive logical shrink. `shrink_to_fit`
drops unused segments. Individual backends still manage their own storage.

### Stable addresses and scoped pages

On Unix and Windows, `StableVirtualMem::<T>::new(maximum)` reserves addresses
up front and commits pages as element capacity increases. The base address
stays fixed. `DemandPagedMemory` takes a byte limit and lends a checked range
to a callback. `DynamicMemory` also checks whole affected pages after access
and releases all-zero pages, including on callback errors. Volatile changes
survive errors. With `DynamicMemory::from_path(path, limit)`, only successful
callbacks write back. File windows are then released. Bytes beyond EOF read
as zero. Clearing the last nonzero byte can scan backwards through the file
to trim it. Keep the file exclusive and call `sync()` for durability.

```rust
use platform_mem::{DynamicMemory, capacity::page_size};

let page = page_size();
let mut memory = DynamicMemory::new(page + 1)?;
memory.access(page - 1, 2, |bytes| {
    bytes[1] = 7;
    Ok(())
})?;
assert_eq!(memory.reclaimed_pages(), 1);
assert_eq!(memory.access(page, 1, |bytes| Ok(bytes[0]))?, 7);
# Ok::<_, platform_mem::Error>(())
```

### Computed values and snapshots

`FunctionArray` checks each index before invoking a fallible callback.
Use `FunctionArray::read_only` for a reader alone. `IndexedMemory` also
supports `FileArray`, `Segmented` and custom storage. A snapshot owns its
elements and writes only on explicit request. The target must have the
same length. A failed write can leave a prefix updated. Read-only snapshots
reject edits and write-back.

```rust
use platform_mem::{FunctionArray, IndexedMemory};
use std::{cell::RefCell, collections::HashMap};

let edits = RefCell::new(HashMap::new());
let mut squares = FunctionArray::new(4,
    |i| Ok(edits.borrow().get(&i).copied().unwrap_or(i * i)),
    |i, value| { edits.borrow_mut().insert(i, value); Ok(()) },
)?;
let mut snapshot = squares.snapshot()?;
snapshot.as_mut_slice()?[2] = 17;
assert_eq!(squares.get(2)?, 4);
snapshot.write_back(&mut squares)?;
assert_eq!(squares.get(2)?, 17);
# Ok::<_, platform_mem::Error>(())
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

`AsyncMem` moves a `Send + 'static` backend to its own I/O thread so mapped
file I/O runs off the async executor. It needs no particular runtime.
`with` runs any operation of the backend, and `AsyncFileMem` adds `open`,
`flush`, `sync` and `flusher`.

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
    mem.sync().await?;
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
| `map::{Mapper, View, DefaultMapper, Native, Memmap2, MmapRs}` | Mapping backends; `map::page_range` |
| `virtual_mem::{map_anonymous, view_ptr}` | Anonymous page mapping with any `Mapper` |
| `MappedFile`, `Flusher`, `ViewGuard` | A file with its view, flushed from any thread |
| `file_array::{read_at, write_at, read_exact_at, write_all_at, byte_offset}` | Positional file I/O on every platform |
| `FileMapped::{remap, remap_live, remap_extending, remap_unmapped, map, adopt_view, sync, close, close_truncated, stored_len}` | Manual file mapping control |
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
| [Memory#89] `const operator[]` in `IArrayMemory` | Slice indexing on contiguous backends, with backend-specific access methods elsewhere |
| [Memory#88] `Close()` of the file-mapped memory | `FileMapped::close(self)` consumes the memory, syncs and reports errors; drop does the same. `close_truncated(self)` also commits the logical byte length |
| [Memory#87] Capacity rounding overshoots by a page | `capacity::round_up` rounds to the next multiple without adding a page for exact multiples |
| [Memory#75] Static polymorphism instead of interface inheritance | Generic `RawMem`/`Resizable` traits, with `ErasedMem` for dynamic dispatch |
| [Memory#48] Non-resizable memory implementations | `ArrayMem`, `InlineMem`, `SliceMem`, `VirtualArray` |
| [Memory#22] Convert `IArrayMemory` into `IDirectMemory` | Contiguous backends expose slices and raw pointers |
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
