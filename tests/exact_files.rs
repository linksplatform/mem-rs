use platform_mem::{FixedFile, Mapper, RawMem, ReadOnlyFile, Result, TempFile, map::Native};
use std::{
    fs, io, thread,
    time::{Duration, Instant},
};

#[test]
fn restricted_read_only_and_empty() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("data");
    for bytes in [&[][..], &[1, 2, 3, 4, 5]] {
        fs::write(&path, bytes)?;
        let original = fs::metadata(&path)?.permissions();
        let mut restricted = original.clone();
        restricted.set_readonly(true);
        fs::set_permissions(&path, restricted)?;
        // SAFETY: the private file is unchanged while mapped.
        let view = unsafe { ReadOnlyFile::<u32>::open(&path)? };
        assert_eq!(view.bytes(), bytes);
        assert_eq!(view.len(), bytes.len() / 4);
        if !view.is_empty() {
            assert_eq!(view[0].to_ne_bytes(), [1, 2, 3, 4]);
        }
        drop(view);
        fs::set_permissions(&path, original)?;
        assert_eq!(fs::read(&path)?, bytes);
    }
    Ok(())
}

fn fixed<M: Mapper>() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("data");
    for bytes in [&[][..], &[1, 2, 3]] {
        fs::write(&path, bytes)?;
        // SAFETY: the private file is used only through this view.
        let mut view = unsafe { FixedFile::<u16, M>::open_with_mapper(&path)? };
        assert_eq!(view.len(), bytes.len() / 2);
        assert!(view.grow_filled(1, 0).is_err());
        if !view.is_empty() {
            assert!(view.shrink(1).is_err());
            view[0] = u16::from_ne_bytes([4, 5]);
        }
        view.flusher().sync()?;
        drop(view);
        assert_eq!(fs::read(&path)?, if bytes.is_empty() { &[][..] } else { &[4, 5, 3] });
    }
    Ok(())
}

#[test]
fn fixed_all_mappers() -> Result<()> {
    fixed::<Native>()?;
    #[cfg(feature = "memmap2")]
    fixed::<platform_mem::map::Memmap2>()?;
    #[cfg(feature = "mmap-rs")]
    fixed::<platform_mem::map::MmapRs>()?;
    Ok(())
}

#[test]
fn periodic_sync_cancels_and_reports_worker_failure() -> Result<()> {
    let mem = TempFile::<u8>::new()?;
    let flusher = mem.flusher();
    assert!(flusher.periodic_sync(Duration::ZERO).is_err());
    let start = Instant::now();
    flusher.periodic_sync(Duration::from_secs(20))?.stop()?;
    assert!(start.elapsed() < Duration::from_secs(5));
    let task = flusher.periodic_sync(Duration::from_millis(1))?;
    drop(mem);
    let start = Instant::now();
    while !task.is_finished() && start.elapsed() < Duration::from_secs(5) {
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(task.stop().unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    Ok(())
}
