//! `Shared` memory between threads, over every kind of backend.

use {
    platform_mem::{Error, FileMapped, Global, RawMem, Resizable, Shared, VirtualMem},
    std::{panic, thread},
};

fn writers_and_readers<M>(mem: M) -> platform_mem::Result<()>
where
    M: RawMem<Item = u64> + Send + Sync + 'static,
{
    let mem = Shared::new(mem);
    let writers: Vec<_> = (0..8_u64)
        .map(|i| {
            let mem = mem.clone();
            thread::spawn(move || {
                for _ in 0..10 {
                    mem.grow_filled(100, i)?;
                }
                Ok::<_, platform_mem::Error>(())
            })
        })
        .collect();
    let readers: Vec<_> = (0..4)
        .map(|_| {
            let mem = mem.clone();
            thread::spawn(move || {
                for _ in 0..100 {
                    // A reader never sees a half-grown memory.
                    assert_eq!(mem.len() % 100, 0);
                    assert!(mem.with(|mem| {
                        mem.allocated()
                            .chunks(100)
                            .all(|chunk| chunk.iter().all(|&x| x == chunk[0]))
                    }));
                }
            })
        })
        .collect();
    for writer in writers {
        writer.join().unwrap()?;
    }
    for reader in readers {
        reader.join().unwrap();
    }
    assert_eq!(mem.len(), 8_000);
    assert_eq!(mem.read().allocated().iter().sum::<u64>(), 1_000 * (0..8).sum::<u64>());
    Ok(())
}

#[test]
fn threads_share_every_backend() -> platform_mem::Result<()> {
    writers_and_readers(Global::new())?;
    writers_and_readers(VirtualMem::new())?;
    writers_and_readers(FileMapped::new(tempfile::tempfile()?)?)?;
    writers_and_readers(platform_mem::TempFile::new()?)
}

#[test]
fn elements_and_slices() -> platform_mem::Result<()> {
    let mem = Shared::new(Global::<u32>::new());
    assert!(mem.is_empty());
    assert_eq!(mem.grow_from_slice(&[1, 2, 3])?, 3);
    assert_eq!(mem.grow_filled(2, 9)?, 5);
    assert_eq!(mem.get(1), Some(2));
    assert_eq!(mem.get(5), None);
    assert_eq!(mem.set(0, 7), Ok(1));
    assert_eq!(mem.set(5, 8), Err(8));
    mem.write_slice(3, &[4, 5])?;
    assert_eq!(mem.read_slice(0, 5)?, [7, 2, 3, 4, 5]);
    assert!(matches!(mem.read_slice(4, 2), Err(Error::OutOfBounds { index: 5, len: 5 })));
    assert!(matches!(
        mem.read_slice(usize::MAX, 2),
        Err(Error::OutOfBounds { index: usize::MAX, len: 5 })
    ));
    assert!(matches!(
        mem.write_slice(4, &[1, 2]),
        Err(Error::OverGrow { to_grow: 2, available: 1 })
    ));
    assert_eq!(mem.read_slice(3, 2)?, [4, 5]);
    mem.shrink(2)?;
    assert_eq!(mem.with(|mem| mem.to_vec()), [7, 2, 3]);
    // Like `RawMem::shrink`, shrinking past the length panics, and the
    // lock stays usable.
    assert!(panic::catch_unwind(|| mem.shrink(4)).is_err());
    assert_eq!(mem.len(), 3);
    mem.with_mut(|mem| mem.set_capacity(3))?;
    assert_eq!(mem.with(Resizable::capacity), 3);
    Ok(())
}

#[test]
fn locks_and_handles() {
    let mem = Shared::<Global<u8>>::default();
    let read = mem.read();
    assert!(mem.try_read().is_some());
    assert!(mem.try_write().is_none());
    assert!(format!("{mem:?}").contains("Global"));
    drop(read);
    let write = mem.write();
    assert!(mem.try_read().is_none());
    assert!(format!("{mem:?}").contains("<locked>"));
    drop(write);

    let weak = mem.downgrade();
    assert!(format!("{weak:?}").contains("alive: true"));
    let other = weak.upgrade().unwrap();
    assert_eq!(mem.handles(), 2);
    let mem = mem.into_inner().unwrap_err();
    drop(other);
    assert!(mem.into_inner().is_ok());
    assert!(weak.upgrade().is_none());
    assert!(format!("{weak:?}").contains("alive: false"));
}

#[test]
fn a_panicking_writer_does_not_poison() {
    let mem = Shared::from(Global::<u8>::new());
    let other = mem.clone();
    let panicked = thread::spawn(move || {
        other.with_mut(|mem| {
            mem.grow_filled(3, 1).unwrap();
            panic!("a writer panics");
        });
    })
    .join();
    assert!(panicked.is_err());
    assert_eq!(mem.len(), 3);
    assert!(mem.try_write().is_some());
    assert!(mem.try_read().is_some());
    assert_eq!(mem.grow_filled(1, 2).unwrap(), 4);
    let caught = panic::catch_unwind(|| mem.with(|_| panic!("a reader panics")));
    assert!(caught.is_err());
    assert_eq!(mem.into_inner().unwrap()[..], [1, 1, 1, 2]);
}
