//! Capacity arithmetic shared by the backends: page sizes, rounding and
//! growth policies.
//!
//! ```
//! use platform_mem::capacity;
//!
//! assert_eq!(capacity::round_up(4096, 4096), Some(4096));
//! assert_eq!(capacity::round_up(4097, 4096), Some(8192));
//! assert_eq!(capacity::grown(10, 11), 20);
//! assert!(capacity::page_size().is_power_of_two());
//! ```

use {
    crate::{Error::CapacityOverflow, Result},
    std::{alloc::Layout, mem},
};

/// The smallest page size of every supported system. Mapped memory is
/// aligned to at least this many bytes.
pub const MIN_PAGE_SIZE: usize = 4096;

/// The virtual memory page size of the current system.
pub fn page_size() -> usize {
    page_size::get()
}

/// The smallest multiple of `multiple` that is at least `value`, or `None`
/// on overflow. A zero `multiple` returns `value` unchanged.
///
/// Unlike `((value / multiple) + 1) * multiple`, exact multiples are kept.
pub const fn round_up(value: usize, multiple: usize) -> Option<usize> {
    if multiple == 0 {
        return Some(value);
    }
    value.div_ceil(multiple).checked_mul(multiple)
}

/// Size in bytes of `count` elements of `T`.
pub fn bytes_of<T>(count: usize) -> Result<usize> {
    Layout::array::<T>(count).map(|layout| layout.size()).map_err(|_| CapacityOverflow)
}

/// The number of `T` that fit in whole pages covering at least `count`
/// elements: the capacity a page-granular backend gets for free.
pub fn page_elements<T>(count: usize) -> Result<usize> {
    let bytes = round_up(bytes_of::<T>(count)?, page_size()).ok_or(CapacityOverflow)?;
    Ok(bytes / mem::size_of::<T>().max(1))
}

/// The capacity to reserve when `required` elements no longer fit in
/// `capacity`: at least double, so repeated growth stays amortized O(1).
pub const fn grown(capacity: usize, required: usize) -> usize {
    let doubled = capacity.saturating_mul(2);
    if doubled > required { doubled } else { required }
}
