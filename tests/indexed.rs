use platform_mem::{Error, FileArray, FunctionArray, Global, IndexedMemory, Result, Segmented};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};

#[test]
fn computed_reads_and_sparse_overrides_check_bounds_first() -> Result<()> {
    let reads = Cell::new(0);
    let entries = RefCell::new(HashMap::new());
    let mut mem = FunctionArray::new(
        1000,
        |i| {
            reads.set(reads.get() + 1);
            Ok(entries.borrow().get(&i).copied().unwrap_or(i * i))
        },
        |i, v| {
            entries.borrow_mut().insert(i, v);
            Ok(())
        },
    )?;
    assert_eq!(mem.get(12)?, 144);
    assert_eq!(mem.get(12)?, 144);
    assert!(mem.get(1000).is_err());
    assert_eq!(reads.get(), 2);
    assert!(mem.set(usize::MAX, 3).is_err());
    assert!(entries.borrow().is_empty());
    mem.set(12, 7)?;
    assert_eq!(mem.get(12)?, 7);
    assert_eq!(entries.borrow().len(), 1);
    assert!(FunctionArray::read_only(usize::MAX, |_| Ok(1u64)).is_err());
    Ok(())
}

#[test]
fn snapshot_stops_at_first_error_and_never_writes_on_drop() -> Result<()> {
    let writes = RefCell::new(Vec::new());
    let mut mem = FunctionArray::new(4, Ok, |i, value| {
        if i == 2 {
            return Err(Error::CapacityOverflow);
        }
        writes.borrow_mut().push((i, value));
        Ok(())
    })?;
    let mut copy = mem.snapshot()?;
    copy.as_mut_slice()?[1] = 42;
    assert!(writes.borrow().is_empty());
    assert!(copy.write_back(&mut mem).is_err());
    drop(copy);
    assert_eq!(*writes.borrow(), [(0, 0), (1, 42)]);
    let mut reader = FunctionArray::read_only(4, |i| match i {
        0 => Ok(i),
        1 => Err(Error::CapacityOverflow),
        _ => panic!("continued past a failed read"),
    })?;
    assert!(reader.snapshot().is_err());
    Ok(())
}

#[test]
fn read_only_snapshots_never_invoke_writers() -> Result<()> {
    let mut mem = FunctionArray::new(3, Ok, |_, _| panic!("unexpected write"))?;
    let mut ro = FunctionArray::read_only(3, Ok)?;
    assert!(matches!(ro.set(0, 0), Err(Error::ReadOnly)));
    for mut copy in [ro.snapshot()?, mem.read_only_snapshot()?] {
        assert!(copy.is_read_only());
        assert!(copy.as_mut_slice().is_err());
        assert!(matches!(copy.write_back(&mut mem), Err(Error::ReadOnly)));
    }
    assert!(matches!(mem.snapshot()?.write_back(&mut ro), Err(Error::ReadOnly)));
    Ok(())
}

#[test]
fn snapshot_adapts_segmented_and_file_storage() -> Result<()> {
    let mut segments = Segmented::new(2, |_| Result::Ok(Global::<u32>::new()));
    segments.grow_from_slice(&[1, 2, 3])?;
    let mut copy = segments.snapshot()?;
    copy.as_mut_slice()?[2] = 42;
    assert_eq!(segments[2], 3);
    copy.write_back(&mut segments)?;
    assert_eq!(segments[2], 42);
    let mut file = FileArray::<u32>::temp()?;
    assert!(copy.write_back(&mut file).is_err());
    assert!(file.is_empty()?);
    file.set(2, 0)?;
    copy.write_back(&mut file)?;
    assert_eq!(file.snapshot()?[..], [1, 2, 42]);
    Ok(())
}
