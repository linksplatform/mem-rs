//! Tests for `Segmented` (C# `DistributedDirectMemory`, Memory#21).

use platform_mem::{
    ArrayMem, Error, FileMapped, Global, InlineMem, RawMem, SegmentFactory, Segmented,
    segmented::locate,
};

fn heap(segment_len: usize) -> Segmented<Global<u32>, impl SegmentFactory<Global<u32>>> {
    Segmented::new(segment_len, |_| Ok::<_, Error>(Global::new()))
}

#[test]
fn grows_across_segments() -> Result<(), Error> {
    let mut mem = heap(3);
    assert!(mem.is_empty());
    mem.grow_from_slice(&[0, 1, 2, 3, 4, 5, 6])?;
    assert_eq!(mem.len(), 7);
    assert_eq!(mem.segments().len(), 3);
    assert_eq!(mem.chunks().collect::<Vec<_>>(), [&[0, 1, 2][..], &[3, 4, 5], &[6]]);
    assert_eq!(mem.get(4), Some(&4));
    assert_eq!(mem.get(7), None);
    mem.grow_filled(2, 9)?;
    mem.grow_with(1, || 8)?;
    mem.push(10)?;
    assert_eq!(mem.iter().copied().collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5, 6, 9, 9, 8, 10]);
    for value in mem.iter_mut() {
        *value += 1;
    }
    mem[0] = 100;
    *mem.get_mut(10).expect("in bounds") = 200;
    assert_eq!(mem.iter().next_back(), Some(&200));
    assert_eq!(mem[0], 100);
    assert_eq!(mem.chunks_mut().count(), 4);
    unsafe { mem.grow_zeroed(2)? };
    assert_eq!(mem.iter().rev().take(2).sum::<u32>(), 0);
    assert_eq!(format!("{mem:?}"), "Segmented { len: 13, segment_len: 3, segments: 5 }");
    Ok(())
}

#[test]
fn shrink_drops_empty_segments() -> Result<(), Error> {
    let mut mem = heap(4);
    mem.grow_filled(10, 1)?;
    mem.shrink(3)?;
    assert_eq!((mem.len(), mem.segments().len()), (7, 2));
    mem.truncate(4)?;
    assert_eq!((mem.len(), mem.segments().len()), (4, 1));
    mem.truncate(10)?;
    assert_eq!(mem.len(), 4);
    mem.clear()?;
    assert!(mem.is_empty() && mem.segments().is_empty());
    Ok(())
}

#[test]
#[should_panic(expected = "Tried to shrink 3 elements, but only 2 are initialized")]
fn shrink_more_than_len_panics() {
    let mut mem = heap(4);
    mem.grow_filled(2, 1).expect("heap grows");
    let _ = mem.shrink(3);
}

#[test]
#[should_panic(expected = "index out of bounds: the len is 1 but the index is 1")]
fn index_out_of_bounds_panics() {
    let mut mem = heap(4);
    mem.push(1).expect("heap grows");
    let _ = mem[1];
}

#[test]
fn fixed_capacity_segments() -> Result<(), Error> {
    let mut mem = Segmented::new(2, |_| Ok::<_, Error>(InlineMem::<u8, 2>::new_inline()));
    mem.grow_from_slice(b"hello")?;
    assert_eq!(mem.iter().copied().collect::<Vec<_>>(), b"hello");

    // Segments that can't hold `segment_len` elements fail to grow, and
    // the new empty segment is dropped.
    let mut small = Segmented::new(3, |_| Ok::<_, Error>(InlineMem::<u8, 2>::new_inline()));
    let err = small.grow_filled(4, 0).unwrap_err();
    assert!(matches!(err, Error::OverGrow { to_grow: 3, available: 2 }));
    assert_eq!((small.len(), small.segments().len()), (0, 0));
    Ok(())
}

#[test]
fn factory_errors_keep_grown_elements() {
    let mut mem = Segmented::new(2, |segment| {
        if segment < 2 { Ok(Global::<u8>::new()) } else { Err(Error::CapacityOverflow) }
    });
    assert!(matches!(mem.grow_filled(5, 1), Err(Error::CapacityOverflow)));
    assert_eq!((mem.len(), mem.segments().len()), (4, 2));
    let (segments, _factory) = mem.into_parts();
    assert_eq!(segments.len(), 2);
}

#[test]
fn reopens_file_segments() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let path = |segment: usize| dir.path().join(format!("{segment}.bin"));
    let open = |segment| FileMapped::<u64>::from_path(path(segment));
    {
        let mut mem = Segmented::new(512, open);
        mem.grow_with(1000, || 3)?;
    }
    let mut segments = Vec::new();
    for (segment, stored) in [(0, 512), (1, 488)] {
        let mut file = open(segment)?;
        unsafe { file.grow_assumed(stored)? };
        segments.push(file);
    }
    segments.push(open(2)?);
    let mut mem = Segmented::from_segments(512, segments, open);
    assert_eq!((mem.len(), mem.segments().len()), (1000, 2));
    assert!(mem.iter().all(|&value| value == 3));
    mem.grow_filled(100, 4)?;
    assert_eq!((mem.len(), mem[999]), (1100, 3));
    assert!(mem.iter().skip(1000).all(|&value| value == 4));
    Ok(())
}

#[test]
#[should_panic(expected = "every segment but the last must hold exactly 2 elements")]
fn from_segments_checks_full_segments() {
    let segment = |len| {
        let mut mem = Global::<u8>::new();
        mem.grow_filled(len, 0).expect("heap grows");
        mem
    };
    let _ =
        Segmented::from_segments(
            2,
            vec![segment(1), segment(1)],
            |_| Ok::<_, Error>(Global::new()),
        );
}

#[test]
#[should_panic(expected = "the factory must create empty segments")]
fn factory_must_create_empty_segments() {
    let mut mem = Segmented::new(2, |_| {
        let mut segment = ArrayMem::<u8>::with_capacity(2);
        segment.grow_filled(1, 0)?;
        Ok::<_, Error>(segment)
    });
    let _ = mem.push(1);
}

#[test]
#[should_panic(expected = "segments must hold at least one element")]
fn zero_segment_len_panics() {
    let _ = heap(0);
}

#[test]
fn locate_splits_indices() {
    assert_eq!(locate(0, 4), (0, 0));
    assert_eq!(locate(9, 4), (2, 1));
}

#[test]
fn reopens_preserving_file_segments() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let path = |segment: usize| dir.path().join(format!("{segment}.bin"));
    let open = |segment| FileMapped::<u64>::from_path(path(segment)).map(FileMapped::preserving);
    {
        let mut mem = Segmented::new(512, open);
        mem.grow_with(1000, || 3)?;
    }
    let mut mem = Segmented::new(512, open);
    // Preserving segments adopt the stored elements as growth reaches them,
    // including the zeroed minimum-size padding of the second file.
    mem.grow_filled(1100, 4)?;
    assert!(mem.iter().take(1000).all(|&value| value == 3));
    assert!(mem.iter().skip(1000).take(24).all(|&value| value == 0));
    assert!(mem.iter().skip(1024).all(|&value| value == 4));
    Ok(())
}
