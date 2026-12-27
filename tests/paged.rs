#![cfg(any(unix, windows))]

use platform_mem::{
    DemandPagedMemory, DynamicMemory, Error, RawMem, Resizable, Result, StableVirtualMem,
    capacity::page_size,
};
use std::{
    fs,
    panic::{AssertUnwindSafe, catch_unwind},
};

#[test]
fn stable_growth_commits_only_within_limit() -> Result<()> {
    let page = page_size() / 4;
    let mut mem = StableVirtualMem::<u32>::new(page + 1)?;
    let base = mem.as_ptr();
    mem.reserve(page)?;
    assert!(mem.is_empty());
    mem.grow_filled(page, 7)?;
    mem.grow_filled(1, 9)?;
    assert_eq!(mem.as_ptr(), base);
    assert!(mem.grow_filled(1, 0).is_err());
    assert_eq!(mem[page - 1..], [7, 9]);
    mem.truncate(1)?;
    mem.shrink_to_fit()?;
    assert_eq!(mem[0], 7);
    mem.clear()?;
    mem.shrink_to_fit()?;
    assert_eq!(mem.capacity(), 0);
    mem.grow_zeroable(page + 1)?;
    assert_eq!(mem.as_ptr(), base);
    assert_eq!(mem[page], 0);
    Ok(())
}

#[test]
fn checked_demand_access_keeps_edits_and_address() -> Result<()> {
    let page = page_size();
    assert!(DemandPagedMemory::new(0).is_err());
    assert!(DemandPagedMemory::new(usize::MAX).is_err());
    let mut mem = DemandPagedMemory::new(page + 1)?;
    let ptr = mem.access(page - 1, 2, |b| {
        assert_eq!(b, [0, 0]);
        b[0] = 1;
        Ok(b.as_ptr())
    })?;
    assert!(
        mem.access(page, 1, |b| {
            b[0] = 2;
            Err::<(), _>(Error::CapacityOverflow)
        })
        .is_err()
    );
    mem.access(page - 1, 2, |b| {
        assert_eq!(ptr, b.as_ptr());
        assert_eq!(b, [1, 2]);
        Ok(())
    })?;
    assert!(mem.access(page, 2, |_| -> Result<()> { panic!() }).is_err());
    assert!(mem.access(usize::MAX, 2, |_| -> Result<()> { panic!() }).is_err());
    mem.access(page + 1, 0, |b| {
        assert!(b.is_empty());
        Ok(())
    })
}

#[test]
fn reclaim_checks_whole_pages_even_on_error_and_unwind() -> Result<()> {
    let page = page_size();
    let mut mem = DynamicMemory::new(page + 2)?;
    let address = mem.access(page - 2, 4, |b| {
        b.copy_from_slice(&[1, 2, 3, 0]);
        Ok(b.as_ptr())
    })?;
    assert!(
        mem.access(page - 1, 2, |b| {
            b.fill(0);
            Err::<(), _>(Error::CapacityOverflow)
        })
        .is_err()
    );
    assert_eq!(mem.reclaimed_pages(), 1);
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            let _ = mem.access(page - 2, 4, |b| -> Result<()> {
                assert_eq!(b.as_ptr(), address);
                assert_eq!(b, [1, 0, 0, 0]);
                b[0] = 0;
                panic!("callback");
            });
        }))
        .is_err()
    );
    assert_eq!(mem.reclaimed_pages(), 3);
    mem.access(page - 2, 4, |b| {
        assert_eq!(b, [0; 4]);
        Ok(())
    })?;
    assert!(mem.access(page + 3, 0, |_| Ok(())).is_err());
    Ok(())
}

#[test]
fn persistent_windows_reopen_skip_failed_edits_and_trim_only_the_tail() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("raw");
    let page = page_size();
    let mut mem = DynamicMemory::from_path(&path, page + 2)?;
    mem.access(page, 2, |b| {
        assert_eq!(b, [0, 0]);
        Ok(())
    })?;
    assert_eq!(fs::metadata(&path)?.len(), 0);
    mem.access(0, 2, |b| {
        b.copy_from_slice(&[1, 2]);
        Ok(())
    })?;
    mem.access(page - 1, 3, |b| {
        b[1] = 7;
        Ok(())
    })?;
    mem.access(1, 1, |b| {
        b[0] = 0;
        Ok(())
    })?;
    assert!(
        mem.access(page, 1, |b| {
            b[0] = 4;
            Err::<(), _>(Error::CapacityOverflow)
        })
        .is_err()
    );
    mem.sync()?;
    drop(mem);
    assert_eq!(fs::metadata(&path)?.len(), page as u64 + 1);
    assert!(DynamicMemory::from_path(&path, page).is_err());
    let mut mem = DynamicMemory::from_path(&path, page + 2)?;
    mem.access(page, 2, |b| {
        assert_eq!(b, [7, 0]);
        b.fill(0);
        Ok(())
    })?;
    assert_eq!(fs::read(&path)?, [1]);
    mem.access(0, 1, |b| {
        b[0] = 0;
        Ok(())
    })?;
    assert_eq!(fs::metadata(&path)?.len(), 0);
    Ok(())
}
