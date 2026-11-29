//! Vec-like helpers and slice-style access shared by every backend.

use {
    allocator_api2::alloc::Global as GlobalAlloc,
    platform_mem::{
        Alloc, ArrayMem, ErasedMem, FileMapped, Global, InlineMem, RawMem, Result, System,
        TempFile, VirtualArray, VirtualMem, VirtualSlots, raw_element,
    },
    std::mem::MaybeUninit,
    std::ops::DerefMut,
    std::ptr::NonNull,
};

fn check_vec_helpers(mut mem: impl RawMem<Item = u64>) -> Result<()> {
    assert!(mem.is_empty());
    assert_eq!(mem.resize(4, 7)?, [7; 4]);
    assert_eq!(mem.len(), 4);
    let mut next = 0;
    assert_eq!(
        mem.resize_with(6, || {
            next += 1;
            next
        })?,
        [7, 7, 7, 7, 1, 2]
    );
    assert_eq!(mem.resize(5, 0)?, [7, 7, 7, 7, 1]);
    mem.truncate(10)?;
    assert_eq!(mem.len(), 5);
    mem.truncate(2)?;
    assert_eq!(mem.allocated(), [7, 7]);
    assert_eq!(mem.grow_zeroable(2)?, [0, 0]);
    mem.clear()?;
    assert!(mem.is_empty());
    Ok(())
}

fn check_slice_access<M>(mut mem: M) -> Result<()>
where
    M: RawMem<Item = u64> + DerefMut<Target = [u64]> + AsRef<[u64]> + AsMut<[u64]>,
    for<'a> &'a M: IntoIterator<Item = &'a u64>,
    for<'a> &'a mut M: IntoIterator<Item = &'a mut u64>,
{
    mem.grow_from_slice(&[1, 2, 3])?;
    mem[0] = 10;
    assert_eq!(mem[1..], [2, 3]);
    assert_eq!(mem.deref().iter().sum::<u64>(), 15);
    assert_eq!(mem.as_ref(), [10, 2, 3]);
    mem.as_mut()[2] = 30;
    for value in &mut mem {
        *value += 1;
    }
    assert_eq!((&mem).into_iter().copied().collect::<Vec<_>>(), [11, 3, 31]);
    // SAFETY: the pointer covers the three initialized elements.
    assert_eq!(unsafe { *mem.as_ptr().add(2) }, 31);
    assert_eq!(mem.get(3), None);
    Ok(())
}

#[test]
fn every_backend_behaves_like_a_vec() -> Result<()> {
    check_vec_helpers(Global::new())?;
    check_vec_helpers(System::new())?;
    check_vec_helpers(Alloc::new(GlobalAlloc))?;
    check_vec_helpers(TempFile::new()?)?;
    check_vec_helpers(FileMapped::new(tempfile::tempfile()?)?)?;
    check_vec_helpers(VirtualMem::new())?;
    check_vec_helpers(ArrayMem::with_capacity(8))?;
    check_vec_helpers(InlineMem::<_, 8>::new_inline())?;
    check_vec_helpers(VirtualArray::new(VirtualSlots::new(8)?))?;
    check_vec_helpers(ArrayMem::new(vec![MaybeUninit::uninit(); 8]))?;
    check_vec_helpers(ArrayMem::new(&mut [MaybeUninit::uninit(); 8][..]))?;
    let erased: Box<dyn ErasedMem<Item = u64>> = Box::new(Global::new());
    check_vec_helpers(erased)
}

#[test]
fn every_backend_is_a_slice() -> Result<()> {
    check_slice_access(Global::new())?;
    check_slice_access(System::new())?;
    check_slice_access(Alloc::new(GlobalAlloc))?;
    check_slice_access(TempFile::new()?)?;
    check_slice_access(FileMapped::new(tempfile::tempfile()?)?)?;
    check_slice_access(VirtualMem::new())?;
    check_slice_access(ArrayMem::with_capacity(3))?;
    check_slice_access(InlineMem::<_, 3>::new_inline())?;
    check_slice_access(VirtualArray::new(VirtualSlots::new(3)?))
}

#[test]
#[should_panic(expected = "index out of bounds")]
fn indexing_is_bounds_checked() {
    let mem = Global::<u8>::new();
    let _ = mem[0];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
struct Enabled(bool);

impl Default for Enabled {
    fn default() -> Self {
        Self(true)
    }
}

// SAFETY: zero bytes encode `Enabled(false)`.
unsafe impl bytemuck::Zeroable for Enabled {}

/// A third-party-style backend that returns only the added region and uses
/// the default RawMem initializers.
struct AddedOnly(InlineMem<Enabled, 8>);

impl RawMem for AddedOnly {
    type Item = Enabled;

    fn allocated(&self) -> &[Enabled] {
        self.0.allocated()
    }

    fn allocated_mut(&mut self) -> &mut [Enabled] {
        self.0.allocated_mut()
    }

    unsafe fn grow(
        &mut self,
        count: usize,
        fill: impl FnOnce(usize, (&mut [Enabled], &mut [MaybeUninit<Enabled>])),
    ) -> Result<&mut [Enabled]> {
        // SAFETY: the caller upholds the initializer contract.
        unsafe { self.0.grow(count, fill) }
    }

    fn shrink(&mut self, count: usize) -> Result<()> {
        self.0.shrink(count)
    }
}

#[test]
fn target_length_resize_returns_the_whole_allocation() -> Result<()> {
    let mut mem = AddedOnly(InlineMem::new_inline());
    assert_eq!(mem.grow_filled(1, Enabled::default())?, [Enabled(true)]);
    assert_eq!(mem.grow_zeroable(1)?, [Enabled(false)]);

    assert_eq!(mem.resize(3, Enabled::default())?, [Enabled(true), Enabled(false), Enabled(true)]);
    assert_eq!(mem.resize_zeroable(3)?, [Enabled(true), Enabled(false), Enabled(true)]);
    assert_eq!(mem.resize_zeroable(1)?, [Enabled(true)]);
    assert_eq!(mem.resize_zeroable(3)?, [Enabled(true), Enabled(false), Enabled(false)]);
    assert!(mem.resize_zeroable(usize::MAX).is_err());
    assert_eq!(mem.allocated(), [Enabled(true), Enabled(false), Enabled(false)]);
    Ok(())
}

#[test]
fn raw_view_checks_indices_and_can_be_reacquired_after_resize() -> Result<()> {
    let mut mem = FileMapped::<u32>::new(tempfile::tempfile()?)?;
    assert_eq!(raw_element(mem.raw_view(), 0), None);

    mem.resize(2, 7)?;
    let view = mem.raw_view();
    assert_eq!(view.len(), 2);
    assert_eq!(raw_element(view, 2), None);
    assert_eq!(raw_element(view, usize::MAX), None);
    let first = raw_element(view, 0).unwrap();
    let second = raw_element(view, 1).unwrap();
    // SAFETY: both pointers are within the current view and access disjoint elements.
    unsafe {
        let first = first.as_ref();
        second.as_ptr().write(9);
        assert_eq!(*first, 7);
    }

    mem.resize_zeroable(5)?;
    let view = mem.raw_view();
    assert_eq!(view.len(), 5);
    // SAFETY: the view was acquired after resizing and remains live.
    unsafe { assert_eq!(*raw_element(view, 1).unwrap().as_ptr(), 9) };
    assert_eq!(raw_element(view, 5), None);
    Ok(())
}

#[test]
fn raw_element_handles_zero_sized_elements() {
    let view = NonNull::from(&mut [(); 2][..]);
    assert_eq!(raw_element(view, 1), Some(view.cast()));
    assert_eq!(raw_element(view, 2), None);
}
