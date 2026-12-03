//! File-backed growth should leave known-zero pages sparse.

#![cfg(all(any(target_os = "linux", windows), not(miri)))]

use platform_mem::{ErasedMem, FileMapped, RawMem, Resizable, Result, TempFile};
use std::{fs::File, path::Path};

type Record = [u32; 8];
const RECORDS: usize = 1 << 20;
const WRITTEN: usize = 1_000;
const LOGICAL_BYTES: u64 = 32 * 1024 * 1024;

fn assert_sparse(path: &Path) -> Result<()> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    assert_eq!(metadata.len(), LOGICAL_BYTES);
    #[cfg(target_os = "linux")]
    let allocated = std::os::unix::fs::MetadataExt::blocks(&metadata) * 512;
    #[cfg(windows)]
    let Some(allocated) = windows_allocated_bytes(&file, path)? else {
        return Ok(());
    };
    assert!(allocated < 1024 * 1024, "allocated {allocated} bytes for a 32 MiB file");
    Ok(())
}

#[cfg(windows)]
fn windows_allocated_bytes(file: &File, path: &Path) -> Result<Option<u64>> {
    use std::{
        io,
        os::windows::{ffi::OsStrExt, io::AsRawHandle},
        ptr,
    };
    use windows_sys::Win32::{
        Storage::FileSystem::{GetCompressedFileSizeW, GetVolumeInformationByHandleW},
        System::SystemServices::FILE_SUPPORTS_SPARSE_FILES,
    };

    let mut flags = 0;
    // SAFETY: `file` is live and only the flags output is requested.
    let result = unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle(),
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut flags,
            ptr::null_mut(),
            0,
        )
    };
    if result == 0 {
        return Err(io::Error::last_os_error().into());
    }
    if flags & FILE_SUPPORTS_SPARSE_FILES == 0 {
        eprintln!("the test volume does not support sparse files");
        return Ok(None);
    }

    let wide_path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `wide_path` is a NUL-terminated path. The file is only 32 MiB,
    // so the high word is unnecessary and u32::MAX can only mean failure.
    let allocated = unsafe { GetCompressedFileSizeW(wide_path.as_ptr(), ptr::null_mut()) };
    if allocated == u32::MAX {
        return Err(io::Error::last_os_error().into());
    }
    Ok(Some(u64::from(allocated)))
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
    assert_sparse(&path)?;

    let reopened = FileMapped::<Record>::open(&path)?;
    assert_eq!(reopened.len(), RECORDS);
    assert!(reopened[..WRITTEN].iter().all(|record| *record == [42; 8]));
    assert!(reopened[WRITTEN..].iter().all(|record| *record == [0; 8]));
    reopened.sync()?;
    drop(reopened);
    assert_sparse(&path)?;

    // Staged preserving growth adopts the records instead of zeroing them.
    let mut reopened = FileMapped::<Record>::from_path(&path)?.preserving();
    assert_eq!(reopened.grow_zeroable(500)?, [[42; 8]; 500]);
    let grown = reopened.grow_zeroable(RECORDS - 500)?;
    assert_eq!(grown[..WRITTEN - 500], [[42; 8]; WRITTEN - 500]);
    assert!(grown[WRITTEN - 500..].iter().all(|record| *record == [0; 8]));
    reopened.sync()?;
    assert_sparse(&path)
}

#[test]
fn zeroed_growth_after_reserving_stays_sparse() -> Result<()> {
    let file = tempfile::NamedTempFile::new()?;
    #[cfg(target_os = "linux")]
    let handle = file.reopen()?;
    #[cfg(windows)]
    let handle = {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OVERLAPPED;

        File::options()
            .read(true)
            .write(true)
            .custom_flags(FILE_FLAG_OVERLAPPED)
            .open(file.path())?
    };
    let mut mem = FileMapped::<Record>::new(handle)?;
    mem.set_capacity(RECORDS)?;
    mem.grow_zeroable(WRITTEN)?.fill([42; 8]);
    let tail = mem.grow_zeroable(RECORDS - WRITTEN)?;
    assert!(tail.iter().all(|record| *record == [0; 8]));
    assert!(mem[..WRITTEN].iter().all(|record| *record == [42; 8]));
    mem.close()?;
    assert_sparse(file.path())
}

#[test]
fn temporary_and_erased_backends_forward_sparse_growth() -> Result<()> {
    let file = tempfile::NamedTempFile::new()?;
    let mut mem = TempFile::<Record>::from_temp(file.reopen())?;
    write_first_records(&mut mem as &mut dyn ErasedMem<Item = Record>)?;
    mem.sync()?;
    assert_sparse(file.path())?;

    let file = tempfile::NamedTempFile::new()?;
    let mem = FileMapped::<Record>::new(file.reopen()?)?;
    let erased: Box<dyn ErasedMem<Item = Record> + Send> = Box::new(mem);
    write_first_records(erased)?;
    assert_sparse(file.path())
}
