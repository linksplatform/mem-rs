//! Reproduce issue #36 with doublets 0.21.0 and the local platform-mem package.

use doublets::{
    Doublets,
    mem::FileMapped,
    unit::{LinkPart, Store},
};
use std::path::Path;

type LinkStore = Store<u32, FileMapped<LinkPart<u32>>>;

/// Doublets grows its memory in stages, so the mapping must adopt the stored
/// records as growth reaches them instead of initializing them again.
fn open(path: &Path) -> Result<LinkStore, Box<dyn std::error::Error>> {
    let mem = FileMapped::<LinkPart<u32>>::from_path(path)?;
    // SAFETY: doublets 0.21.0 defines `LinkPart<u32>` as a `repr(C)` struct
    // of eight `u32` fields, so any complete stored record is valid.
    let mem = unsafe { mem.preserving_unchecked() };
    Ok(LinkStore::new(mem)?)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("persistent.doublets");
    let (a, b, first, second) = {
        let mut store = open(&path)?;
        let a = store.create_link(0, 0)?;
        let b = store.create_link(a, a)?;
        assert_eq!(store.count(), 2);
        println!("wrote count={}", store.count());
        (a, b, store.get_link(a), store.get_link(b))
    };

    {
        let mut store = open(&path)?;
        println!("reopened count={}", store.count());
        assert_eq!(store.count(), 2);
        assert_eq!(store.get_link(a), first);
        assert_eq!(store.get_link(b), second);
        store.create_link(a, b)?;
        assert_eq!(store.count(), 3);
    }

    let store = open(&path)?;
    assert_eq!(store.count(), 3);
    assert_eq!(store.get_link(a), first);
    assert_eq!(store.get_link(b), second);
    println!("reopened after append count={}", store.count());
    Ok(())
}
