//! Low-level memory management with pluggable backends.
//!
//! `platform-mem` provides a common [`RawMem`] API for contiguous memory.
//! [`Alloc`], [`Global`], [`System`], [`FileMapped`],
//! [`TempFile`], [`VirtualMem`], [`StableVirtualMem`], [`FixedFile`], [`Growth`] and [`ArrayMem`] (including its aliases)
//! implement the trait and dereference to slices. Mutable borrows of
//! [`RawMem`] and boxed or mutably borrowed `dyn` [`ErasedMem`] also
//! implement [`RawMem`].
//!
//! # Backends
//!
//! | Type | Storage | C# `Platform.Memory` counterpart |
//! |------|---------|----------------------------------|
//! | [`Global<T>`] | Rust global allocator | `HeapResizableDirectMemory` |
//! | [`System<T>`] | System allocator | `HeapResizableDirectMemory` |
//! | [`Alloc<T, A>`] | Any [`Allocator`](allocator_api2::alloc::Allocator) | — |
//! | [`FileMapped<T, M>`] | Memory-mapped file | `FileMappedResizableDirectMemory` |
//! | [`TempFile<T, M>`] | Memory-mapped temporary file | `TemporaryFileMappedResizableDirectMemory` |
//! | [`VirtualMem<T, M>`] | Anonymous virtual memory pages | `VirtualResizableDirectMemory` (Memory#11) |
//! | [`ArrayMem<T, S>`] | Fixed slots: [`InlineMem`], [`SliceMem`], [`VirtualArray`], boxed | `ArrayMemory`, non-resizable memory (Memory#48) |
//! | [`ReadOnlyFile<T>`] | Exact immutable native mapping | `FileMappedResizableDirectMemory (read-only)` |
//! | [`FixedFile<T>`] | Exact writable mapping | `FileMappedFixedDirectMemory` |
//! | [`StableVirtualMem<T>`] | Bounded in-place growth | `VirtualResizableDirectMemory` |
//! | [`DemandPagedMemory`] | Scoped byte access | `DemandPagedMemory` |
//! | [`DynamicMemory`] | Zero-page reclamation and optional raw storage | `DynamicMemory` |
//! | [`FunctionArray`] | Computed indexed values | `FunctionArrayMemory` |
//! | [`Snapshot`] | Owned contiguous copy | `ArrayMemoryAsDirectMemoryAdapterGeneral` |
//! | [`FileArray<T>`] | File accessed with positional reads and writes | `FileArrayMemory` |
//! | [`Segmented<M, F>`] | Many memories, e.g. files on several drives | `DistributedDirectMemory` (Memory#21) |
//! | [`Shared<M>`], [`WeakShared<M>`] | Shared access behind a reader-writer lock and weak handles to it | `SharedMemory` |
//! | `AsyncMem<M>`, `AsyncFileMem<T, M>` | Access through a dedicated I/O thread | `AsyncMemory` (requires the `async` feature) |
//!
//! The pluggable backends take a [`Mapper`] `M` that chooses the mmap
//! library: `map::Memmap2` (the default), `map::MmapRs` or the
//! dependency-free [`map::Native`]; see [`map`].
//!
//! Contiguous backends that can change their reserved capacity implement
//! [`Resizable`] (C# `IResizableDirectMemory`).
//! [`capacity`](Resizable::capacity) is the reserved capacity and
//! [`len`](RawMem::len) is the initialized length.
//!
//! # Access styles
//!
//! - [`RawMem::allocated`] and [`RawMem::allocated_mut`] return initialized
//!   slices, including through type-erased wrappers. Built-in contiguous
//!   backends also support indexing, iteration and slice methods like
//!   `as_ptr()`. Use [`RawMem::raw_view`] for a raw slice pointer and
//!   [`bytemuck::cast_slice`] to view plain data as bytes.
//!   [`Alloc::place`], [`FileMapped::place`] and [`VirtualMem::place`]
//!   expose the backing pointer via [`RawPlace::as_non_null`].
//! - [`FileArray`] uses positional I/O through methods such as
//!   [`FileArray::get`] and [`FileArray::read_slice`].
//! - [`Segmented`] indexes and iterates across separate segments.
//! - [`Shared`] provides lock guards and closures. [`WeakShared::upgrade`]
//!   returns a shared handle while the memory is still alive. [`Flusher`]
//!   can flush a mapped file from another thread.
//! - `AsyncMem` and `AsyncFileMem` use async methods that run work on the
//!   I/O thread on any async runtime.
//!
//! # Building blocks
//!
//! Every backend is assembled from public parts, so a custom backend or a
//! workaround reuses them instead of copying code: [`RawPlace`] (the
//! pointer, length and capacity with their invariants), [`utils`] (filling
//! and truncating slots), [`capacity`] (page size and rounding),
//! [`uninit`] (`MaybeUninit` slice helpers), [`Slots`] (storage of an
//! [`ArrayMem`]), [`Mapper`] and [`View`] (memory maps),
//! [`virtual_mem::map_anonymous`], [`MappedFile`],
//! the positional I/O of [`file_array`] ([`file_array::read_at`],
//! [`file_array::write_at`], [`file_array::read_exact_at`],
//! [`file_array::write_all_at`]),
//! [`impl_slice_access!`] and the remap primitives of [`FileMapped`].
//!
//! # Quick start
//!
//! ```
//! use platform_mem::{Global, RawMem};
//!
//! let mut mem = Global::<u64>::new();
//! mem.grow_filled(3, 42).unwrap();
//! assert_eq!(mem.allocated(), &[42, 42, 42]);
//!
//! mem.grow_from_slice(&[1, 2, 3]).unwrap();
//! assert_eq!(mem.allocated(), &[42, 42, 42, 1, 2, 3]);
//!
//! mem.shrink(2).unwrap();
//! assert_eq!(mem.allocated(), &[42, 42, 42, 1]);
//! ```
//!
//! # Type erasure
//!
//! Use [`ErasedMem`] to work with heterogeneous [`RawMem`] backends via
//! dynamic dispatch.
//!
//! ```
//! use platform_mem::{Global, ErasedMem, RawMem};
//!
//! fn use_any_mem(mem: &mut Box<dyn ErasedMem<Item = u64>>) {
//!     mem.grow_filled(5, 0).unwrap();
//! }
//!
//! let mut mem: Box<dyn ErasedMem<Item = u64>> = Box::new(Global::<u64>::new());
//! use_any_mem(&mut mem);
//! assert_eq!(mem.allocated().len(), 5);
//! ```
//!
//! # Features
//!
//! - **`memmap2`** (default) — the `map::Memmap2` mapper and the default
//!   one.
//! - **`mmap-rs`** — the `map::MmapRs` mapper, the default one without
//!   `memmap2`. With neither, [`map::Native`] maps memory.
//! - **`async`** — enables `AsyncMem` and `AsyncFileMem`, which run a
//!   memory on a dedicated I/O thread (uses only tokio's runtime-independent
//!   channels).
//!
//! # Logging
//!
//! Opening, syncing, closing and remapping files, reallocations, the I/O
//! thread lifetime and recovered failures are reported through the [`log`]
//! crate; enable a logger such as `env_logger` to see them.

// special lint
#![cfg_attr(not(test), forbid(clippy::unwrap_used))]
// rust compiler lints
#![deny(unused_must_use)]
#![warn(missing_docs, missing_debug_implementations)]

mod access;
mod alloc;
pub mod array_mem;
pub mod capacity;
pub mod file_array;
pub mod file_mapped;
pub mod growth;
pub mod indexed;
pub mod map;
pub mod paged;
/// Core trait definitions, error types, and `MaybeUninit` helpers.
pub mod raw_mem;
pub mod raw_place;
pub mod resizable;
pub mod segmented;
pub mod shared;
pub mod utils;
pub mod virtual_mem;

#[cfg(feature = "async")]
pub mod async_mem;

/// Compiles and runs the README examples as doctests.
#[cfg(all(doctest, feature = "async"))]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;

pub use {
    alloc::Alloc,
    array_mem::{ArrayMem, InlineMem, SliceMem, Slots},
    file_array::FileArray,
    file_mapped::{
        FileMapped, FixedFile, Flusher, MappedFile, PeriodicSync, ReadOnlyFile, ViewGuard,
    },
    growth::{Growth, GrowthPolicy, ReservationEvent},
    indexed::{FunctionArray, IndexedMemory, Snapshot},
    map::{DefaultMapper, Mapper, View},
    paged::{DemandPagedMemory, DynamicMemory, StableVirtualMem},
    raw_mem::{CallOnce, ErasedMem, Error, FillFn, RawMem, Result, raw_element, uninit},
    raw_place::RawPlace,
    resizable::Resizable,
    segmented::{SegmentFactory, Segmented},
    shared::{Shared, WeakShared},
    virtual_mem::{VirtualArray, VirtualMem, VirtualSlots},
};

#[cfg(feature = "async")]
pub use async_mem::{AsyncFileMem, AsyncMem};

fn _assertion() {
    fn assert_sync_send<T: Sync + Send>() {}

    assert_sync_send::<FileMapped<()>>();
    assert_sync_send::<FileMapped<(), map::Native>>();
    assert_sync_send::<TempFile<()>>();
    assert_sync_send::<Flusher<map::NativeView>>();
    assert_sync_send::<Alloc<(), allocator_api2::alloc::Global>>();
    assert_sync_send::<Global<()>>();
    assert_sync_send::<System<()>>();
    assert_sync_send::<VirtualMem<()>>();
    assert_sync_send::<VirtualMem<(), map::Native>>();
    assert_sync_send::<VirtualArray<()>>();
    assert_sync_send::<InlineMem<(), 1>>();
    assert_sync_send::<FileArray<()>>();
    assert_sync_send::<Segmented<Global<()>, fn(usize) -> Result<Global<()>>>>();
    assert_sync_send::<Shared<FileMapped<()>>>();
    assert_sync_send::<WeakShared<Global<()>>>();
    #[cfg(feature = "async")]
    assert_sync_send::<AsyncFileMem<(), map::Native>>();
}

/// Defines a newtype memory that forwards [`RawMem`] and [`Resizable`] to
/// the memory it wraps. Each item reads
/// `Name<T, Extra: Bound = Default, ...>(Inner) { inherent items }`, where
/// the inherent items belong to `Name<T>` with the defaults.
macro_rules! delegate_memory {
    ($(
        $(#[$attr:meta])*
        $me:ident<$param:ident $(, $extra:ident: $bound:path = $default:ty)*>($inner:ty) {
            $($body:tt)*
        }
    )*) => {$(
        $(#[$attr])*
        pub struct $me<$param $(, $extra: $bound = $default)*>(
            /// The backend this type delegates to.
            pub $inner,
        );

        impl<$param> $me<$param> {
            $($body)*
        }

        const _: () = {
            use std::{
                mem::MaybeUninit,
                fmt::{self, Formatter},
            };

            impl<$param $(, $extra: $bound)*> RawMem for $me<$param $(, $extra)*> {
                type Item = $param;

                fn allocated(&self) -> &[Self::Item] {
                    self.0.allocated()
                }

                fn allocated_mut(&mut self) -> &mut [Self::Item] {
                    self.0.allocated_mut()
                }

                unsafe fn grow(
                    &mut self,
                    addition: usize,
                    fill: impl FnOnce(usize, (&mut [Self::Item], &mut [MaybeUninit<Self::Item>])),
                ) -> Result<&mut [Self::Item]> { unsafe {
                    self.0.grow(addition, fill)
                }}

                unsafe fn grow_zeroed(&mut self, addition: usize) -> Result<&mut [Self::Item]> {
                    unsafe { self.0.grow_zeroed(addition) }
                }

                fn shrink(&mut self, count: usize) -> Result<()> {
                    self.0.shrink(count)
                }

                fn size_hint(&self) -> Option<usize> {
                    self.0.size_hint()
                }
            }

            impl<$param $(, $extra: $bound)*> Resizable for $me<$param $(, $extra)*> {
                fn capacity(&self) -> usize {
                    self.0.capacity()
                }

                fn set_capacity(&mut self, capacity: usize) -> Result<()> {
                    self.0.set_capacity(capacity)
                }
            }

            impl<$param $(, $extra: $bound)*> fmt::Debug for $me<$param $(, $extra)*> {
                fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
                    f.debug_tuple(stringify!($me)).field(&self.0).finish()
                }
            }

        };
    )*};
}

use allocator_api2::alloc::Global as GlobalAlloc;
use std::{alloc::System as SystemAlloc, fs::File, io, path::Path};

delegate_memory! {
    /// Memory backed by the Rust global allocator.
    ///
    /// This is the most common backend for in-memory storage.
    ///
    /// ```
    /// use platform_mem::{Global, RawMem};
    ///
    /// let mut mem = Global::<u64>::new();
    /// mem.grow_filled(10, 0).unwrap();
    /// assert_eq!(mem.allocated().len(), 10);
    /// ```
    #[doc(alias = "GlobalAlloc")]
    Global<T>(Alloc<T, GlobalAlloc>) {
        /// Creates a new empty `Global` memory.
        pub const fn new() -> Self {
            Self(Alloc::new(GlobalAlloc))
        }
    }

    /// Memory backed by the system allocator.
    #[doc(alias = "SystemAlloc")]
    System<T>(Alloc<T, SystemAlloc>) {
        /// Creates a new empty `System` memory.
        pub const fn new() -> Self {
            Self(Alloc::new(SystemAlloc))
        }
    }

    /// Temporary file-backed memory-mapped storage.
    ///
    /// Data is stored in an anonymous temporary file that is automatically
    /// cleaned up when the `TempFile` is dropped. `M` chooses the
    /// [`Mapper`] backend.
    TempFile<T, M: Mapper = DefaultMapper>(FileMapped<T, M>) {
        /// Creates a new temporary file-backed memory.
        pub fn new() -> io::Result<Self> {
            Self::with_mapper()
        }

        /// Creates a new temporary file-backed memory in the specified directory.
        pub fn new_in<P: AsRef<Path>>(path: P) -> io::Result<Self> {
            Self::with_mapper_in(path)
        }
    }
}

impl<T, M: Mapper> TempFile<T, M> {
    /// Creates a new temporary file-backed memory mapped by `M`.
    pub fn with_mapper() -> io::Result<Self> {
        Self::from_temp(tempfile::tempfile())
    }

    /// Creates a new temporary file-backed memory mapped by `M` in the
    /// specified directory.
    pub fn with_mapper_in<P: AsRef<Path>>(path: P) -> io::Result<Self> {
        Self::from_temp(tempfile::tempfile_in(path))
    }

    /// Wraps an already created temporary file.
    pub fn from_temp(file: io::Result<File>) -> io::Result<Self> {
        file.and_then(FileMapped::with_mapper).map(Self)
    }

    /// See [`FileMapped::sync`].
    pub fn sync(&self) -> io::Result<()> {
        self.0.sync()
    }

    /// See [`FileMapped::flush`].
    pub fn flush(&self) -> io::Result<()> {
        self.0.flush()
    }

    /// See [`FileMapped::flush_async`].
    pub fn flush_async(&self) -> io::Result<()> {
        self.0.flush_async()
    }

    /// See [`FileMapped::flush_range`].
    pub fn flush_range<R: std::ops::RangeBounds<usize>>(&self, range: R) -> io::Result<()> {
        self.0.flush_range(range)
    }

    /// See [`FileMapped::flusher`].
    pub fn flusher(&self) -> Flusher<M::View> {
        self.0.flusher()
    }

    /// The memory-mapped file behind the temporary file, for the rest of the
    /// [`FileMapped`] API.
    pub const fn as_file_mapped(&self) -> &FileMapped<T, M> {
        &self.0
    }

    /// The memory-mapped file behind the temporary file, for writing.
    pub const fn as_file_mapped_mut(&mut self) -> &mut FileMapped<T, M> {
        &mut self.0
    }

    /// The memory-mapped file behind the temporary file.
    pub fn into_file_mapped(self) -> FileMapped<T, M> {
        self.0
    }

    /// See [`FileMapped::close`].
    pub fn close(self) -> io::Result<()> {
        self.0.close()
    }
}

impl<T> Default for Global<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Default for System<T> {
    fn default() -> Self {
        Self::new()
    }
}

fn _is_raw_mem() {
    fn check<T: RawMem>() {}

    check::<Box<dyn ErasedMem<Item = ()>>>();
    check::<Box<dyn ErasedMem<Item = ()> + Sync>>();
    check::<Box<dyn ErasedMem<Item = ()> + Sync + Send>>();

    fn elie() -> Box<Global<()>> {
        todo!()
    }

    let _: Box<dyn ErasedMem<Item = ()>> = elie();
    let _: Box<dyn ErasedMem<Item = ()> + Sync> = elie();
    let _: Box<dyn ErasedMem<Item = ()> + Sync + Send> = elie();
}
