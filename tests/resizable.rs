//! Capacity management shared by the resizable backends.

use platform_mem::{
    Alloc, Error, FileMapped, Global, RawMem, Resizable, Result, System, TempFile, VirtualMem,
    capacity,
};

fn check_resizable(mut mem: impl Resizable<Item = u64>, granularity: usize) -> Result<()> {
    let round = |count| capacity::round_up(count, granularity).unwrap_or(usize::MAX);
    mem.grow_from_slice(&[1, 2, 3])?;
    assert!(matches!(mem.set_capacity(2), Err(Error::CapacityBelowUsed { requested: 2, used: 3 })));
    assert_eq!(mem.allocated(), [1, 2, 3]);

    mem.reserve_exact(100)?;
    assert_eq!(mem.capacity(), round(103));
    assert_eq!(mem.spare_capacity(), round(103) - 3);
    mem.grow_filled(100, 0)?;
    assert_eq!(mem.capacity(), round(103));

    mem.reserve(1)?;
    assert!(mem.capacity() >= 206, "reserve at least doubles the capacity");
    mem.shrink(100)?;
    mem.shrink_to_fit()?;
    assert_eq!(mem.capacity(), round(3));
    assert_eq!(mem.allocated(), [1, 2, 3]);

    mem.set_capacity(round(50))?;
    assert_eq!((mem.capacity(), mem.allocated()), (round(50), &[1, 2, 3][..]));
    Ok(())
}

#[test]
fn every_resizable_backend_manages_its_capacity() -> Result<()> {
    let page_elements = capacity::page_size() / 8;
    check_resizable(Global::new(), 1)?;
    check_resizable(System::new(), 1)?;
    check_resizable(Alloc::new(allocator_api2::alloc::Global), 1)?;
    check_resizable(FileMapped::new(tempfile::tempfile()?)?, 1)?;
    check_resizable(TempFile::new()?, 1)?;
    check_resizable(VirtualMem::new(), page_elements)
}

#[test]
fn file_capacity_keeps_stored_elements() -> Result<()> {
    let path = tempfile::NamedTempFile::new()?.into_temp_path();
    {
        let mut mem = FileMapped::<u64>::from_path(&path)?;
        mem.grow_from_slice(&[1, 2, 3, 4])?;
        mem.shrink_to_fit()?;
    }
    let mut mem = FileMapped::<u64>::from_path(&path)?;
    let stored = mem.stored_len();
    assert!(stored >= 4);
    mem.set_capacity(1)?;
    mem.set_capacity(0)?;
    assert_eq!(mem.stored_len(), stored);
    // SAFETY: the stored elements are valid `u64`s.
    assert_eq!(unsafe { mem.grow_assumed(4)? }, [1, 2, 3, 4]);
    Ok(())
}

#[test]
fn capacity_rounding() {
    assert_eq!(capacity::round_up(0, 4096), Some(0));
    assert_eq!(capacity::round_up(1, 4096), Some(4096));
    assert_eq!(capacity::round_up(8192, 4096), Some(8192));
    assert_eq!(capacity::round_up(5, 0), Some(5));
    assert_eq!(capacity::round_up(usize::MAX, 4096), None);
    assert_eq!(capacity::grown(0, 1), 1);
    assert_eq!(capacity::grown(usize::MAX, 1), usize::MAX);
    assert!(capacity::page_size() >= capacity::MIN_PAGE_SIZE);
    assert_eq!(capacity::page_elements::<u64>(1).ok(), Some(capacity::page_size() / 8));
    assert!(matches!(capacity::bytes_of::<u64>(usize::MAX), Err(Error::CapacityOverflow)));
}

#[test]
fn virtual_memory_moves_elements_when_remapped() -> Result<()> {
    let mut mem = VirtualMem::<String>::with_capacity(1)?;
    let capacity = mem.capacity();
    mem.grow_with(capacity, || "x".repeat(3))?;
    mem.grow_filled(1, "last".into())?;
    assert!(mem.capacity() >= 2 * capacity);
    assert_eq!(mem.last().map(String::as_str), Some("last"));
    assert!(mem[..capacity].iter().all(|s| s == "xxx"));
    mem.remap(1)?;
    assert_eq!(mem[..], ["xxx"]);
    mem.remap(0)?;
    assert!(mem.view().is_none() && mem.is_empty());
    Ok(())
}

/// C# Memory#93: lowering the reserved capacity of an empty memory threw
/// (C#) or zero-filled a negative length (C++). Here it just releases room.
#[test]
fn lowering_unused_capacity_of_empty_memory() -> Result<()> {
    fn check(mut mem: impl Resizable<Item = u8>) -> Result<()> {
        mem.set_capacity(4096)?;
        mem.set_capacity(1024)?;
        assert!(mem.capacity() >= 1024 && mem.is_empty());
        mem.grow_filled(1024, 7)?;
        assert!(mem.allocated().iter().all(|&byte| byte == 7));
        mem.clear()?;
        mem.set_capacity(0)?;
        assert!(mem.is_empty());
        Ok(())
    }
    check(Global::new())?;
    check(System::new())?;
    check(TempFile::new()?)?;
    check(VirtualMem::new())
}
