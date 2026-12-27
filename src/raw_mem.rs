use std::{
    alloc::Layout,
    mem::MaybeUninit,
    ops::{Range, RangeBounds},
    ptr::NonNull,
};

/// Errors that can occur during memory operations.
#[derive(thiserror::Error, Debug)]
#[non_exhaustive]
pub enum Error {
    /// Error due to the computed capacity exceeding the maximum
    /// (usually `isize::MAX` bytes).
    ///
    /// ## Examples
    ///
    /// grow more than `isize::MAX` bytes:
    ///
    /// ```
    /// # use allocator_api2::alloc::Global;
    /// # use platform_mem::{Error, Alloc, RawMem};
    /// let mut mem = Alloc::new(Global);
    /// assert!(matches!(mem.grow_filled(usize::MAX, 0u64), Err(Error::CapacityOverflow)));
    /// ```
    #[error("exceeding the capacity maximum")]
    CapacityOverflow,

    /// Cannot grow because the requested size exceeds available capacity.
    #[error("can't grow {to_grow} elements, only available {available}")]
    OverGrow {
        /// Number of elements requested.
        to_grow: usize,
        /// Number of elements available.
        available: usize,
    },

    /// A requested read is outside the initialized elements.
    #[error("index {index} is out of bounds for length {len}")]
    OutOfBounds {
        /// First out-of-bounds index encountered by the read.
        index: usize,
        /// Number of initialized elements.
        len: usize,
    },

    /// The requested capacity cannot hold the initialized elements, which
    /// must be removed first, for example with [`RawMem::truncate`].
    #[error("can't set the capacity to {requested} elements, {used} are used")]
    CapacityBelowUsed {
        /// Requested capacity, in elements.
        requested: usize,
        /// Number of initialized elements.
        used: usize,
    },

    /// The memory allocator returned an error
    #[error("memory allocation of {layout:?} failed")]
    AllocError {
        /// The layout of allocation request that failed
        layout: Layout,

        #[doc(hidden)]
        non_exhaustive: (),
    },

    /// An indexed view or snapshot forbids writes.
    #[error("read-only memory")]
    ReadOnly,

    /// An I/O or system-level error.
    #[error(transparent)]
    System(#[from] std::io::Error),
}

/// Alias for `Result<T, Error>`.
pub type Result<T> = std::result::Result<T, Error>;

/// Returns the raw address of an element when `index` is within the slice.
///
/// This checks the length in the pointer metadata without forming a reference.
/// It does not check that the view still points to live, initialized storage.
/// Before dereferencing the result or forming a reference, the caller must
/// ensure that the allocation is still live and uphold Rust's aliasing rules.
pub fn raw_element<T>(view: NonNull<[T]>, index: usize) -> Option<NonNull<T>> {
    if index >= view.len() {
        return None;
    }
    NonNull::new(view.cast::<T>().as_ptr().wrapping_add(index))
}

/// Unified trait for growable, shrinkable memory regions.
///
/// Implementors manage a contiguous region of initialized `Item` elements.
/// The region can be extended with [`grow`](Self::grow) variants and shortened
/// with [`shrink`](Self::shrink).
pub trait RawMem {
    /// The element type stored in this memory.
    type Item;

    /// Returns a shared slice of all currently initialized elements.
    fn allocated(&self) -> &[Self::Item];
    /// Returns a mutable slice of all currently initialized elements.
    fn allocated_mut(&mut self) -> &mut [Self::Item];

    /// Returns a raw view of the currently initialized elements.
    ///
    /// Use [`raw_element`] to get a checked element address. Moving or dropping
    /// the backend, resizing it, or taking another borrow may invalidate the
    /// view or its length. Reacquire it after a resize attempt, including one
    /// that returns an error. The caller must uphold the lifetime and aliasing
    /// rules when using the view to form references.
    fn raw_view(&mut self) -> NonNull<[Self::Item]> {
        NonNull::from(self.allocated_mut())
    }

    /// Low-level growth: extends the memory by `cap` elements and returns
    /// the added region.
    ///
    /// The `fill` closure receives `(inited, (initialized_slice, uninitialized_slice))`
    /// where `inited` is the length of the already-initialized prefix of
    /// `uninitialized_slice`, for example stored elements adopted by a
    /// [`preserving`](crate::FileMapped::preserving) `FileMapped`. The backend
    /// guarantees that they are valid.
    /// Initializers can preserve that prefix and initialize only the remaining tail.
    ///
    /// # Safety
    /// Caller must guarantee that `fill` fully initializes the portion after `inited`.
    ///
    /// ### Incorrect usage
    /// ```no_run
    /// # use allocator_api2::alloc::Global;
    /// # use std::mem::MaybeUninit;
    /// # use platform_mem::Result;
    /// use platform_mem::{Alloc, RawMem};
    ///
    /// let mut alloc = Alloc::new(Global);
    /// unsafe {
    ///     alloc.grow(10, |_init, (_, _uninit): (_, &mut [MaybeUninit<u64>])| {
    ///         // `RawMem` relies on the fact that we initialize memory
    ///         // even if they are primitives
    ///     })?;
    /// }
    /// # Result::Ok(())
    /// ```
    unsafe fn grow(
        &mut self,
        cap: usize,
        fill: impl FnOnce(usize, (&mut [Self::Item], &mut [MaybeUninit<Self::Item>])),
    ) -> Result<&mut [Self::Item]>;

    /// Removes the last `count` elements, dropping them.
    ///
    /// # Panics
    /// Panics if `count` is larger than [`len`](Self::len).
    fn shrink(&mut self, count: usize) -> Result<()>;

    /// Returns an optional hint about the total capacity, if known.
    fn size_hint(&self) -> Option<usize> {
        None
    }

    /// Number of initialized elements.
    fn len(&self) -> usize {
        self.allocated().len()
    }

    /// Whether there are no initialized elements.
    fn is_empty(&self) -> bool {
        self.allocated().is_empty()
    }

    /// Drops the elements after the first `len`, like `Vec::truncate`.
    /// Does nothing if there are not more than `len` elements.
    fn truncate(&mut self, len: usize) -> Result<()> {
        let current = self.len();
        if len < current { self.shrink(current - len) } else { Ok(()) }
    }

    /// Drops every element.
    fn clear(&mut self) -> Result<()> {
        self.shrink(self.len())
    }

    /// Grows with clones of `value` or truncates to exactly `len` elements,
    /// like `Vec::resize`, and returns all initialized elements. When growing,
    /// elements already initialized by the backend are preserved.
    ///
    /// ```
    /// use platform_mem::{Global, RawMem};
    ///
    /// let mut mem = Global::new();
    /// assert_eq!(mem.resize(3, 7)?, [7, 7, 7]);
    /// assert_eq!(mem.resize(1, 0)?, [7]);
    /// # Ok::<_, platform_mem::Error>(())
    /// ```
    fn resize(&mut self, len: usize, value: Self::Item) -> Result<&mut [Self::Item]>
    where
        Self::Item: Clone,
    {
        let current = self.len();
        if len > current {
            self.grow_filled(len - current, value)?;
        } else {
            self.truncate(len)?;
        }
        Ok(self.allocated_mut())
    }

    /// Grows with values returned by `f` or truncates to exactly `len`
    /// elements, like `Vec::resize_with`, and returns all of them.
    fn resize_with(
        &mut self,
        len: usize,
        f: impl FnMut() -> Self::Item,
    ) -> Result<&mut [Self::Item]> {
        let current = self.len();
        if len > current {
            self.grow_with(len - current, f)?;
        } else {
            self.truncate(len)?;
        }
        Ok(self.allocated_mut())
    }

    /// Resizes to exactly `len` elements and returns all initialized elements.
    /// Growth preserves the backend's initialized prefix and zero-initializes
    /// the remaining new elements through [`grow_zeroed`](Self::grow_zeroed).
    ///
    /// ```
    /// use platform_mem::{Global, RawMem};
    ///
    /// let mut mem = Global::<u32>::new();
    /// mem.resize(2, 7)?;
    /// assert_eq!(mem.resize_zeroable(4)?, [7, 7, 0, 0]);
    /// # Ok::<_, platform_mem::Error>(())
    /// ```
    fn resize_zeroable(&mut self, len: usize) -> Result<&mut [Self::Item]>
    where
        Self::Item: bytemuck::Zeroable,
    {
        // SAFETY: `Zeroable` guarantees that all-zero bytes form a valid item.
        unsafe { self.resize_zeroed(len) }
    }

    /// Resizes to exactly `len` elements and returns all initialized elements.
    /// Growth uses the backend's [`grow_zeroed`](Self::grow_zeroed) implementation.
    ///
    /// # Safety
    /// All-zero bytes must form a valid [`Item`](Self::Item).
    unsafe fn resize_zeroed(&mut self, len: usize) -> Result<&mut [Self::Item]> {
        let current = self.len();
        if len > current {
            // SAFETY: the caller guarantees that all-zero bytes form a valid item.
            unsafe { self.grow_zeroed(len - current)? };
        } else {
            self.truncate(len)?;
        }
        Ok(self.allocated_mut())
    }

    /// Safe [`grow_zeroed`](Self::grow_zeroed) for types that are valid when
    /// zeroed, such as integers, floats and arrays or `#[repr(C)]` structures
    /// of them.
    ///
    /// [`bytemuck::Zeroable`] describes the validity of zero bytes for newly
    /// initialized elements. Reading arbitrary persisted bytes as items needs
    /// [`bytemuck::AnyBitPattern`], as used by [`FileMapped::open`](crate::FileMapped::open).
    /// To initialize with `Default::default()`, pass it to [`grow_filled`](Self::grow_filled).
    ///
    /// ```
    /// use platform_mem::{Global, RawMem};
    ///
    /// let mut mem = Global::<[u16; 2]>::new();
    /// assert_eq!(mem.grow_zeroable(2)?, [[0, 0]; 2]);
    /// # Ok::<_, platform_mem::Error>(())
    /// ```
    fn grow_zeroable(&mut self, count: usize) -> Result<&mut [Self::Item]>
    where
        Self::Item: bytemuck::Zeroable,
    {
        // SAFETY: `Zeroable` types are valid when zeroed.
        unsafe { self.grow_zeroed(count) }
    }

    /// [`grow`](Self::grow) for memory that already holds initialized elements.
    ///
    /// # Safety
    /// Every element in the added region must already contain a valid
    /// [`Item`](Self::Item). For arbitrary initialized bytes, this requires
    /// an item type that accepts every bit pattern.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use platform_mem::Result;
    /// use platform_mem::{FileMapped, RawMem};
    ///
    /// let mut file = FileMapped::from_path("data.bin")?;
    /// // SAFETY: file-backed bytes are initialized and every bit pattern is a valid usize.
    /// let _: &mut [usize] = unsafe { file.grow_assumed(10)? };
    /// # Result::Ok(())
    /// ```
    unsafe fn grow_assumed(&mut self, cap: usize) -> Result<&mut [Self::Item]> {
        // The caller guarantees validity, including bytes the backend has not
        // counted as initialized (such as fresh zero-filled file padding).
        unsafe { self.grow(cap, |_, _| {}) }
    }

    /// Grows by `cap` elements and returns the added region. Elements already
    /// initialized by the backend are preserved. The default implementation
    /// writes zeros to the remaining tail. Backends can skip writes to bytes
    /// they know are already zero, and wrappers can forward to that implementation.
    ///
    /// # Safety
    /// [`Item`](Self::Item) must satisfy the [initialization invariant][inv] for
    /// [`core::mem::zeroed`].
    ///
    ///  [inv]: MaybeUninit#initialization-invariant
    ///
    /// # Examples
    /// Correct usage of this function: initializing an integral-like types with zeroes:
    /// ```
    /// # use platform_mem::Error;
    /// use platform_mem::{Global, RawMem};
    ///
    /// let mut alloc = Global::new();
    /// let zeroes: &mut [(u8, u16)] = unsafe {
    ///     alloc.grow_zeroed(10)?
    /// };
    ///
    /// assert_eq!(zeroes, [(0, 0); 10]);
    /// # Ok::<_, Error>(())
    /// ```
    ///
    /// Incorrect usage of this function: initializing a reference with zero:
    /// ```no_run
    /// # use platform_mem::Error;
    /// use platform_mem::{Global, RawMem};
    ///
    /// let mut alloc = Global::new();
    /// let zeroes: &mut [&'static str] = unsafe {
    ///     alloc.grow_zeroed(10)? // Undefined behavior!
    /// };
    ///
    /// # Ok::<_, Error>(())
    /// ```
    ///
    unsafe fn grow_zeroed(&mut self, cap: usize) -> Result<&mut [Self::Item]> {
        unsafe {
            self.grow(cap, |inited, (_, uninit)| {
                let uninit = &mut uninit[inited..];
                uninit.as_mut_ptr().write_bytes(0u8, uninit.len());
            })
        }
    }

    /// Same as [`grow_zeroed`](Self::grow_zeroed), which also preserves
    /// initialized elements.
    ///
    /// # Safety
    /// [`Item`](Self::Item) must satisfy the [initialization invariant](MaybeUninit#initialization-invariant) for zeroed memory.
    #[deprecated(since = "0.5.0", note = "use `grow_zeroed`, which is identical")]
    unsafe fn grow_zeroed_exact(&mut self, cap: usize) -> Result<&mut [Self::Item]> {
        unsafe { self.grow_zeroed(cap) }
    }

    /// Grows by `addition` elements, calling `f` only for uninitialized elements.
    /// Elements already initialized by the backend are preserved.
    fn grow_with(
        &mut self,
        addition: usize,
        f: impl FnMut() -> Self::Item,
    ) -> Result<&mut [Self::Item]> {
        unsafe {
            self.grow(addition, |inited, (_, uninit)| {
                uninit::fill_with(&mut uninit[inited..], f);
            })
        }
    }

    /// Same as [`grow_with`](Self::grow_with), which also preserves
    /// initialized elements.
    ///
    /// # Safety
    /// Always safe; kept `unsafe` for compatibility.
    #[deprecated(since = "0.5.0", note = "use `grow_with`, which is identical and safe")]
    unsafe fn grow_with_exact(
        &mut self,
        addition: usize,
        f: impl FnMut() -> Self::Item,
    ) -> Result<&mut [Self::Item]> {
        self.grow_with(addition, f)
    }

    /// Grows by `cap` elements, initializing the uninitialized tail from `value`.
    /// Elements already initialized by the backend are preserved.
    fn grow_filled(&mut self, cap: usize, value: Self::Item) -> Result<&mut [Self::Item]>
    where
        Self::Item: Clone,
    {
        unsafe {
            self.grow(cap, |inited, (_, uninit)| {
                uninit::fill(&mut uninit[inited..], value);
            })
        }
    }

    /// Same as [`grow_filled`](Self::grow_filled), which also preserves
    /// initialized elements.
    ///
    /// # Safety
    /// Always safe; kept `unsafe` for compatibility.
    #[deprecated(since = "0.5.0", note = "use `grow_filled`, which is identical and safe")]
    unsafe fn grow_filled_exact(
        &mut self,
        cap: usize,
        value: Self::Item,
    ) -> Result<&mut [Self::Item]>
    where
        Self::Item: Clone,
    {
        self.grow_filled(cap, value)
    }

    /// Grows by cloning a sub-range of the currently allocated data.
    fn grow_within<R: RangeBounds<usize>>(&mut self, range: R) -> Result<&mut [Self::Item]>
    where
        Self::Item: Clone,
    {
        let Range { start, end } = crate::utils::range(range, self.allocated().len());
        unsafe {
            self.grow(end - start, |_, (within, uninit)| {
                uninit::write_clone_of_slice(uninit, &within[start..end]);
            })
        }
    }

    /// Grows by cloning all elements from `src`.
    fn grow_from_slice(&mut self, src: &[Self::Item]) -> Result<&mut [Self::Item]>
    where
        Self::Item: Clone,
    {
        unsafe {
            self.grow(src.len(), |_, (_, uninit)| {
                uninit::write_clone_of_slice(uninit, src);
            })
        }
    }
}

/// A callable trait for fill functions, usable as a trait object.
/// This is a stable alternative to implementing `FnMut` manually.
pub trait FillFn<T> {
    /// Invoke the fill function with the given initialized count and memory slices.
    fn call(&mut self, inited: usize, slices: (&mut [T], &mut [MaybeUninit<T>]));
}

/// Implements `FillFn` for any `FnMut` closure.
impl<T, F> FillFn<T> for F
where
    F: FnMut(usize, (&mut [T], &mut [MaybeUninit<T>])),
{
    fn call(&mut self, inited: usize, slices: (&mut [T], &mut [MaybeUninit<T>])) {
        self(inited, slices)
    }
}

/// A wrapper that allows calling a `FnOnce` through the `FillFn` interface.
/// Used to pass `FnOnce` closures to erased trait objects that expect `FillFn`.
#[derive(Debug)]
pub struct CallOnce<F> {
    inner: Option<F>,
}

impl<F> CallOnce<F> {
    /// Wraps `f` so it can be called once through [`FillFn`].
    pub const fn new(f: F) -> Self {
        Self { inner: Some(f) }
    }
}

impl<T, F> FillFn<T> for CallOnce<F>
where
    F: FnOnce(usize, (&mut [T], &mut [MaybeUninit<T>])),
{
    fn call(&mut self, inited: usize, slices: (&mut [T], &mut [MaybeUninit<T>])) {
        let f = self.inner.take().expect("CallOnce::call called more than once");
        f(inited, slices);
    }
}

/// # Safety
/// Implementors must uphold the same memory-safety invariants as [`RawMem`].
pub unsafe trait ErasedMem {
    /// The element type.
    type Item;

    /// Returns a shared slice of initialized elements (type-erased).
    fn erased_allocated(&self) -> &[Self::Item];
    /// Returns a mutable slice of initialized elements (type-erased).
    fn erased_allocated_mut(&mut self) -> &mut [Self::Item];

    /// # Safety
    /// The caller must guarantee that `fill` fully initializes the uninitialized portion.
    unsafe fn erased_grow(
        &mut self,
        cap: usize,
        fill: &mut dyn FillFn<Self::Item>,
    ) -> Result<&mut [Self::Item]>;

    /// Grows by `cap` zeroed elements (type-erased); see
    /// [`RawMem::grow_zeroed`].
    ///
    /// # Safety
    /// See [`RawMem::grow_zeroed`].
    unsafe fn erased_grow_zeroed(&mut self, cap: usize) -> Result<&mut [Self::Item]>;

    /// Removes the last `count` elements (type-erased).
    fn erased_shrink(&mut self, count: usize) -> Result<()>;

    /// Returns an optional capacity hint (type-erased).
    fn erased_size_hint(&self) -> Option<usize> {
        None
    }
}

macro_rules! impl_erased {
    ($ty:ty => $($imp:tt)+) => {
        impl $($imp)+ {
            type Item = $ty;

            fn allocated(&self) -> &[Self::Item] {
                (**self).erased_allocated()
            }

            fn allocated_mut(&mut self) -> &mut [Self::Item] {
                (**self).erased_allocated_mut()
            }

            unsafe fn grow(
                &mut self,
                cap: usize,
                fill: impl FnOnce(usize, (&mut [Self::Item], &mut [MaybeUninit<Self::Item>])),
            ) -> Result<&mut [Self::Item]> { unsafe {
                (**self).erased_grow(cap, &mut CallOnce::new(fill))
            }}

            unsafe fn grow_zeroed(&mut self, cap: usize) -> Result<&mut [Self::Item]> {
                unsafe { (**self).erased_grow_zeroed(cap) }
            }

            fn shrink(&mut self, count: usize) -> Result<()> {
                (**self).erased_shrink(count)
            }

            fn size_hint(&self) -> Option<usize> {
                (**self).erased_size_hint()
            }
        }
    };
}

impl_erased!(All::Item => <'a, All: ?Sized + RawMem> RawMem for &'a mut All);

impl_erased!(I => <'a, I> RawMem for Box<dyn ErasedMem<Item = I> + 'a>);
impl_erased!(I => <'a, I> RawMem for Box<dyn ErasedMem<Item = I> + Send + 'a>);
impl_erased!(I => <'a, I> RawMem for Box<dyn ErasedMem<Item = I> + Sync + 'a>);
impl_erased!(I => <'a, I> RawMem for Box<dyn ErasedMem<Item = I> + Sync + Send + 'a>);

impl_erased!(I => <'a, I> RawMem for &mut (dyn ErasedMem<Item = I> + 'a));
impl_erased!(I => <'a, I> RawMem for &mut (dyn ErasedMem<Item = I> + Send + 'a));
impl_erased!(I => <'a, I> RawMem for &mut (dyn ErasedMem<Item = I> + Sync + 'a));
impl_erased!(I => <'a, I> RawMem for &mut (dyn ErasedMem<Item = I> + Sync + Send + 'a));

unsafe impl<All: RawMem + ?Sized> ErasedMem for All {
    type Item = All::Item;

    fn erased_allocated(&self) -> &[Self::Item] {
        self.allocated()
    }

    fn erased_allocated_mut(&mut self) -> &mut [Self::Item] {
        self.allocated_mut()
    }

    unsafe fn erased_grow(
        &mut self,
        cap: usize,
        fill: &mut dyn FillFn<Self::Item>,
    ) -> Result<&mut [Self::Item]> {
        unsafe { self.grow(cap, |inited, slices| fill.call(inited, slices)) }
    }

    unsafe fn erased_grow_zeroed(&mut self, cap: usize) -> Result<&mut [Self::Item]> {
        unsafe { self.grow_zeroed(cap) }
    }

    fn erased_shrink(&mut self, count: usize) -> Result<()> {
        self.shrink(count)
    }

    fn erased_size_hint(&self) -> Option<usize> {
        self.size_hint()
    }
}

/// Utilities for initializing `MaybeUninit` slices.
///
/// These are stable alternatives to nightly-only `MaybeUninit` slice methods.
pub mod uninit {
    use std::{mem, mem::MaybeUninit, ptr, slice};

    /// Stable alternative to `MaybeUninit::slice_assume_init_mut`.
    ///
    /// # Safety
    /// All elements of `s` must be initialized.
    #[inline]
    pub unsafe fn assume_init_mut<T>(s: &mut [MaybeUninit<T>]) -> &mut [T] {
        // SAFETY: The caller guarantees all elements are initialized.
        // MaybeUninit<T> has the same layout as T.
        unsafe { slice::from_raw_parts_mut(s.as_mut_ptr().cast::<T>(), s.len()) }
    }

    /// Stable alternative to `MaybeUninit::write_slice_cloned` / `write_clone_of_slice`.
    ///
    /// # Panics
    /// Panics if `uninit.len() != src.len()`.
    pub fn write_clone_of_slice<T: Clone>(uninit: &mut [MaybeUninit<T>], src: &[T]) {
        assert_eq!(uninit.len(), src.len(), "slice lengths must match");

        for (dst, val) in uninit.iter_mut().zip(src.iter()) {
            dst.write(val.clone());
        }
    }

    /// Initializes all elements of `uninit` by cloning `val`. Panic-safe.
    pub fn fill<T: Clone>(uninit: &mut [MaybeUninit<T>], val: T) {
        let mut guard = Guard { slice: uninit, init: 0 };

        if let Some((last, elems)) = guard.slice.split_last_mut() {
            for el in elems.iter_mut() {
                el.write(val.clone());
                guard.init += 1;
            }
            last.write(val);
            guard.init += 1;
        }

        mem::forget(guard);
    }

    /// Initializes all elements of `uninit` using the closure `fill`. Panic-safe.
    pub fn fill_with<T>(uninit: &mut [MaybeUninit<T>], mut fill: impl FnMut() -> T) {
        let mut guard = Guard { slice: uninit, init: 0 };

        for el in guard.slice.iter_mut() {
            el.write(fill());
            guard.init += 1;
        }

        mem::forget(guard);
    }

    struct Guard<'a, T> {
        slice: &'a mut [MaybeUninit<T>],
        init: usize,
    }

    impl<T> Drop for Guard<'_, T> {
        fn drop(&mut self) {
            debug_assert!(self.init <= self.slice.len());
            // SAFETY: this raw slice will contain only initialized objects
            // that's why, it is allowed to drop it.
            unsafe {
                let inited_slice = self.slice.get_unchecked_mut(..self.init);
                ptr::drop_in_place(assume_init_mut(inited_slice));
            }
        }
    }
}
