//! Growth policy and reservation change notifications for contiguous backends.
use crate::{Error::CapacityOverflow, RawMem, Resizable, Result, capacity};
use std::{fmt, mem::MaybeUninit, num::NonZeroUsize};

/// How [Growth] increases capacity on ordinary reserve and growth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrowthPolicy {
    /// Ask for just the required capacity.
    Exact,
    /// Use the backend's ordinary reservation policy, usually doubling.
    Backend,
    /// Add the smallest whole number of steps to the current capacity.
    Increment(NonZeroUsize),
}

/// A change observed after a backend operation, including failure recovery.
/// Addresses identify moves only. Reacquire a view before accessing memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReservationEvent {
    /// The base address changed, possibly during recovery from an error.
    Pointer {
        /// Previous address.
        old: usize,
        /// Current address.
        new: usize,
    },
    /// The actual reserved element count changed.
    Capacity {
        /// Previous element count.
        old: usize,
        /// Current element count.
        new: usize,
    },
}

/// Applies a policy to automatic growth and [reserve](Resizable::reserve).
/// Explicit capacity changes and exact reservations bypass rounding.
///
/// The observer receives pointer changes before capacity changes. There
/// are no notifications for unchanged values. A panicking observer does
/// not undo a completed backend operation.
pub struct Growth<M, F> {
    inner: M,
    policy: GrowthPolicy,
    observer: F,
}

impl<M: fmt::Debug, F> fmt::Debug for Growth<M, F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Growth")
            .field("inner", &self.inner)
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

impl<M: Resizable, F: FnMut(ReservationEvent)> Growth<M, F> {
    /// Wraps a backend without resizing it.
    pub fn new(inner: M, policy: GrowthPolicy, observer: F) -> Self {
        Self { inner, policy, observer }
    }

    /// Changes the policy for future growth.
    pub fn set_policy(&mut self, policy: GrowthPolicy) {
        self.policy = policy;
    }

    /// The backend for read-only operations.
    pub fn inner(&self) -> &M {
        &self.inner
    }

    /// Stops observation and returns the backend.
    pub fn into_inner(self) -> M {
        self.inner
    }

    fn observe(&mut self, operation: impl FnOnce(&mut M) -> Result<()>) -> Result<()> {
        let old_ptr = self.inner.allocated().as_ptr().addr();
        let old_capacity = self.inner.capacity();
        let result = operation(&mut self.inner);
        let new_ptr = self.inner.allocated().as_ptr().addr();
        let new_capacity = self.inner.capacity();
        if old_ptr != new_ptr {
            (self.observer)(ReservationEvent::Pointer { old: old_ptr, new: new_ptr });
        }
        if old_capacity != new_capacity {
            (self.observer)(ReservationEvent::Capacity { old: old_capacity, new: new_capacity });
        }
        result
    }

    fn extend(
        &mut self,
        count: usize,
        operation: impl FnOnce(&mut M) -> Result<()>,
    ) -> Result<&mut [M::Item]> {
        let start = self.len();
        self.reserve(count)?;
        self.observe(operation)?;
        Ok(&mut self.inner.allocated_mut()[start..])
    }
}

impl<M: Resizable, F: FnMut(ReservationEvent)> Resizable for Growth<M, F> {
    fn capacity(&self) -> usize {
        self.inner.capacity()
    }
    fn set_capacity(&mut self, capacity: usize) -> Result<()> {
        self.observe(|mem| mem.set_capacity(capacity))
    }
    fn reserve(&mut self, additional: usize) -> Result<()> {
        let required = self.len().checked_add(additional).ok_or(CapacityOverflow)?;
        let current = self.capacity();
        if required <= current {
            return Ok(());
        }
        match self.policy {
            GrowthPolicy::Backend => self.observe(|mem| mem.reserve(additional)),
            GrowthPolicy::Exact => self.set_capacity(required),
            GrowthPolicy::Increment(step) => {
                let total = capacity::round_up(required - current, step.get())
                    .and_then(|extra| current.checked_add(extra))
                    .ok_or(CapacityOverflow)?;
                self.set_capacity(total)
            }
        }
    }
}

impl<M: Resizable, F: FnMut(ReservationEvent)> RawMem for Growth<M, F> {
    type Item = M::Item;
    fn allocated(&self) -> &[Self::Item] {
        self.inner.allocated()
    }
    fn allocated_mut(&mut self) -> &mut [Self::Item] {
        self.inner.allocated_mut()
    }
    unsafe fn grow(
        &mut self,
        count: usize,
        fill: impl FnOnce(usize, (&mut [Self::Item], &mut [MaybeUninit<Self::Item>])),
    ) -> Result<&mut [Self::Item]> {
        // SAFETY: forwarded with the original caller's initialization contract.
        self.extend(count, |mem| unsafe { mem.grow(count, fill) }.map(drop))
    }
    unsafe fn grow_zeroed(&mut self, count: usize) -> Result<&mut [Self::Item]> {
        // SAFETY: zero is valid for the element type by caller contract.
        self.extend(count, |mem| unsafe { mem.grow_zeroed(count) }.map(drop))
    }
    fn shrink(&mut self, count: usize) -> Result<()> {
        self.observe(|mem| mem.shrink(count))
    }
    fn size_hint(&self) -> Option<usize> {
        Some(self.capacity())
    }
}

crate::impl_slice_access! {impl[M:Resizable,F:FnMut(ReservationEvent)] for Growth<M,F> => M::Item;}
