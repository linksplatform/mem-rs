//! Slice-style access for memory types: `Deref` to a slice (so indexing,
//! iteration and every slice method work), `AsRef`/`AsMut` and `IntoIterator`.

/// Implements slice-style access for [`RawMem`](crate::RawMem) types, so
/// they can be used like `Vec`: `mem[0]`, `mem.iter()`, `&mem[1..]`,
/// `for x in &mem`, `mem.as_ptr()` and so on. Every access is bounds-checked
/// by the slice.
///
/// Each item reads `impl[generics] for Type => Item;`:
///
/// ```
/// use platform_mem::{Global, RawMem, Result, impl_slice_access};
/// use std::mem::MaybeUninit;
///
/// struct Numbers(Global<u32>);
///
/// impl RawMem for Numbers {
///     type Item = u32;
///
///     fn allocated(&self) -> &[u32] {
///         self.0.allocated()
///     }
///
///     fn allocated_mut(&mut self) -> &mut [u32] {
///         self.0.allocated_mut()
///     }
///
///     unsafe fn grow(
///         &mut self,
///         count: usize,
///         fill: impl FnOnce(usize, (&mut [u32], &mut [MaybeUninit<u32>])),
///     ) -> Result<&mut [u32]> {
///         unsafe { self.0.grow(count, fill) }
///     }
///
///     fn shrink(&mut self, count: usize) -> Result<()> {
///         self.0.shrink(count)
///     }
/// }
///
/// impl_slice_access! {
///     impl[] for Numbers => u32;
/// }
///
/// let mut numbers = Numbers(Global::new());
/// numbers.grow_from_slice(&[1, 2, 3])?;
/// numbers[0] = 10;
/// assert_eq!(numbers.iter().sum::<u32>(), 15);
/// # Ok::<_, platform_mem::Error>(())
/// ```
#[macro_export]
macro_rules! impl_slice_access {
    ($(impl[$($generics:tt)*] for $ty:ty => $item:ty;)*) => {$(
        impl<$($generics)*> ::core::ops::Deref for $ty {
            type Target = [$item];

            fn deref(&self) -> &[$item] {
                $crate::RawMem::allocated(self)
            }
        }

        impl<$($generics)*> ::core::ops::DerefMut for $ty {
            fn deref_mut(&mut self) -> &mut [$item] {
                $crate::RawMem::allocated_mut(self)
            }
        }

        impl<$($generics)*> ::core::convert::AsRef<[$item]> for $ty {
            fn as_ref(&self) -> &[$item] {
                $crate::RawMem::allocated(self)
            }
        }

        impl<$($generics)*> ::core::convert::AsMut<[$item]> for $ty {
            fn as_mut(&mut self) -> &mut [$item] {
                $crate::RawMem::allocated_mut(self)
            }
        }

        impl<'iter, $($generics)*> ::core::iter::IntoIterator for &'iter $ty {
            type Item = &'iter $item;
            type IntoIter = ::core::slice::Iter<'iter, $item>;

            fn into_iter(self) -> Self::IntoIter {
                $crate::RawMem::allocated(self).iter()
            }
        }

        impl<'iter, $($generics)*> ::core::iter::IntoIterator for &'iter mut $ty {
            type Item = &'iter mut $item;
            type IntoIter = ::core::slice::IterMut<'iter, $item>;

            fn into_iter(self) -> Self::IntoIter {
                $crate::RawMem::allocated_mut(self).iter_mut()
            }
        }
    )*};
}

impl_slice_access! {
    impl[T, A: allocator_api2::alloc::Allocator] for crate::Alloc<T, A> => T;
    impl[T, M: crate::map::Mapper] for crate::FileMapped<T, M> => T;
    impl[T] for crate::Global<T> => T;
    impl[T] for crate::System<T> => T;
    impl[T, M: crate::map::Mapper] for crate::TempFile<T, M> => T;
}
