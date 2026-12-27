use platform_mem::{
    Error, Global, Growth, GrowthPolicy, RawMem, ReservationEvent, Resizable, Result, Segmented,
    Shared,
};
use std::{cell::RefCell, mem::MaybeUninit, num::NonZeroUsize};

#[test]
fn checked_steps_round_from_current_and_notify_after_changes() -> Result<()> {
    let events = RefCell::new(Vec::new());
    let step = GrowthPolicy::Increment(NonZeroUsize::new(4).unwrap());
    let mut mem = Growth::new(Global::<u16>::new(), step, |e| events.borrow_mut().push(e));
    let old = mem.as_ptr().addr();
    mem.reserve_exact(3)?;
    assert_eq!(
        *events.borrow(),
        [
            ReservationEvent::Pointer { old, new: mem.as_ptr().addr() },
            ReservationEvent::Capacity { old: 0, new: 3 }
        ]
    );
    events.borrow_mut().clear();
    mem.reserve(3)?;
    assert!(mem.is_empty());
    assert!(events.borrow().is_empty());
    mem.grow_filled(4, 5)?;
    assert_eq!(mem.capacity(), 7);
    assert_eq!(mem[..], [5; 4]);
    assert_eq!(events.borrow().last(), Some(&ReservationEvent::Capacity { old: 3, new: 7 }));
    mem.set_policy(GrowthPolicy::Increment(NonZeroUsize::MAX));
    events.borrow_mut().clear();
    assert!(matches!(mem.reserve(4), Err(Error::CapacityOverflow)));
    assert!(matches!(mem.reserve(usize::MAX), Err(Error::CapacityOverflow)));
    assert!(mem.set_capacity(3).is_err());
    assert!(events.borrow().is_empty());
    mem.shrink_to_fit()?;
    assert_eq!(mem.capacity(), 4);
    mem.set_policy(GrowthPolicy::Exact);
    mem.grow_zeroable(1)?;
    assert_eq!(mem.capacity(), 5);
    assert_eq!(mem[4], 0);
    Ok(())
}

// Models a backend that restores its original capacity at a different address.
struct Recovering(Box<[u8; 1]>);

impl RawMem for Recovering {
    type Item = u8;
    fn allocated(&self) -> &[u8] {
        &self.0[..]
    }
    fn allocated_mut(&mut self) -> &mut [u8] {
        &mut self.0[..]
    }
    unsafe fn grow(
        &mut self,
        _: usize,
        _: impl FnOnce(usize, (&mut [u8], &mut [MaybeUninit<u8>])),
    ) -> Result<&mut [u8]> {
        panic!("reservation should fail first")
    }
    fn shrink(&mut self, _: usize) -> Result<()> {
        unreachable!()
    }
}

impl Resizable for Recovering {
    fn capacity(&self) -> usize {
        1
    }
    fn set_capacity(&mut self, _: usize) -> Result<()> {
        self.0 = self.0.clone();
        Err(Error::CapacityOverflow)
    }
}

#[test]
fn recovery_reports_only_the_move() {
    let events = RefCell::new(Vec::new());
    let mut mem = Growth::new(Recovering(Box::new([9])), GrowthPolicy::Backend, |e| {
        events.borrow_mut().push(e)
    });
    let old = mem.as_ptr().addr();
    assert!(mem.grow_filled(1, 0).is_err());
    assert_eq!(mem[..], [9]);
    assert_eq!(*events.borrow(), [ReservationEvent::Pointer { old, new: mem.as_ptr().addr() }]);
}

#[test]
fn reserve_reuse_and_release_empty_segments() -> Result<()> {
    let calls = RefCell::new(Vec::new());
    let mut mem = Segmented::new(2, |i| {
        if i == 3 {
            return Err(Error::CapacityOverflow);
        }
        calls.borrow_mut().push(i);
        Ok(Global::<u8>::new())
    });
    mem.reserve(5)?;
    assert_eq!((mem.len(), mem.capacity(), mem.chunks().count()), (0, 6, 0));
    assert!(mem.reserve_segments(4).is_err());
    assert!(mem.reserve_segments(usize::MAX).is_err());
    mem.grow_from_slice(b"abcde")?;
    mem.shrink(4)?;
    assert_eq!(mem.chunks_mut().count(), 1);
    mem.grow_from_slice(b"xyz")?;
    assert_eq!(mem.iter().copied().collect::<Vec<_>>(), b"axyz");
    assert_eq!(*calls.borrow(), [0, 1, 2]);
    mem.shrink_to_fit();
    assert_eq!((mem.len(), mem.capacity()), (4, 4));
    mem.clear()?;
    assert_eq!(mem.capacity(), 0);
    Ok(())
}

#[test]
fn shared_capacity_is_visible_to_other_handles() -> Result<()> {
    let mem = Shared::new(Global::<u32>::new());
    let other = mem.clone();
    mem.reserve_exact(4)?;
    other.reserve(5)?;
    assert_eq!((mem.len(), mem.capacity()), (0, 8));
    other.resize(3, 1)?;
    assert!(mem.set_capacity(2).is_err());
    mem.shrink_to_fit()?;
    assert_eq!(other.capacity(), 3);
    assert_eq!(other.read_slice(0, 3)?, [1, 1, 1]);
    Ok(())
}

#[cfg(feature = "async")]
#[tokio::test]
async fn async_capacity_operations_run_in_queue_order() -> Result<()> {
    let mut mem = platform_mem::AsyncMem::new(Global::<u32>::new());
    let (reserve, len, resize, capacity) =
        tokio::join!(biased; mem.reserve_exact(6),mem.len(),mem.resize(2,42),mem.capacity());
    reserve?;
    resize?;
    assert_eq!((len?, capacity?), (0, 6));
    mem.reserve(5).await?;
    assert_eq!(mem.capacity().await?, 12);
    assert!(mem.set_capacity(1).await.is_err());
    mem.shrink_to_fit().await?;
    assert_eq!(mem.capacity().await?, 2);
    assert_eq!(mem.get(1).await?, Some(42));
    mem.shutdown().await?;
    assert!(mem.reserve(1).await.is_err());
    Ok(())
}
