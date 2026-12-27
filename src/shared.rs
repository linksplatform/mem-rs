//! Memory shared between threads behind a reader-writer lock.
//!
//! A [`RawMem`] hands out plain slices, so it is `Send` and `Sync` whenever
//! its elements and backend are, but it needs `&mut` to grow or write.
//! [`Shared`] clones cheaply and gives every thread access: many readers or
//! one writer at a time, like `Arc<RwLock<M>>`, with a lock that keeps
//! working after a panicking holder, because every [`RawMem`] keeps a
//! consistent length when an operation panics.
//!
//! ```
//! use platform_mem::{Global, RawMem, Shared};
//! use std::thread;
//!
//! let mem = Shared::new(Global::<u64>::new());
//! let writers: Vec<_> = (0..4)
//!     .map(|i| {
//!         let mem = mem.clone();
//!         thread::spawn(move || mem.grow_filled(10, i))
//!     })
//!     .collect();
//! for writer in writers {
//!     writer.join().unwrap()?;
//! }
//! assert_eq!(mem.len(), 40);
//! assert_eq!(mem.read().iter().sum::<u64>(), 10 * (0 + 1 + 2 + 3));
//! # Ok::<_, platform_mem::Error>(())
//! ```
//!
//! For async code without blocking, see `AsyncMem` (the `async` feature).

use {
    crate::{Error, RawMem, Resizable, Result},
    std::{
        fmt,
        sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard, TryLockError, Weak},
    },
};

/// Memory `M` shared between threads; cloning shares the same memory.
///
/// See the [module documentation](self).
#[doc(alias = "SyncMem")]
#[doc(alias = "ThreadSafeMem")]
pub struct Shared<M> {
    mem: Arc<RwLock<M>>,
}

impl<M> Shared<M> {
    /// Shares `mem`.
    pub fn new(mem: M) -> Self {
        Self { mem: Arc::new(RwLock::new(mem)) }
    }

    /// Locks the memory for reading, waiting for a writer to finish.
    pub fn read(&self) -> RwLockReadGuard<'_, M> {
        self.mem.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Locks the memory for writing, waiting for every other holder.
    pub fn write(&self) -> RwLockWriteGuard<'_, M> {
        self.mem.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Locks the memory for reading, or returns `None` while it is written.
    pub fn try_read(&self) -> Option<RwLockReadGuard<'_, M>> {
        match self.mem.try_read() {
            Ok(guard) => Some(guard),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    /// Locks the memory for writing, or returns `None` while it is locked.
    pub fn try_write(&self) -> Option<RwLockWriteGuard<'_, M>> {
        match self.mem.try_write() {
            Ok(guard) => Some(guard),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    /// Runs `f` with the memory locked for reading.
    pub fn with<R>(&self, f: impl FnOnce(&M) -> R) -> R {
        f(&self.read())
    }

    /// Runs `f` with the memory locked for writing.
    pub fn with_mut<R>(&self, f: impl FnOnce(&mut M) -> R) -> R {
        f(&mut self.write())
    }

    /// The memory, if this is its last handle; otherwise the handle back.
    pub fn into_inner(self) -> std::result::Result<M, Self> {
        Arc::try_unwrap(self.mem)
            .map(|lock| lock.into_inner().unwrap_or_else(PoisonError::into_inner))
            .map_err(|mem| Self { mem })
    }

    /// The number of handles to this memory.
    pub fn handles(&self) -> usize {
        Arc::strong_count(&self.mem)
    }

    /// A handle that does not keep the memory alive.
    pub fn downgrade(&self) -> WeakShared<M> {
        WeakShared { mem: Arc::downgrade(&self.mem) }
    }
}

impl<M: RawMem> Shared<M> {
    /// The number of initialized elements.
    pub fn len(&self) -> usize {
        self.read().len()
    }

    /// Whether there are no initialized elements.
    pub fn is_empty(&self) -> bool {
        self.read().is_empty()
    }

    /// A copy of the element at `index`, or `None` if it is out of bounds.
    pub fn get(&self, index: usize) -> Option<M::Item>
    where
        M::Item: Clone,
    {
        self.read().allocated().get(index).cloned()
    }

    /// Replaces the element at `index` and returns the old one, or gives
    /// `value` back if `index` is out of bounds.
    pub fn set(&self, index: usize, value: M::Item) -> std::result::Result<M::Item, M::Item> {
        match self.write().allocated_mut().get_mut(index) {
            Some(slot) => Ok(std::mem::replace(slot, value)),
            None => Err(value),
        }
    }

    /// Copies of `count` elements starting at `offset`.
    ///
    /// # Errors
    /// [`OutOfBounds`](Error::OutOfBounds) if the range is out of bounds.
    pub fn read_slice(&self, offset: usize, count: usize) -> Result<Vec<M::Item>>
    where
        M::Item: Clone,
    {
        self.with(|mem| {
            let all = mem.allocated();
            let len = all.len();
            offset
                .checked_add(count)
                .and_then(|end| all.get(offset..end))
                .map(<[_]>::to_vec)
                .ok_or_else(|| Error::OutOfBounds { index: offset.max(len), len })
        })
    }

    /// Overwrites the elements starting at `offset` with clones of `values`.
    ///
    /// # Errors
    /// [`OverGrow`](Error::OverGrow) if the range is out of bounds.
    pub fn write_slice(&self, offset: usize, values: &[M::Item]) -> Result<()>
    where
        M::Item: Clone,
    {
        self.with_mut(|mem| {
            let all = mem.allocated_mut();
            let available = all.len().saturating_sub(offset);
            offset
                .checked_add(values.len())
                .and_then(|end| all.get_mut(offset..end))
                .map(|slots| slots.clone_from_slice(values))
                .ok_or(Error::OverGrow { to_grow: values.len(), available })
        })
    }

    /// See [`RawMem::grow_filled`]; returns the new length.
    ///
    /// # Errors
    /// The errors of [`RawMem::grow_filled`].
    pub fn grow_filled(&self, count: usize, value: M::Item) -> Result<usize>
    where
        M::Item: Clone,
    {
        let mut mem = self.write();
        mem.grow_filled(count, value)?;
        Ok(mem.len())
    }

    /// See [`RawMem::grow_from_slice`]; returns the new length.
    ///
    /// # Errors
    /// The errors of [`RawMem::grow_from_slice`].
    pub fn grow_from_slice(&self, values: &[M::Item]) -> Result<usize>
    where
        M::Item: Clone,
    {
        let mut mem = self.write();
        mem.grow_from_slice(values)?;
        Ok(mem.len())
    }

    /// Resizes the initialized slice under one write lock.
    pub fn resize(&self, len: usize, value: M::Item) -> Result<()>
    where
        M::Item: Clone,
    {
        self.write().resize(len, value).map(drop)
    }

    /// See [`RawMem::shrink`].
    ///
    /// # Errors
    /// The errors of [`RawMem::shrink`].
    ///
    /// # Panics
    /// Panics if `count` is larger than [`len`](Self::len); the lock stays
    /// usable.
    pub fn shrink(&self, count: usize) -> Result<()> {
        self.write().shrink(count)
    }
}

impl<M: Resizable> Shared<M> {
    /// Current capacity under the read lock.
    pub fn capacity(&self) -> usize {
        self.read().capacity()
    }
    /// Reserves space for additional elements without changing length.
    pub fn reserve(&self, additional: usize) -> Result<()> {
        self.write().reserve(additional)
    }
    /// Reserves without the backend's ordinary growth factor.
    pub fn reserve_exact(&self, additional: usize) -> Result<()> {
        self.write().reserve_exact(additional)
    }
    /// Requests a specific capacity under the write lock.
    pub fn set_capacity(&self, capacity: usize) -> Result<()> {
        self.write().set_capacity(capacity)
    }
    /// Releases spare capacity under the write lock.
    pub fn shrink_to_fit(&self) -> Result<()> {
        self.write().shrink_to_fit()
    }
}

impl<M> Clone for Shared<M> {
    fn clone(&self) -> Self {
        Self { mem: Arc::clone(&self.mem) }
    }
}

impl<M: Default> Default for Shared<M> {
    fn default() -> Self {
        Self::new(M::default())
    }
}

impl<M> From<M> for Shared<M> {
    fn from(mem: M) -> Self {
        Self::new(mem)
    }
}

impl<M: fmt::Debug> fmt::Debug for Shared<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("Shared");
        match self.try_read() {
            Some(mem) => debug.field("mem", &&*mem),
            None => debug.field("mem", &format_args!("<locked>")),
        };
        debug.field("handles", &self.handles()).finish()
    }
}

/// A [`Shared`] handle that does not keep the memory alive, such as for
/// caches or observers.
pub struct WeakShared<M> {
    mem: Weak<RwLock<M>>,
}

impl<M> WeakShared<M> {
    /// The shared memory, if a [`Shared`] handle still keeps it alive.
    pub fn upgrade(&self) -> Option<Shared<M>> {
        self.mem.upgrade().map(|mem| Shared { mem })
    }
}

impl<M> Clone for WeakShared<M> {
    fn clone(&self) -> Self {
        Self { mem: Weak::clone(&self.mem) }
    }
}

impl<M> fmt::Debug for WeakShared<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WeakShared").field("alive", &(self.mem.strong_count() > 0)).finish()
    }
}
