//! Reproduce issue #36 with doublets 0.21.0 and the local platform-mem package.

use doublets::{
    Doublets,
    mem::{FileMapped, RawMem, Result as MemResult},
    unit::{LinkPart, Store},
};
use std::mem::MaybeUninit;

struct LinkFile(FileMapped<LinkPart<u32>>);

impl RawMem for LinkFile {
    type Item = LinkPart<u32>;

    fn allocated(&self) -> &[Self::Item] {
        self.0.allocated()
    }

    fn allocated_mut(&mut self) -> &mut [Self::Item] {
        self.0.allocated_mut()
    }

    unsafe fn grow(
        &mut self,
        addition: usize,
        fill: impl FnOnce(usize, (&mut [Self::Item], &mut [MaybeUninit<Self::Item>])),
    ) -> MemResult<&mut [Self::Item]> {
        let stored = self.0.stored_len().saturating_sub(self.0.len()).min(addition);
        // SAFETY: doublets 0.21.0 defines LinkPart<u32> as a repr(C) struct of
        // eight u32 fields, so every complete stored record is valid. The
        // caller must initialize the remaining slots.
        unsafe { self.0.grow(addition, |_, region| fill(stored, region)) }
    }

    fn shrink(&mut self, count: usize) -> MemResult<()> {
        self.0.shrink(count)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("persistent.doublets");
    let open = || -> Result<Store<u32, LinkFile>, Box<dyn std::error::Error>> {
        let mem = LinkFile(FileMapped::from_path(&path)?);
        Ok(Store::new(mem)?)
    };
    let (a, b, first, second) = {
        let mut store = open()?;
        let a = store.create_link(0, 0)?;
        let b = store.create_link(a, a)?;
        assert_eq!(store.count(), 2);
        println!("wrote count={}", store.count());
        (a, b, store.get_link(a), store.get_link(b))
    };

    {
        let mut store = open()?;
        println!("reopened count={}", store.count());
        assert_eq!(store.count(), 2);
        assert_eq!(store.get_link(a), first);
        assert_eq!(store.get_link(b), second);
        store.create_link(a, b)?;
        assert_eq!(store.count(), 3);
    }

    let store = open()?;
    assert_eq!(store.count(), 3);
    assert_eq!(store.get_link(a), first);
    assert_eq!(store.get_link(b), second);
    println!("reopened after append count={}", store.count());
    Ok(())
}
