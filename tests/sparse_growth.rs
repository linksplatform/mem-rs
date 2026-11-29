//! File-backed growth should leave known-zero pages sparse.

#![cfg(all(target_os = "linux", not(miri)))]

use platform_mem::{ErasedMem, FileMapped, RawMem, Resizable, Result, TempFile};
use std::{fs::File, os::unix::fs::MetadataExt};

type Record = [u32; 8];
const RECORDS: usize = 1 << 20;
const WRITTEN: usize = 1_000;
const LOGICAL_BYTES: u64 = 32 * 1024 * 1024;

fn assert_sparse(file: &File) -> Result<()> {
    let metadata = file.metadata()?;
    let allocated = metadata.blocks() * 512;
    assert_eq!(metadata.len(), LOGICAL_BYTES);
    assert!(allocated < 1024 * 1024, "allocated {allocated} bytes for a 32 MiB file");
    Ok(())
}

fn write_first_records(mut mem: impl RawMem<Item = Record>) -> Result<()> {
    let grown = mem.grow_zeroable(RECORDS)?;
    assert_eq!(grown[RECORDS - 1], [0; 8]);
    grown[..WRITTEN].fill([42; 8]);
    Ok(())
}

#[test]
fn direct_growth_and_reopen_stay_sparse() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("records");
    let mut mem = FileMapped::<Record>::from_path(&path)?;
    write_first_records(&mut mem)?;
    mem.close()?;
    let file = File::open(&path)?;
    assert_sparse(&file)?;

    let mut reopened = FileMapped::<Record>::from_path(&path)?;
    assert_eq!(reopened.grow_zeroable(500)?, [[42; 8]; 500]);
    let grown = reopened.grow_zeroable(RECORDS - 500)?;
    assert_eq!(grown[..500], [[42; 8]; 500]);
    assert_eq!(grown[500], [0; 8]);
    assert_eq!(grown.last(), Some(&[0; 8]));
    reopened.sync()?;
    assert_sparse(&file)
}

#[test]
fn zeroed_growth_after_reserving_stays_sparse() -> Result<()> {
    let file = tempfile::tempfile()?;
    let mut mem = FileMapped::<Record>::new(file.try_clone()?)?;
    mem.set_capacity(RECORDS)?;
    write_first_records(&mut mem)?;
    mem.sync()?;
    assert_sparse(&file)
}

#[test]
fn temporary_and_erased_backends_forward_sparse_growth() -> Result<()> {
    let file = tempfile::tempfile()?;
    let mut mem = TempFile::<Record>::from_temp(file.try_clone())?;
    write_first_records(&mut mem as &mut dyn ErasedMem<Item = Record>)?;
    mem.sync()?;
    assert_sparse(&file)?;

    let file = tempfile::tempfile()?;
    let mem = FileMapped::<Record>::new(file.try_clone()?)?;
    let erased: Box<dyn ErasedMem<Item = Record> + Send> = Box::new(mem);
    write_first_records(erased)?;
    assert_sparse(&file)
}
