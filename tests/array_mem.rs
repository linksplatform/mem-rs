//! Fixed-capacity memory over arrays, boxes, vectors, slices and pages.

use {
    platform_mem::{
        ArrayMem, Error, InlineMem, RawMem, Result, SliceMem, View, VirtualArray, VirtualSlots,
    },
    std::{
        mem::MaybeUninit,
        panic::{self, AssertUnwindSafe},
        sync::atomic::{AtomicUsize, Ordering},
    },
};

#[test]
fn growth_past_the_capacity_fails_and_keeps_the_elements() -> Result<()> {
    let mut mem = ArrayMem::<String>::with_capacity(3);
    mem.grow_filled(2, "a".into())?;
    let error = mem.grow_filled(2, "b".into()).map(drop);
    assert!(matches!(error, Err(Error::OverGrow { to_grow: 2, available: 1 })));
    assert!(matches!(mem.grow_filled(usize::MAX, String::new()), Err(Error::CapacityOverflow)));
    assert_eq!(mem[..], ["a", "a"]);
    assert_eq!((mem.capacity(), mem.size_hint()), (3, Some(3)));
    mem.grow_filled(1, "c".into())?;
    assert_eq!(mem.spare_capacity_mut().len(), 0);
    Ok(())
}

#[test]
fn elements_never_move() -> Result<()> {
    let mut mem = ArrayMem::<u64>::with_capacity(100);
    mem.grow_filled(1, 0)?;
    let first = mem.as_ptr();
    for _ in 0..99 {
        mem.grow_filled(1, 0)?;
    }
    assert_eq!(mem.as_ptr(), first);
    Ok(())
}

static DROPS: AtomicUsize = AtomicUsize::new(0);

struct Counted;

impl Drop for Counted {
    fn drop(&mut self) {
        DROPS.fetch_add(1, Ordering::Relaxed);
    }
}

#[test]
fn every_element_is_dropped_once() -> Result<()> {
    let start = DROPS.load(Ordering::Relaxed);
    let mut mem = InlineMem::<Counted, 8>::new_inline();
    mem.grow_with(5, || Counted)?;
    mem.shrink(2)?;
    assert_eq!(DROPS.load(Ordering::Relaxed) - start, 2);

    // `into_parts` hands the elements over without dropping them.
    let (slots, len) = mem.into_parts();
    assert_eq!((len, DROPS.load(Ordering::Relaxed) - start), (3, 2));
    // SAFETY: the first `len` slots are the initialized elements.
    let mem = unsafe { ArrayMem::from_parts(slots, len) };
    drop(mem);
    assert_eq!(DROPS.load(Ordering::Relaxed) - start, 5);
    Ok(())
}

#[test]
fn panicking_fill_keeps_the_length() -> Result<()> {
    let mut mem = ArrayMem::<String>::with_capacity(4);
    mem.grow_filled(1, "kept".into())?;
    let result = panic::catch_unwind(AssertUnwindSafe(|| {
        let mut count = 0;
        mem.grow_with(3, || {
            count += 1;
            assert!(count < 2, "fill failed");
            String::from("lost")
        })
        .map(drop)
    }));
    assert!(result.is_err());
    assert_eq!(mem[..], ["kept"]);
    mem.grow_filled(3, "new".into())?;
    assert_eq!(mem[..], ["kept", "new", "new", "new"]);
    Ok(())
}

#[test]
fn spare_capacity_can_be_written_directly() {
    let mut buffer = [MaybeUninit::uninit(); 4];
    let mut mem = SliceMem::new(&mut buffer[..]);
    for (slot, value) in mem.spare_capacity_mut().iter_mut().zip(10..) {
        slot.write(value);
    }
    // SAFETY: every slot was written above.
    unsafe { mem.set_len(4) };
    assert_eq!(mem[..], [10, 11, 12, 13]);
}

#[test]
fn virtual_slots_hold_many_pages() -> Result<()> {
    let mut mem = VirtualArray::new(VirtualSlots::<u64>::new(100_000)?);
    mem.grow_with(100_000, || 1)?;
    assert_eq!(mem.iter().sum::<u64>(), 100_000);
    assert!(mem.slots().view().is_some_and(|view| view.len() >= 800_000));
    Ok(())
}

#[test]
#[should_panic(expected = "the length must fit the slots")]
fn from_parts_checks_the_length() {
    // SAFETY: never reached, the length is checked first.
    let _ = unsafe { ArrayMem::<u8>::from_parts(Box::new_uninit_slice(1), 2) };
}

#[test]
#[should_panic(expected = "Tried to shrink 1 elements, but only 0 are initialized")]
fn shrinking_too_much_panics() {
    let _ = InlineMem::<u8, 1>::new_inline().shrink(1);
}

static INLINE: InlineMem<u8, 4> = InlineMem::new_inline();

#[test]
fn inline_memory_can_be_static() {
    assert_eq!((INLINE.len(), INLINE.capacity()), (0, 4));
}
