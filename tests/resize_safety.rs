//! Regression tests for failed file resizes and interrupted destruction.

use platform_mem::{FileMapped, Global, RawMem, Result};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Value(usize);

impl Drop for Value {
    fn drop(&mut self) {}
}

#[cfg(target_os = "linux")]
#[test]
fn failed_extension_keeps_the_old_view() -> Result<()> {
    use std::{env, process::Command};

    const CHILD: &str = "PLATFORM_MEM_TEST_FILE_SIZE_LIMIT";
    if env::var_os(CHILD).is_none() {
        // The file-size limit, signal handling and core-dump limit apply only to the child.
        let output = Command::new("sh")
            .args(["-c", "ulimit -c 0 && ulimit -f 32 && trap '' XFSZ && exec \"$@\"", "sh"])
            .arg(env::current_exe()?)
            .args(["--exact", "failed_extension_keeps_the_old_view", "--nocapture"])
            .env(CHILD, "1")
            .output()?;
        assert!(
            output.status.success(),
            "{}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return Ok(());
    }

    let mut mem = FileMapped::<Value>::new(tempfile::tempfile()?)?;
    mem.grow_with(2, || Value(42))?;
    let result = mem.grow_with(16_384, || panic!("failed growth must skip initialization"));
    assert!(matches!(result, Err(platform_mem::Error::System(err))
        if err.raw_os_error() == Some(libc::EFBIG)));
    assert_eq!(mem.allocated().len(), 2);
    assert_eq!(mem.allocated()[0].0, 42);
    mem.allocated_mut()[0].0 = 7;
    mem.grow_with(1, || Value(19))?;
    assert_eq!(mem.allocated().iter().map(|value| value.0).collect::<Vec<_>>(), [7, 42, 19]);
    Ok(())
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn failed_truncation_leaves_a_writable_prefix() -> Result<()> {
    use std::fs::File;

    #[cfg(target_os = "linux")]
    let (file, blocker) = {
        use std::os::fd::{AsRawFd, FromRawFd};

        // An fd sealed against shrinking can still be mapped, written to, and extended.
        let fd = unsafe { libc::memfd_create(c"resize-safety".as_ptr(), libc::MFD_ALLOW_SEALING) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let file = unsafe { File::from_raw_fd(fd) };
        assert_eq!(unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, libc::F_SEAL_SHRINK) }, 0);
        (file, ())
    };
    #[cfg(windows)]
    let (file, blocker) = {
        let file: File = tempfile::tempfile()?;
        file.set_len(4096)?;
        // A second view of the same file prevents truncation on Windows.
        let blocker = unsafe { memmap2::MmapOptions::new().map(&file)? };
        // Use bytes in the pre-existing file that are valid u64s when mapped.
        (file, blocker)
    };

    let mut mem = FileMapped::<u64>::new(file)?;
    // Initialize the prefix explicitly because the Windows test pre-sizes the file.
    mem.grow_filled(4, 42)?;
    mem.allocated_mut().copy_from_slice(&[42, 42, 42, 42]);

    assert!(matches!(mem.shrink(2), Err(platform_mem::Error::System(_))));
    assert_eq!(&mem.allocated()[..2], &[42; 2]);
    mem.allocated_mut()[1] = 7;
    #[cfg(windows)]
    drop(blocker);
    #[cfg(target_os = "linux")]
    let () = blocker;
    assert_eq!(mem.grow_filled(2, 19)?, &[19; 2]);
    assert_eq!(&mem.allocated()[..2], &[42, 7]);
    Ok(())
}

#[test]
fn shrink_to_empty_truncates_and_can_grow_again() -> Result<()> {
    let file = tempfile::tempfile()?;
    let observer = file.try_clone()?;
    let mut mem = FileMapped::new(file)?;
    mem.grow_with(1024, || Value(42))?;
    mem.shrink(1023)?;
    assert_eq!(observer.metadata()?.len(), size_of::<Value>() as u64);
    assert_eq!(mem.allocated()[0].0, 42);

    mem.shrink(1)?;
    assert!(mem.allocated().is_empty());
    assert_eq!(observer.metadata()?.len(), 0);
    assert_eq!(mem.grow_with(2, || Value(19))?[0].0, 19);
    Ok(())
}

struct DropOnce<'a> {
    id: usize,
    drops: &'a [AtomicUsize; 5],
}

impl Drop for DropOnce<'_> {
    fn drop(&mut self) {
        let previous = self.drops[self.id].fetch_add(1, Relaxed);
        if self.id == 2 && previous == 0 {
            panic!("tail destructor");
        }
    }
}

fn check_panicking_tail<'a>(mut mem: impl RawMem<Item = DropOnce<'a>>, drops: &'a [AtomicUsize; 5]) -> Result<()> {
    let mut id = 0;
    mem.grow_with(4, || {
        let value = DropOnce { id, drops };
        id += 1;
        value
    })?;

    let panic = catch_unwind(AssertUnwindSafe(|| mem.shrink(2)));
    assert!(panic.is_err());
    assert_eq!(mem.allocated().iter().map(|value| value.id).collect::<Vec<_>>(), [0, 1]);
    mem.grow_with(1, || DropOnce { id: 4, drops })?;
    assert_eq!(mem.allocated()[2].id, 4);
    drop(mem);
    assert_eq!(drops.each_ref().map(|count| count.load(Relaxed)), [1; 5]);
    Ok(())
}

#[test]
fn file_mapping_drops_each_value_once_after_tail_panics() -> Result<()> {
    let drops = Default::default();
    check_panicking_tail(FileMapped::new(tempfile::tempfile()?)?, &drops)
}

#[test]
fn allocator_drops_each_value_once_after_tail_panics() -> Result<()> {
    let drops = Default::default();
    check_panicking_tail(Global::new(), &drops)
}
