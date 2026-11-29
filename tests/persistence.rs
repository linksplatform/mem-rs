//! Regression tests for explicitly adopting and extending stored file data.

use platform_mem::{ErasedMem, FileMapped, RawMem, Resizable, Result, View};

#[test]
fn grow_filled_appends_after_open_adopts_stored_data() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("filled.bin");
    {
        let mut mem = FileMapped::<u32>::from_path(&path)?;
        mem.grow_filled(3, 42)?;
        mem.allocated_mut()[1] = 123;
    }

    let mut mem = FileMapped::<u32>::open(&path)?;
    assert_eq!(mem.grow_filled(3, 99)?, &[99; 3]);
    assert_eq!(&mem.allocated()[..3], &[42, 123, 42]);
    Ok(())
}

#[test]
fn grow_zeroed_appends_after_open_adopts_stored_data() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("zeroed.bin");
    {
        let mut mem = FileMapped::<u32>::from_path(&path)?;
        mem.grow_from_slice(&[42, 123, 42])?;
    }

    let mut mem = FileMapped::<u32>::open(&path)?;
    // SAFETY: every u32 bit pattern, including zero, is valid.
    assert_eq!(unsafe { mem.grow_zeroed(3)? }, &[0; 3]);
    assert_eq!(&mem.allocated()[..3], &[42, 123, 42]);
    Ok(())
}

#[test]
fn grow_filled_initializes_only_the_new_tail() -> Result<()> {
    // Include a short file extended by FileMapped::new and files spanning a page.
    for count in [3, 1024, 1025] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("filled-tail.bin");
        let bytes = 42u32.to_ne_bytes().repeat(count);
        std::fs::write(&path, bytes)?;

        let mut mem = FileMapped::<u32>::from_path(&path)?;
        assert_eq!(mem.adopt_stored()?, vec![42; count]);
        assert_eq!(mem.grow_filled(5, 99)?, &[99; 5]);
        assert_eq!(&mem.allocated()[..count], vec![42; count]);
    }
    Ok(())
}

#[test]
fn grow_zeroed_initializes_only_the_new_tail() -> Result<()> {
    for count in [3, 1024, 1025] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("zeroed-tail.bin");
        std::fs::write(&path, 42u32.to_ne_bytes().repeat(count))?;

        let mut mem = FileMapped::<u32>::from_path(&path)?;
        assert_eq!(mem.adopt_stored()?, vec![42; count]);
        // SAFETY: u32 permits zero initialization.
        assert_eq!(unsafe { mem.grow_zeroed(5)? }, &[0; 5]);
        assert_eq!(&mem.allocated()[..count], vec![42; count]);
    }
    Ok(())
}

#[test]
fn adoption_after_growth_preserves_the_remaining_stored_data() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("repeated.bin");
    {
        let mut mem = FileMapped::<u32>::from_path(&path)?;
        mem.grow_filled(1024, 42)?;
    }

    let mut mem = FileMapped::<u32>::from_path(&path)?;
    assert_eq!(mem.grow_filled(400, 99)?, &[99; 400]);
    assert_eq!(mem.adopt_stored()?, &[42; 624]);
    assert!(mem.adopt_stored()?.is_empty());
    assert_eq!(mem.grow_filled(5, 99)?, &[99; 5]);
    assert_eq!(&mem.allocated()[..400], &[99; 400]);
    assert_eq!(&mem.allocated()[400..1024], &[42; 624]);
    Ok(())
}

#[test]
fn fresh_file_growth_fills_padding_and_extensions() -> Result<()> {
    let mut mem = FileMapped::<u32>::new(tempfile::tempfile()?)?;
    assert_eq!(mem.grow_filled(3, 42)?, &[42; 3]);
    assert_eq!(mem.grow_filled(2, 99)?, &[99; 2]);
    assert_eq!(mem.grow_filled(1024, 123)?, &[123; 1024]);
    assert_eq!(&mem.allocated()[..5], &[42, 42, 42, 99, 99]);
    Ok(())
}

#[test]
fn zero_growth_preserves_data() -> Result<()> {
    let mut mem = FileMapped::<u32>::new(tempfile::tempfile()?)?;
    mem.grow_filled(3, 42)?;
    assert_eq!(mem.grow_filled(0, 99)?, []);
    // SAFETY: u32 permits zero initialization.
    assert_eq!(unsafe { mem.grow_zeroed(0)? }, []);
    assert_eq!(mem.allocated(), &[42; 3]);
    Ok(())
}

#[test]
fn grow_with_only_calls_the_initializer_for_new_elements() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("with.bin");
    std::fs::write(&path, 42u32.to_ne_bytes().repeat(3))?;

    let mut mem = FileMapped::<u32>::from_path(&path)?;
    assert_eq!(mem.adopt_stored()?, &[42; 3]);
    let mut calls = 0;
    let grown = mem.grow_with(3, || {
        calls += 1;
        calls
    })?;
    assert_eq!(grown, &[1, 2, 3]);
    assert_eq!(calls, 3);
    assert_eq!(mem.allocated(), &[42, 42, 42, 1, 2, 3]);
    Ok(())
}

#[test]
fn erased_growth_preserves_file_data() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("erased.bin");
    {
        let mut mem = FileMapped::<u32>::from_path(&path)?;
        mem.grow_from_slice(&[42, 123, 42])?;
    }

    let mut mem: Box<dyn ErasedMem<Item = u32>> = Box::new(FileMapped::open(&path)?);
    assert_eq!(mem.grow_filled(2, 99)?, &[99; 2]);
    // SAFETY: u32 permits zero initialization.
    assert_eq!(unsafe { mem.grow_zeroed(1)? }, &[0]);
    assert_eq!(&mem.allocated()[..3], &[42, 123, 42]);
    Ok(())
}

#[test]
fn growth_after_shrink_initializes_the_truncated_tail() -> Result<()> {
    let mut mem = FileMapped::<u32>::new(tempfile::tempfile()?)?;
    mem.grow_filled(1024, 42)?;
    mem.shrink(1021)?;
    assert_eq!(mem.grow_filled(5, 99)?, &[99; 5]);
    assert_eq!(mem.allocated(), &[42, 42, 42, 99, 99, 99, 99, 99]);
    Ok(())
}

#[test]
fn partial_file_element_is_initialized_as_a_whole() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("partial.bin");
    let mut bytes = 42u32.to_ne_bytes().to_vec();
    bytes.push(255);
    std::fs::write(&path, bytes)?;

    let mut mem = FileMapped::<u32>::from_path(&path)?;
    assert_eq!(mem.adopt_stored()?, &[42]);
    assert_eq!(mem.grow_filled(2, 99)?, &[99; 2]);
    assert_eq!(mem.allocated(), &[42, 99, 99]);
    Ok(())
}

#[test]
fn zeroed_resize_preserves_complete_items_and_clears_partial_items() -> Result<()> {
    let path = tempfile::NamedTempFile::new()?.into_temp_path();
    let mut bytes = 42u32.to_ne_bytes().repeat(1024);
    bytes.extend([0xA5; 3]);
    std::fs::write(&path, bytes)?;

    let mut mem = FileMapped::<u32>::from_path(&path)?;
    assert_eq!(mem.adopt_stored()?, &[42; 1024]);
    let all = mem.resize_zeroable(1026)?;
    assert_eq!(all[..1024], [42; 1024]);
    assert_eq!(all[1024..], [0; 2]);
    all[1025] = 7;
    assert_eq!(mem.resize_zeroable(1026)?[1025], 7);
    assert_eq!(mem.resize_zeroable(1)?, [42]);
    assert_eq!(mem.resize_zeroable(3)?, [42, 0, 0]);
    assert_eq!(mem.resize(5, 99)?, [42, 0, 0, 99, 99]);
    Ok(())
}

#[test]
fn zeroed_growth_clears_writes_through_a_separate_view() -> Result<()> {
    let mut mem = FileMapped::<u32>::new(tempfile::tempfile()?)?;
    mem.set_capacity(8)?;
    let mut view = mem.map(32)?.unwrap();
    View::as_mut_slice(&mut view).fill(0xA5);
    assert_eq!(mem.grow_zeroable(8)?, [0; 8]);
    assert_eq!(View::as_slice(&view), [0; 32]);
    Ok(())
}

#[test]
fn zeroed_growth_clears_a_panicking_initializers_writes() -> Result<()> {
    let mut mem = FileMapped::<u32>::new(tempfile::tempfile()?)?;
    mem.set_capacity(8)?;
    let mut next = 0;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = mem.grow_with(8, || {
            next += 1;
            assert!(next < 4, "initializer failed after writing three items");
            next
        });
    }));
    assert!(result.is_err());
    assert!(mem.is_empty());
    assert_eq!(mem.grow_zeroable(8)?, [0; 8]);
    Ok(())
}

#[test]
fn manual_truncation_removes_the_stored_prefix_past_the_new_end() -> Result<()> {
    let path = tempfile::NamedTempFile::new()?.into_temp_path();
    std::fs::write(&path, 42u32.to_ne_bytes().repeat(8))?;
    let mut mem = FileMapped::<u32>::from_path(&path)?;

    mem.remap(4, 4)?;
    assert_eq!(mem.stored_len(), 1);
    assert_eq!(mem.adopt_stored()?, [42]);
    assert_eq!(mem.resize(3, 9)?, [42, 9, 9]);
    Ok(())
}
