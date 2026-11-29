//! Regression tests for states that used to expose uninitialized elements or
//! free memory with the wrong layout.

use {
    allocator_api2::alloc::{AllocError, Allocator, Global as GlobalAlloc},
    platform_mem::{Alloc, Error, FileMapped, Global, RawMem, Resizable, Result},
    std::{
        alloc::Layout,
        cell::RefCell,
        collections::HashMap,
        panic::{AssertUnwindSafe, catch_unwind},
        ptr::NonNull,
        sync::atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

struct Counted<'a>(&'a AtomicUsize);

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        self.0.fetch_add(1, Relaxed);
    }
}

/// A panicking initializer must not leave a capacity that a later growth
/// treats as initialized.
fn check_panicking_fill(mut mem: impl RawMem<Item = String>) -> Result<()> {
    mem.grow_filled(1, "kept".into())?;
    let mut calls = 0;
    let panic = catch_unwind(AssertUnwindSafe(|| {
        mem.grow_with(3, || {
            calls += 1;
            assert!(calls < 2, "initializer panics");
            "partial".into()
        })
        .map(drop)
    }));
    assert!(panic.is_err());
    assert_eq!(mem.allocated(), ["kept"]);

    assert_eq!(mem.grow_filled(2, "new".into())?, ["new", "new"]);
    assert_eq!(mem.allocated(), ["kept", "new", "new"]);
    mem.shrink(3)?;
    assert_eq!(mem.allocated(), [""; 0]);
    Ok(())
}

#[test]
fn allocator_growth_after_a_panicking_fill() -> Result<()> {
    check_panicking_fill(Global::new())
}

#[test]
fn file_growth_after_a_panicking_fill() -> Result<()> {
    check_panicking_fill(FileMapped::new(tempfile::tempfile()?)?)
}

#[test]
fn file_growth_reinitializes_bool_slots() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("bools.bin");
    std::fs::write(&path, [1, 2, 2])?;

    let mut mem = FileMapped::<bool>::from_path(&path)?;
    // Check a valid on-disk bool first so the old behavior fails before
    // reaching the bytes that would be invalid to read as bools.
    assert_eq!(mem.grow_filled(1, false)?, [false]);
    assert_eq!(mem.grow_zeroable(2)?, [false, false]);
    Ok(())
}

#[test]
fn file_growth_reinitializes_string_slots_after_reopen() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("strings.bin");
    let mut mem = FileMapped::<String>::from_path(&path)?;
    mem.grow_with(2, || String::from("previous allocation"))?;
    mem.close()?;

    let mut mem = FileMapped::<String>::from_path(&path)?;
    // SAFETY: the callback writes the full region. Check the prefix count
    // before growth returns, so a regression panics without dropping stale data.
    unsafe {
        mem.grow(1, |inited, (_, slots)| {
            assert_eq!(inited, 0);
            slots[0].write(String::from("fresh"));
        })?;
    }
    let mut calls = 0;
    mem.grow_with(1, || {
        calls += 1;
        String::from("also fresh")
    })?;
    assert_eq!(calls, 1);
    assert_eq!(mem.allocated(), ["fresh", "also fresh"]);
    Ok(())
}

#[test]
fn panicking_fill_drops_each_value_once() -> Result<()> {
    let drops = &AtomicUsize::new(0);
    let mut mem = Global::new();
    let mut made = 0;
    let panic = catch_unwind(AssertUnwindSafe(|| {
        mem.grow_with(4, move || {
            assert!(made < 2, "initializer panics");
            made += 1;
            Counted(drops)
        })
        .map(drop)
    }));
    assert!(panic.is_err());
    // The two values written before the panic are dropped by the initializer.
    assert_eq!(drops.load(Relaxed), 2);

    mem.grow_with(3, || Counted(drops))?;
    drop(mem);
    assert_eq!(drops.load(Relaxed), 5);
    Ok(())
}

/// Fails every shrink and checks that memory is freed with the layout it was
/// allocated with.
#[derive(Default)]
struct StrictAlloc {
    live: RefCell<HashMap<usize, Layout>>,
}

unsafe impl Allocator for StrictAlloc {
    fn allocate(&self, layout: Layout) -> std::result::Result<NonNull<[u8]>, AllocError> {
        let ptr = GlobalAlloc.allocate(layout)?;
        self.live.borrow_mut().insert(ptr.cast::<u8>().as_ptr() as usize, layout);
        Ok(ptr)
    }

    unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
        let allocated = self.live.borrow_mut().remove(&(ptr.as_ptr() as usize));
        assert_eq!(allocated, Some(layout), "freed with another layout");
        unsafe { GlobalAlloc.deallocate(ptr, layout) }
    }

    unsafe fn shrink(
        &self,
        _: NonNull<u8>,
        _: Layout,
        _: Layout,
    ) -> std::result::Result<NonNull<[u8]>, AllocError> {
        Err(AllocError)
    }
}

#[test]
fn failed_shrink_keeps_the_allocated_layout() -> Result<()> {
    let mut mem = Alloc::new(StrictAlloc::default());
    mem.grow_filled(8, 7_u64)?;

    assert!(matches!(mem.shrink(3), Err(Error::AllocError { .. })));
    // The elements are gone, but the capacity still matches the allocation.
    assert_eq!(mem.allocated(), [7; 5]);
    assert_eq!(mem.capacity(), 8);

    mem.grow_filled(2, 9)?;
    assert_eq!(mem.allocated(), [7, 7, 7, 7, 7, 9, 9]);
    assert_eq!(mem.capacity(), 8);
    drop(mem);
    Ok(())
}

#[test]
fn reallocate_frees_and_reserves() -> Result<()> {
    let mut mem = Alloc::new(StrictAlloc::default());
    mem.reserve(4)?;
    assert_eq!((mem.allocated().len(), mem.capacity()), (0, 4));
    mem.grow_filled(3, 1_u32)?;
    assert_eq!(mem.capacity(), 4);

    mem.reallocate(0)?;
    assert_eq!((mem.allocated().len(), mem.capacity()), (0, 0));
    assert!(mem.allocator().live.borrow().is_empty());
    mem.grow_filled(1, 2)?;
    assert_eq!(mem.allocated(), [2]);
    Ok(())
}
