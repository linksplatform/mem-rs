//! Every mmap backend behaves the same: each test runs once per enabled
//! [`Mapper`].

use {
    platform_mem::{
        FileMapped, Mapper, RawMem, Resizable, Result, TempFile, View, VirtualArray, VirtualMem,
        VirtualSlots,
    },
    std::{io, thread},
};

fn grow_shrink_and_reopen<M: Mapper>() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("data.bin");
    {
        let mut mem = FileMapped::<u64, M>::from_path_with_mapper(&path)?;
        mem.grow_with(10_000, || 7)?;
        mem.allocated_mut()[9_999] = 42;
        mem.shrink(5_000)?;
        mem.grow_from_slice(&[1, 2, 3])?;
        assert_eq!(mem.len(), 5_003);
        assert!(format!("{mem:?}").contains(M::NAME));
        mem.close()?;
    }
    let mem = FileMapped::<u64, M>::open_with_mapper(&path)?;
    assert!(mem[..5_000].iter().all(|&x| x == 7));
    assert_eq!(mem[5_000..5_003], [1, 2, 3]);
    Ok(())
}

/// Zeroed regrowth clears values removed by a logical shrink.
fn regrowth_reads_zeros<M: Mapper>() -> Result<()> {
    let mut mem = FileMapped::<u64, M>::with_mapper(tempfile::tempfile()?)?;
    mem.grow_filled(3_000, u64::MAX)?;
    mem.shrink(2_000)?;
    // SAFETY: zeros are a valid `u64`.
    assert_eq!(unsafe { mem.grow_zeroed(2_000) }?, [0; 2_000]);
    assert_eq!(mem[..1_000], [u64::MAX; 1_000]);

    mem.shrink(3_000)?;
    // SAFETY: as above.
    assert!(unsafe { mem.grow_zeroed(5_000) }?.iter().all(|&x| x == 0));

    // The spare capacity was written through the view, so it is zeroed.
    mem.set_capacity(6_000)?;
    let len = mem.len();
    mem.grow_filled(1_000, 9)?;
    mem.shrink(1_000)?;
    assert_eq!(mem.len(), len);
    // SAFETY: as above.
    assert_eq!(unsafe { mem.grow_zeroed(1_000) }?, [0; 1_000]);
    Ok(())
}

/// A reused file keeps its old bytes, which zeroed growth overwrites after
/// they are adopted as stored elements and dropped.
fn reused_file_is_zeroed<M: Mapper>() -> Result<()> {
    let mut file = tempfile::tempfile()?;
    io::Write::write_all(&mut file, &vec![0xAB; 64 * 1024])?;
    let mut mem = FileMapped::<u64, M>::with_mapper(file)?;
    assert_eq!(mem.stored_len(), 8 * 1024);
    // SAFETY: any bytes are a valid `u64`.
    unsafe { mem.grow_assumed(4) }?;
    mem.shrink(4)?;
    // SAFETY: zeros are a valid `u64`.
    assert!(unsafe { mem.grow_zeroed(8 * 1024) }?.iter().all(|&x| x == 0));
    Ok(())
}

fn flushes_and_flushers<M: Mapper>() -> Result<()> {
    let mut mem = TempFile::<u64, M>::with_mapper()?;
    let flusher = mem.flusher();
    // Nothing is mapped yet.
    flusher.flush()?;
    mem.flush_range(..)?;
    mem.grow_filled(1_000, 1)?;
    mem.flush_range(10..20)?;
    mem.flush_range(999..)?;
    // Like slicing, a range past the elements panics.
    let past =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| mem.flush_range(500..1_001)));
    assert!(past.is_err());

    let remote = flusher.clone();
    thread::spawn(move || {
        remote.flush()?;
        remote.flush_async()?;
        remote.sync()
    })
    .join()
    .expect("the flushing thread panicked")?;
    assert!(flusher.is_alive());

    mem.close()?;
    assert!(!flusher.is_alive());
    assert_eq!(flusher.flush().map_err(|error| error.kind()), Err(io::ErrorKind::BrokenPipe));
    Ok(())
}

fn views<M: Mapper>() -> Result<()> {
    assert_eq!(M::map_anon(0).map(drop).map_err(|e| e.kind()), Err(io::ErrorKind::InvalidInput));
    let mut view = M::map_anon(10_000)?;
    assert_eq!(view.len(), 10_000);
    assert!(!view.is_empty());
    assert!(view.as_slice().iter().all(|&byte| byte == 0));
    assert_eq!(view.as_ptr() as usize % platform_mem::capacity::MIN_PAGE_SIZE, 0);
    view.as_mut_slice()[9_999] = 1;
    assert_eq!(view.as_slice()[9_999], 1);

    let file = tempfile::tempfile()?;
    file.set_len(8_192)?;
    // SAFETY: the file is long enough and only used here.
    let mut view = unsafe { M::map_file(&file, 8_192) }?;
    view.as_mut_slice()[5_000] = 3;
    view.flush_range(5_000, 1)?;
    view.flush_range_async(4_096, 4_096)?;
    view.flush_range(8_192, 0)?;
    view.flush_async()?;
    view.flush()?;
    let kind = |result: io::Result<()>| result.map_err(|error| error.kind());
    assert_eq!(kind(view.flush_range(8_000, 193)), Err(io::ErrorKind::InvalidInput));
    assert_eq!(kind(view.flush_range(9_000, 0)), Err(io::ErrorKind::InvalidInput));
    assert_eq!(kind(view.flush_range_async(usize::MAX, 2)), Err(io::ErrorKind::InvalidInput));
    drop(view);
    let mut byte = [0];
    platform_mem::file_array::read_exact_at(&file, &mut byte, 5_000)?;
    assert_eq!(byte, [3]);
    Ok(())
}

/// Mappers that do not extend files refuse to map past the end, instead of
/// creating views that fault.
fn map_past_the_end<M: Mapper>() -> Result<()> {
    let file = tempfile::tempfile()?;
    let mut mem = FileMapped::<u64, M>::with_mapper(file)?;
    let past = mem.map(1 << 20);
    if M::EXTENDS_FILE {
        // SAFETY: the view maps the file from its start.
        unsafe { mem.adopt_view(past?) };
        assert_eq!(mem.mapped_bytes(), 1 << 20);
    } else {
        assert_eq!(past.map(drop).map_err(|e| e.kind()), Err(io::ErrorKind::UnexpectedEof));
    }
    assert!(mem.map(0)?.is_none());
    Ok(())
}

/// Growth while another view of the file exists. Windows refuses to
/// truncate such a file, but extending it works with every mapper.
fn growth_with_another_view<M: Mapper>() -> Result<()> {
    let file = tempfile::tempfile()?;
    file.set_len(4_096)?;
    // SAFETY: the file is long enough, and its prefix stays.
    let blocker = unsafe { M::map_file(&file, 4_096) }?;
    let mut mem = FileMapped::<u64, M>::with_mapper(file)?.preserving();
    // The file holds 512 zeroed elements, which preserving growth adopts.
    assert_eq!(mem.grow_filled(100_000, 5)?.len(), 100_000);
    assert_eq!(mem[..512], [0; 512]);
    assert!(mem[512..].iter().all(|&x| x == 5));
    // Both views show the same file.
    mem.allocated_mut()[0] = 9;
    assert_eq!(blocker.as_slice()[..8], 9_u64.to_ne_bytes());
    drop(blocker);
    mem.grow_filled(10, 6)?;
    assert_eq!(mem[mem.len() - 1], 6);
    Ok(())
}

fn remap_extending<M: Mapper>() -> Result<()> {
    let mut mem = FileMapped::<u64, M>::with_mapper(tempfile::tempfile()?)?;
    mem.grow_filled(100, 1)?;
    let extended = mem.remap_extending(1 << 20);
    if M::EXTENDS_FILE {
        extended?;
        assert_eq!(mem.capacity(), (1 << 20) / 8);
    } else {
        assert!(extended.is_err());
    }
    assert_eq!(mem[..], [1; 100]);
    Ok(())
}

fn virtual_memory<M: Mapper>() -> Result<()> {
    let mut mem = VirtualMem::<u64, M>::with_mapper();
    assert!(mem.view().is_none());
    mem.grow_filled(100_000, 3)?;
    assert!(mem.view().is_some_and(|view| view.len() >= 800_000));
    mem.shrink(99_000)?;
    mem.shrink_to_fit()?;
    assert_eq!(mem[..], [3; 1_000]);
    assert_eq!(mem.capacity(), platform_mem::capacity::page_elements::<u64>(1_000)?);
    mem.shrink(1_000)?;
    mem.shrink_to_fit()?;
    assert!(mem.view().is_none());
    assert!(format!("{mem:?}").contains(M::NAME));
    assert_eq!(VirtualMem::<u64, M>::with_capacity(10)?.capacity() % 512, 0);

    let mut array = VirtualArray::new(VirtualSlots::<u32, M>::with_mapper(1_000)?);
    array.grow_filled(1_000, 2)?;
    assert_eq!(array.iter().sum::<u32>(), 2_000);
    assert!(array.grow_filled(1, 0).is_err());
    let empty = VirtualSlots::<u32, M>::with_mapper(0)?;
    assert!(empty.view().is_none());
    assert_eq!(VirtualArray::new(empty).allocated(), []);
    Ok(())
}

/// Data written with one mapper reads the same with another.
fn interchangeable<A: Mapper, B: Mapper>() -> Result<()> {
    let file = tempfile::tempfile()?;
    let reopened = file.try_clone()?;
    let mut mem = FileMapped::<u32, A>::with_mapper(file)?;
    mem.grow_with(3_000, || 0xC0FFEE)?;
    mem.sync()?;
    drop(mem);
    let mem = FileMapped::<u32, B>::with_mapper(reopened)?;
    let mut mem = mem;
    mem.adopt_stored()?;
    assert!(mem.len() >= 3_000);
    assert_eq!(mem[..3_000], [0xC0FFEE; 3_000]);
    Ok(())
}

fn file_follows_the_capacity<M: Mapper>() -> Result<()> {
    let file = tempfile::tempfile()?;
    let observer = file.try_clone()?;
    let mut mem = FileMapped::<u8, M>::with_mapper(file)?;
    mem.grow_filled(10_000, 1)?;
    mem.set_capacity(12_000)?;
    let view = mem.place().as_non_null();
    mem.shrink(0)?;
    assert_eq!(mem.place().as_non_null(), view);
    assert_eq!(mem.len(), 10_000);
    assert_eq!(mem.capacity(), 12_000);
    mem.shrink(10_000)?;
    assert_eq!(mem.capacity(), 12_000);
    assert_eq!(observer.metadata()?.len(), 12_000);
    mem.shrink_to_fit()?;
    assert_eq!(mem.capacity(), 0);
    assert_eq!(observer.metadata()?.len(), FileMapped::<u8, M>::MIN_FILE_SIZE);
    mem.grow_filled(5, 1)?;
    assert_eq!(mem.allocated(), [1; 5]);
    Ok(())
}

macro_rules! for_each_mapper {
    ($($mapper:ident: $ty:ty, $cfg:meta;)*) => {$(
        #[$cfg]
        mod $mapper {
            use super::*;

            #[test]
            fn grow_shrink_and_reopen() -> Result<()> {
                super::grow_shrink_and_reopen::<$ty>()
            }

            #[test]
            fn regrowth_reads_zeros() -> Result<()> {
                super::regrowth_reads_zeros::<$ty>()
            }

            #[test]
            fn reused_file_is_zeroed() -> Result<()> {
                super::reused_file_is_zeroed::<$ty>()
            }

            #[test]
            fn flushes_and_flushers() -> Result<()> {
                super::flushes_and_flushers::<$ty>()
            }

            #[test]
            fn views() -> Result<()> {
                super::views::<$ty>()
            }

            #[test]
            fn map_past_the_end() -> Result<()> {
                super::map_past_the_end::<$ty>()
            }

            #[test]
            fn growth_with_another_view() -> Result<()> {
                super::growth_with_another_view::<$ty>()
            }

            #[test]
            fn remap_extending() -> Result<()> {
                super::remap_extending::<$ty>()
            }

            #[test]
            fn virtual_memory() -> Result<()> {
                super::virtual_memory::<$ty>()
            }

            #[test]
            fn interchangeable_with_native() -> Result<()> {
                super::interchangeable::<$ty, platform_mem::map::Native>()?;
                super::interchangeable::<platform_mem::map::Native, $ty>()
            }

            #[test]
            fn file_follows_the_capacity() -> Result<()> {
                super::file_follows_the_capacity::<$ty>()
            }
        }
    )*};
}

for_each_mapper! {
    native: platform_mem::map::Native, cfg(all());
    memmap2: platform_mem::map::Memmap2, cfg(feature = "memmap2");
    mmap_rs: platform_mem::map::MmapRs, cfg(feature = "mmap-rs");
}

#[test]
fn default_mapper_is_the_first_enabled() {
    let expected = if cfg!(feature = "memmap2") {
        "memmap2"
    } else if cfg!(feature = "mmap-rs") {
        "mmap-rs"
    } else {
        "native"
    };
    assert_eq!(<platform_mem::DefaultMapper as Mapper>::NAME, expected);
}
