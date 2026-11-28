//! [`Resizable`]: memory whose capacity can be managed separately from its
//! length.

use crate::{Error::CapacityOverflow, RawMem, Result, capacity};

/// Memory whose capacity (room for elements) is managed separately from its
/// length (initialized elements), like `Vec` or C# `IResizableDirectMemory`
/// with its `ReservedCapacity` and `UsedCapacity`.
///
/// Implementors only provide [`capacity`](Self::capacity) and
/// [`set_capacity`](Self::set_capacity); the other methods are built on them.
///
/// ```
/// use platform_mem::{Global, RawMem, Resizable};
///
/// let mut mem = Global::<u64>::new();
/// mem.reserve_exact(10)?;
/// assert_eq!(mem.capacity(), 10);
/// mem.grow_filled(3, 0)?;
/// // Growing within the capacity does not reallocate.
/// assert_eq!(mem.capacity(), 10);
/// mem.shrink_to_fit()?;
/// assert_eq!(mem.capacity(), 3);
/// # Ok::<_, platform_mem::Error>(())
/// ```
pub trait Resizable: RawMem {
    /// Number of elements that fit without resizing (C# `ReservedCapacity`).
    fn capacity(&self) -> usize;

    /// Resizes the storage to hold `capacity` elements, keeping every
    /// initialized element. Page-granular backends may round it up.
    ///
    /// # Errors
    /// [`CapacityBelowUsed`](crate::Error::CapacityBelowUsed) if `capacity`
    /// is less than [`len`](RawMem::len), or the error of the backend. On
    /// error the memory keeps its previous capacity and elements.
    fn set_capacity(&mut self, capacity: usize) -> Result<()>;

    /// Number of elements that can be added without resizing.
    fn spare_capacity(&self) -> usize {
        self.capacity() - self.len()
    }

    /// Makes room for at least `additional` more elements, at least
    /// doubling the capacity when it grows, like `Vec::reserve`.
    fn reserve(&mut self, additional: usize) -> Result<()> {
        let required = self.len().checked_add(additional).ok_or(CapacityOverflow)?;
        let current = self.capacity();
        if required > current {
            self.set_capacity(capacity::grown(current, required))
        } else {
            Ok(())
        }
    }

    /// Makes room for at least `additional` more elements without
    /// over-allocating, like `Vec::reserve_exact`.
    fn reserve_exact(&mut self, additional: usize) -> Result<()> {
        let required = self.len().checked_add(additional).ok_or(CapacityOverflow)?;
        if required > self.capacity() { self.set_capacity(required) } else { Ok(()) }
    }

    /// Releases the capacity that is not used by initialized elements.
    fn shrink_to_fit(&mut self) -> Result<()> {
        if self.capacity() > self.len() { self.set_capacity(self.len()) } else { Ok(()) }
    }
}

/// Returns [`CapacityBelowUsed`](crate::Error::CapacityBelowUsed) if
/// `capacity` cannot hold `used` elements: the check every
/// [`Resizable::set_capacity`] starts with.
pub fn check_capacity(capacity: usize, used: usize) -> Result<()> {
    if capacity < used {
        Err(crate::Error::CapacityBelowUsed { requested: capacity, used })
    } else {
        Ok(())
    }
}
