//! Vec-like helpers and slice-style access shared by every backend.

use {
    allocator_api2::alloc::Global as GlobalAlloc,
    platform_mem::{
        Alloc, ArrayMem, ErasedMem, FileMapped, Global, InlineMem, RawMem, Result, System,
        TempFile, VirtualArray, VirtualMem, VirtualSlots,
    },
    std::mem::MaybeUninit,
    std::ops::DerefMut,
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
