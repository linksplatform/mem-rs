//! The public building blocks of `FileMapped`: stored data, explicit sync and
//! close, and manual remapping.

use {
    platform_mem::{Error, FileMapped, RawMem, Resizable, Result, TempFile, View, capacity},
    std::{
        fs,
        io::{self, Read, Seek, SeekFrom, Write},
    },
};

fn read_u64s(file: &mut fs::File, count: usize) -> std::io::Result<Vec<u64>> {
    let mut bytes = vec![0; count * 8];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut bytes)?;
    Ok(bytes.chunks_exact(8).map(|chunk| u64::from_ne_bytes(chunk.try_into().unwrap())).collect())
}

#[test]
fn stored_elements_are_adopted_on_growth() -> Result<()> {
    let mut file = tempfile::tempfile()?;
    file.write_all(&[1_u64, 2, 3].map(u64::to_ne_bytes).concat())?;

    let mut mem = FileMapped::<u64>::new(file)?;
    assert_eq!(mem.stored_len(), 3);
    assert!(mem.view().is_none());
    assert_eq!(mem.grow_filled(5, 9)?, [1, 2, 3, 9, 9]);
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
    assert_eq!(observer.metadata()?.len(), 24);
    assert_eq!(read_u64s(&mut observer, 3)?, [4, 50, 6]);
    Ok(())
}

#[test]
fn drop_trims_spare_pages_and_open_reconstructs_the_exact_length() -> Result<()> {
    let path = tempfile::NamedTempFile::new()?.into_temp_path();
    let page = capacity::page_size();
    let count = page / 8 + 1;
    {
        let mut mem = FileMapped::<u64>::from_path(&path)?;
        mem.grow_filled(count, 42)?;
        mem[count - 1] = 0;
        assert_eq!(fs::metadata(&path)?.len(), (2 * page) as u64);
        mem.set_capacity(count + page)?;
    }
    assert_eq!(fs::metadata(&path)?.len(), (count * 8) as u64);
    let mem = FileMapped::<u64>::open(&path)?;
    assert_eq!(mem.len(), count);
    assert_eq!(mem[..count - 1], vec![42; count - 1]);
    assert_eq!(mem[count - 1], 0);
    Ok(())
}

#[test]
fn closing_a_partial_view_preserves_unadopted_bytes() -> Result<()> {
    let path = tempfile::NamedTempFile::new()?.into_temp_path();
    let data = [4_u64, 5, 6].map(u64::to_ne_bytes).concat();
    fs::write(&path, &data)?;
    let mut mem = FileMapped::<u64>::from_path(&path)?;
    assert_eq!(mem.grow_filled(1, 0)?, [4]);
    mem.close()?;
    assert_eq!(fs::read(&path)?, data);
    Ok(())
}

#[test]
fn typed_adoption_rejects_partial_elements_without_changing_the_file() -> Result<()> {
    let path = tempfile::NamedTempFile::new()?.into_temp_path();
    let mut data = [4_u64, 5, 6].map(u64::to_ne_bytes).concat();
    data.extend([0xA5, 0x5A]);
    fs::write(&path, &data)?;
    assert!(matches!(FileMapped::<u64>::open(&path), Err(Error::System(error))
        if error.kind() == io::ErrorKind::InvalidData));
    assert_eq!(fs::read(&path)?, data);

    let mut mem = FileMapped::<u64>::from_path(&path)?;
    assert!(matches!(mem.adopt_stored(), Err(Error::System(error))
        if error.kind() == io::ErrorKind::InvalidData));
    drop(mem);
    assert_eq!(fs::read(&path)?, data);
    Ok(())
}

#[test]
fn close_cannot_truncate_under_an_owned_view() -> Result<()> {
    let path = tempfile::NamedTempFile::new()?.into_temp_path();
    let mut mem = FileMapped::<u8>::from_path(&path)?;
    let page = capacity::page_size();
    mem.set_capacity(2 * page)?;
    mem.grow_filled(3, 42)?;
    let view = mem.map((2 * page) as u64)?.unwrap();
    assert!(mem.close().is_err());
    assert_eq!(fs::metadata(&path)?.len(), (2 * page) as u64);
    assert_eq!(View::as_slice(&view)[page], 0);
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
