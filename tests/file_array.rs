//! Tests for `FileArray` (C# `FileArrayMemory`) and the positional I/O
//! helpers it is built on.

use platform_mem::{
    Error, FileArray,
    file_array::{byte_offset, read_at, read_exact_at, write_all_at, write_at},
};

#[test]
fn set_extends_with_zeroed_elements() -> Result<(), Error> {
    let array = FileArray::<u64>::temp()?;
    assert!(array.is_empty()?);
    assert_eq!(array.get(0)?, None);
    array.set(3, u64::MAX)?;
    assert_eq!(array.len()?, 4);
    assert_eq!(array.to_vec()?, [0, 0, 0, u64::MAX]);
    assert_eq!(array.push(5)?, 4);
    assert_eq!(array.get(4)?, Some(5));
    Ok(())
}

#[test]
fn slices_are_bounds_checked() -> Result<(), Error> {
    let array = FileArray::<u16>::temp()?;
    array.write_slice(0, &[1, 2, 3])?;
    let mut buf = [0; 2];
    array.read_slice(1, &mut buf)?;
    assert_eq!(buf, [2, 3]);
    assert!(matches!(
        array.read_slice(2, &mut buf),
        Err(Error::OverGrow { to_grow: 2, available: 1 })
    ));
    assert!(matches!(
        array.read_slice(10, &mut buf),
        Err(Error::OverGrow { to_grow: 2, available: 0 })
    ));
    assert!(matches!(array.write_slice(usize::MAX, &[1]), Err(Error::CapacityOverflow)));
    Ok(())
}

#[test]
fn set_len_truncates_and_extends() -> Result<(), Error> {
    let array = FileArray::<u32>::temp()?;
    array.write_slice(0, &[1, 2, 3])?;
    array.set_len(1)?;
    assert_eq!(array.to_vec()?, [1]);
    array.set_len(3)?;
    assert_eq!(array.to_vec()?, [1, 0, 0]);
    array.sync()?;
    Ok(())
}

#[test]
fn len_ignores_a_partial_trailing_element() -> Result<(), Error> {
    let array = FileArray::<u32>::temp()?;
    write_all_at(array.file(), &[1, 0, 0, 0, 9], 0)?;
    assert_eq!(array.len()?, 1);
    assert_eq!(array.to_vec()?, [1]);
    Ok(())
}

#[test]
fn persists_between_opens() -> Result<(), Error> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("array.bin");
    FileArray::<i32>::from_path(&path)?.write_slice(0, &[-1, 2])?;
    let array = FileArray::<i32>::from_path(&path)?;
    assert_eq!(array.to_vec()?, [-1, 2]);
    let file = array.into_file();
    assert_eq!(file.metadata()?.len(), 8);
    Ok(())
}

#[test]
fn shared_between_threads() -> Result<(), Error> {
    let array = FileArray::<u64>::temp()?;
    array.set_len(8)?;
    std::thread::scope(|scope| {
        let array = &array;
        // Collecting spawns every writer before joining any of them.
        #[allow(clippy::needless_collect)]
        let writers: Vec<_> =
            (0..8).map(|index| scope.spawn(move || array.set(index, index as u64 * 10))).collect();
        writers.into_iter().try_for_each(|writer| writer.join().expect("writer panicked"))
    })?;
    assert_eq!(array.to_vec()?, [0, 10, 20, 30, 40, 50, 60, 70]);
    assert!(format!("{array:?}").starts_with("FileArray"));
    Ok(())
}

#[test]
fn positional_helpers() -> Result<(), Error> {
    let file = tempfile::tempfile()?;
    write_all_at(&file, b"hello", 3)?;
    let mut buf = [0; 8];
    read_exact_at(&file, &mut buf, 0)?;
    assert_eq!(&buf, b"\0\0\0hello");
    let err = read_exact_at(&file, &mut buf, 1).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::UnexpectedEof);
    // Single calls may be partial: they stop at the end of the file.
    assert_eq!(write_at(&file, b"!", 8)?, 1);
    assert_eq!(read_at(&file, &mut buf, 6)?, 3);
    assert_eq!(&buf[..3], b"lo!");
    assert_eq!(read_at(&file, &mut buf, 9)?, 0);
    assert_eq!(byte_offset::<u32>(3)?, 12);
    assert!(byte_offset::<u64>(usize::MAX).is_err());
    Ok(())
}
