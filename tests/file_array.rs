//! Tests for `FileArray` (C# `FileArrayMemory`) and the positional I/O
//! helpers it is built on.

use platform_mem::{
    Error, FileArray,
    file_array::{byte_offset, read_at, read_exact_at, write_all_at, write_at},
};
use std::sync::Barrier;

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
    assert!(matches!(array.read_slice(2, &mut buf), Err(Error::OutOfBounds { index: 3, len: 3 })));
    assert!(matches!(
        array.read_slice(10, &mut buf),
        Err(Error::OutOfBounds { index: 10, len: 3 })
    ));
    assert!(matches!(
        array.read_slice(usize::MAX, &mut buf),
        Err(Error::OutOfBounds { index: usize::MAX, len: 3 })
    ));
    array.read_slice(10, &mut [])?;
    array.write_slice(10, &[])?;
    assert_eq!(array.len()?, 3);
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
fn concurrent_pushes_keep_every_element_and_return_its_index() -> Result<(), Error> {
    const THREADS: usize = 4;
    const PUSHES: usize = 500;
    let array = FileArray::<u64>::temp()?;
    let start = Barrier::new(THREADS);
    let mut appended = std::thread::scope(|scope| {
        let mut writers = Vec::new();
        for thread in 0..THREADS {
            let (array, start) = (&array, &start);
            writers.push(scope.spawn(move || {
                start.wait();
                (0..PUSHES)
                    .map(|i| {
                        let value = (thread * PUSHES + i + 1) as u64;
                        Ok((array.push(value)?, value))
                    })
                    .collect::<Result<Vec<_>, Error>>()
            }));
        }
        let mut appended = Vec::new();
        for writer in writers {
            appended.extend(writer.join().expect("writer panicked")?);
        }
        Ok::<_, Error>(appended)
    })?;

    assert_eq!(array.len()?, THREADS * PUSHES);
    appended.sort_unstable();
    let stored = array.to_vec()?;
    for (expected_index, (returned_index, value)) in appended.into_iter().enumerate() {
        assert_eq!(returned_index, expected_index);
        assert_eq!(stored[returned_index], value);
    }
    Ok(())
}

#[test]
fn extending_writes_and_appends_keep_their_data() -> Result<(), Error> {
    let array = FileArray::<u64>::temp()?;
    let start = Barrier::new(3);
    let appended = std::thread::scope(|scope| {
        let (array, start) = (&array, &start);
        let pusher = scope.spawn(|| {
            start.wait();
            (1..=32).map(|value| Ok((array.push(value)?, value))).collect::<Result<Vec<_>, Error>>()
        });
        let setter = scope.spawn(|| {
            start.wait();
            array.set(64, 101)
        });
        start.wait();
        array.write_slice(128, &[102, 103])?;
        setter.join().expect("setter panicked")?;
        pusher.join().expect("pusher panicked")
    })?;

    let stored = array.to_vec()?;
    assert_eq!(&stored[63..65], &[0, 101]);
    assert_eq!(&stored[127..130], &[0, 102, 103]);
    for (index, value) in appended {
        assert_eq!(stored[index], value);
    }
    Ok(())
}

#[test]
fn append_and_truncate_have_a_serial_order() -> Result<(), Error> {
    let array = FileArray::<u8>::temp()?;
    array.write_slice(0, &[1, 2, 3])?;
    let start = Barrier::new(2);
    let index = std::thread::scope(|scope| {
        let pusher = scope.spawn(|| {
            start.wait();
            array.push(4)
        });
        start.wait();
        array.set_len(1)?;
        pusher.join().expect("pusher panicked")
    })?;
    let stored = array.to_vec()?;
    match index {
        1 => assert_eq!(stored, [1, 4]),
        3 => assert_eq!(stored, [1]),
        _ => panic!("unexpected append index {index}"),
    }
    Ok(())
}

#[cfg(all(target_os = "linux", target_pointer_width = "32"))]
#[test]
fn sparse_file_array_beyond_four_gib_on_32_bit_linux() -> Result<(), Error> {
    let array = FileArray::<u64>::temp()?;
    let index = 1 << 29;
    array.set(index, 11)?;
    assert_eq!(array.len()?, index + 1);
    assert_eq!(array.get(index - 1)?, Some(0));
    assert_eq!(array.get(index)?, Some(11));
    assert_eq!(array.push(12)?, index + 1);
    let mut buf = [0; 2];
    array.read_slice(index, &mut buf)?;
    assert_eq!(buf, [11, 12]);
    array.set_len(index)?;
    assert_eq!(array.file().metadata()?.len(), 1_u64 << 32);
    assert_eq!(array.get(index)?, None);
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
    assert_eq!(byte_offset::<u64>(1 << 29)?, 1_u64 << 32);
    #[cfg(target_pointer_width = "32")]
    assert_eq!(byte_offset::<u64>(usize::MAX)?, u64::from(u32::MAX) * 8);
    #[cfg(target_pointer_width = "64")]
    assert!(matches!(byte_offset::<u64>(usize::MAX), Err(Error::CapacityOverflow)));
    Ok(())
}
