//! The public building blocks of `FileMapped`: stored data, explicit sync and
//! close, and manual remapping.

use {
    platform_mem::{Error, FileMapped, RawMem, Resizable, Result, TempFile, capacity::page_size},
    std::{
        fs,
        io::{ErrorKind, Read, Seek, SeekFrom, Write},
    },
};

fn read_u64s(file: &mut fs::File, count: usize) -> std::io::Result<Vec<u64>> {
    let mut bytes = vec![0; count * 8];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut bytes)?;
    Ok(bytes.chunks_exact(8).map(|chunk| u64::from_ne_bytes(chunk.try_into().unwrap())).collect())
}

#[test]
fn stored_elements_can_be_adopted_before_growth() -> Result<()> {
    let mut file = tempfile::tempfile()?;
    file.write_all(&[1_u64, 2, 3].map(u64::to_ne_bytes).concat())?;

    let mut mem = FileMapped::<u64>::new(file)?;
    assert_eq!(mem.stored_len(), 3);
    assert!(mem.view().is_none());
    assert!(mem.is_empty());
    assert_eq!(mem.adopt_stored()?, [1, 2, 3]);
    assert_eq!(mem.grow_filled(2, 9)?, [9, 9]);
    assert_eq!(mem.stored_len(), 5);
    mem.shrink(4)?;
    assert_eq!(mem.stored_len(), 1);
    Ok(())
}

#[test]
fn sync_and_close_persist_elements() -> Result<()> {
    let file = tempfile::tempfile()?;
    let mut observer = file.try_clone()?;
    let mut mem = FileMapped::<u64>::new(file)?;
    mem.grow_from_slice(&[4, 5, 6])?;
    mem.sync()?;
    assert_eq!(read_u64s(&mut observer, 3)?, [4, 5, 6]);

    mem[1] = 50;
    mem.close()?;
    assert_eq!(read_u64s(&mut observer, 3)?, [4, 50, 6]);
    Ok(())
}

#[test]
fn exchange_close_and_drop_store_the_used_bytes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("exchange.bin");
    let page = page_size();
    let mut mem = FileMapped::<u64>::from_path_for_exchange(&path)?;
    mem.set_capacity(page / size_of::<u64>() + 1)?;
    mem.grow_from_slice(&[1, 2, 0])?;
    assert_eq!(fs::metadata(&path)?.len(), (2 * page) as u64);
    mem.close()?;
    assert_eq!(fs::read(&path)?, [1_u64, 2, 0].map(u64::to_ne_bytes).concat());

    let mut mem = FileMapped::<u64>::open_for_exchange(&path)?;
    assert_eq!(&mem[..], &[1, 2, 0]);
    assert_eq!(fs::metadata(&path)?.len(), page as u64);
    mem.grow_zeroable(page / size_of::<u64>())?;
    assert_eq!(fs::metadata(&path)?.len(), (2 * page) as u64);
    mem.clear()?;
    drop(mem);
    assert!(fs::read(&path)?.is_empty());
    Ok(())
}

#[test]
fn exchange_rejects_partial_elements_and_preserves_a_partly_adopted_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("exchange.bin");
    let mut original = [1_u64, 2, 0].map(u64::to_ne_bytes).concat();
    original.push(0x5a);
    fs::write(&path, &original)?;
    let error = FileMapped::<u64>::open_for_exchange(&path).unwrap_err();
    assert!(matches!(error, Error::System(err) if err.kind() == ErrorKind::InvalidData));
    assert_eq!(fs::read(&path)?, original);

    let mut mem = FileMapped::<u64>::from_path_for_exchange(&path)?.preserving();
    assert_eq!(mem.grow_filled(1, 9)?, [1]);
    let error = mem.adopt_stored().unwrap_err();
    assert!(matches!(error, Error::System(err) if err.kind() == ErrorKind::InvalidData));
    mem.close()?;
    assert_eq!(fs::read(&path)?, original);
    Ok(())
}

#[test]
fn exchange_refuses_to_shorten_a_file_under_an_owned_view() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("exchange.bin");
    let mut mem = FileMapped::<u64>::from_path_for_exchange(&path)?;
    mem.grow_filled(1, 42)?;
    let page = page_size() as u64;
    let view = mem.map(page)?.unwrap();
    assert!(mem.remap(8, 8).is_err());
    assert_eq!(&mem[..], &[42]);
    assert!(mem.close().is_err());
    assert_eq!(fs::metadata(&path)?.len(), page);
    drop(view);
    Ok(())
}

#[test]
fn temp_file_can_be_synced_and_closed() -> Result<()> {
    let mut mem = TempFile::<u8>::new()?;
    mem.grow_filled(3, 1)?;
    mem.sync()?;
    assert_eq!(mem.0.mapped_bytes(), 3);
    Ok(mem.close()?)
}

#[test]
fn remap_reserves_room_for_growth() -> Result<()> {
    let mut mem = FileMapped::<u64>::new(tempfile::tempfile()?)?;
    mem.grow_filled(2, 1)?;
    mem.remap(8192, 8192)?;
    assert_eq!(mem.place().capacity(), 1024);
    assert_eq!(mem.allocated(), [1, 1]);

    let view = mem.place().as_non_null();
    mem.grow_filled(1000, 2)?;
    // The reserved view is reused, so elements do not move.
    assert_eq!(mem.place().as_non_null(), view);
    assert_eq!(mem.mapped_bytes(), 8192);
    assert_eq!(mem[1001], 2);
    Ok(())
}

#[test]
#[should_panic(expected = "the view must cover every initialized element")]
fn remap_refuses_to_cut_initialized_elements() {
    let mut mem = FileMapped::<u64>::new(tempfile::tempfile().unwrap()).unwrap();
    mem.grow_filled(2, 1).unwrap();
    let _ = mem.remap(8, 8);
}

#[test]
#[should_panic(expected = "cannot map 16 bytes of a 8 byte file")]
fn remap_refuses_to_map_past_the_file() {
    let mut mem = FileMapped::<u64>::new(tempfile::tempfile().unwrap()).unwrap();
    let _ = mem.remap(8, 16);
}
