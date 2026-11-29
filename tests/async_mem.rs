//! Tests for AsyncFileMem (moved from src/async_mem.rs per project conventions)

#![cfg(feature = "async")]

use platform_mem::AsyncFileMem;

#[tokio::test]
async fn test_async_file_mem_temp_and_grow() {
    let mem = AsyncFileMem::<u64>::temp().unwrap();
    assert!(mem.is_empty().await.unwrap());

    mem.grow_filled(10, 42).await.unwrap();
    assert_eq!(mem.len().await.unwrap(), 10);
    assert_eq!(mem.get(0).await.unwrap(), Some(42));
    assert_eq!(mem.get(9).await.unwrap(), Some(42));
    assert_eq!(mem.get(10).await.unwrap(), None);
}

#[tokio::test]
async fn test_async_file_mem_persistence() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("persist.bin");

    // Write data
    {
        let mut mem = AsyncFileMem::<u64>::from_path(&path).unwrap();
        mem.grow_filled(5, 123).await.unwrap();
        mem.set(2, 456).await.unwrap();
        mem.shutdown().await.unwrap();
    }

    // Read data back — use grow_assumed to map existing file data
    {
        let mem = AsyncFileMem::<u64>::from_path(&path).unwrap();
        unsafe { mem.grow_assumed(5).await.unwrap() };
        assert_eq!(mem.len().await.unwrap(), 5);
        assert_eq!(mem.get(0).await.unwrap(), Some(123));
        assert_eq!(mem.get(2).await.unwrap(), Some(456));
    }
}

#[tokio::test]
async fn test_async_file_mem_persistence_with_growth_initializers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("persist-growth.bin");
    {
        let mem = AsyncFileMem::<u64>::from_path(&path).unwrap();
        mem.grow_filled(512, 123).await.unwrap();
        mem.set(2, 456).await.unwrap();
        // Exercise drop, which joins the I/O thread and flushes the store.
    }

    {
        let mut mem = AsyncFileMem::<u64>::from_path(&path).unwrap();
        mem.grow_filled(515, 99).await.unwrap();
        assert_eq!(mem.get(0).await.unwrap(), Some(123));
        assert_eq!(mem.get(2).await.unwrap(), Some(456));
        assert_eq!(mem.get(511).await.unwrap(), Some(123));
        assert_eq!(mem.read_slice(512, 3).await.unwrap(), vec![99; 3]);
        mem.shutdown().await.unwrap();
    }

    let mem = AsyncFileMem::<u64>::from_path(&path).unwrap();
    // SAFETY: u64 permits zero initialization.
    unsafe { mem.grow_zeroed(518).await.unwrap() };
    assert_eq!(mem.get(2).await.unwrap(), Some(456));
    assert_eq!(mem.read_slice(512, 3).await.unwrap(), vec![99; 3]);
    assert_eq!(mem.read_slice(515, 3).await.unwrap(), vec![0; 3]);
}

#[tokio::test]
async fn test_async_file_mem_shrink() {
    let mem = AsyncFileMem::<u64>::temp().unwrap();
    mem.grow_filled(20, 1).await.unwrap();
    assert_eq!(mem.len().await.unwrap(), 20);

    mem.shrink(5).await.unwrap();
    assert_eq!(mem.len().await.unwrap(), 15);
}

#[tokio::test]
async fn test_async_file_mem_grow_zeroable() {
    let mem = AsyncFileMem::<u64>::temp().unwrap();
    mem.grow_zeroable(10).await.unwrap();
    assert_eq!(mem.len().await.unwrap(), 10);
    for i in 0..10 {
        assert_eq!(mem.get(i).await.unwrap(), Some(0));
    }
}

#[cfg(all(target_os = "linux", not(miri)))]
#[tokio::test]
async fn async_zeroable_growth_stays_sparse() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::MetadataExt;

    let file = tempfile::tempfile()?;
    let mem = AsyncFileMem::<[u32; 8]>::from_file(file.try_clone()?)?;
    mem.grow_zeroable(1 << 20).await?;
    mem.write_slice(0, vec![[42; 8]; 1_000]).await?;
    assert_eq!(mem.get((1 << 20) - 1).await?, Some([0; 8]));
    mem.sync().await?;
    let metadata = file.metadata()?;
    assert_eq!(metadata.len(), 32 * 1024 * 1024);
    assert!(metadata.blocks() * 512 < 1024 * 1024);
    Ok(())
}

#[tokio::test]
async fn test_async_file_mem_read_write_slice() {
    let mem = AsyncFileMem::<u64>::temp().unwrap();
    mem.grow_filled(10, 0).await.unwrap();

    mem.write_slice(3, vec![10, 20, 30]).await.unwrap();

    let data = mem.read_slice(3, 3).await.unwrap();
    assert_eq!(data, vec![10, 20, 30]);

    assert_eq!(mem.get(2).await.unwrap(), Some(0));
    assert_eq!(mem.get(6).await.unwrap(), Some(0));
}

#[tokio::test]
async fn test_async_file_mem_set_get() {
    let mem = AsyncFileMem::<u64>::temp().unwrap();
    mem.grow_filled(5, 0).await.unwrap();

    assert!(mem.set(0, 100).await.unwrap());
    assert!(mem.set(4, 400).await.unwrap());
    assert!(!mem.set(5, 500).await.unwrap()); // out of bounds

    assert_eq!(mem.get(0).await.unwrap(), Some(100));
    assert_eq!(mem.get(4).await.unwrap(), Some(400));
}

#[tokio::test]
async fn test_async_file_mem_multiple_grows() {
    let mem = AsyncFileMem::<u64>::temp().unwrap();

    mem.grow_filled(5, 1).await.unwrap();
    mem.grow_filled(5, 2).await.unwrap();
    mem.grow_filled(5, 3).await.unwrap();

    assert_eq!(mem.len().await.unwrap(), 15);
    assert_eq!(mem.get(0).await.unwrap(), Some(1));
    assert_eq!(mem.get(5).await.unwrap(), Some(2));
    assert_eq!(mem.get(10).await.unwrap(), Some(3));
}

#[tokio::test]
async fn test_async_file_mem_sequential_operations() {
    let mem = AsyncFileMem::<u64>::temp().unwrap();
    mem.grow_filled(100, 0).await.unwrap();

    for i in 0..10u64 {
        mem.set(i as usize, i * 10).await.unwrap();
    }

    for i in 0..10u64 {
        assert_eq!(mem.get(i as usize).await.unwrap(), Some(i * 10));
    }
}

#[tokio::test]
async fn async_mem_works_with_any_backend() {
    use platform_mem::{AsyncMem, Global, VirtualMem};

    let heap = AsyncMem::new(Global::<u32>::new());
    heap.grow_filled(4, 7).await.unwrap();
    heap.write_slice(1, vec![1, 2]).await.unwrap();
    assert_eq!(heap.read_slice(0, 4).await.unwrap(), [7, 1, 2, 7]);
    assert_eq!(heap.with(|mem| mem.iter().sum::<u32>()).await.unwrap(), 17);

    let virt = AsyncMem::new(VirtualMem::<u8>::new());
    virt.grow_filled(3, 1).await.unwrap();
    assert_eq!(virt.with(|mem| mem.to_vec()).await.unwrap(), [1, 1, 1]);
}

#[tokio::test]
async fn async_mem_reports_out_of_bounds_slices() {
    use platform_mem::Error;

    let mem = AsyncFileMem::<u64>::temp().unwrap();
    mem.grow_filled(2, 0).await.unwrap();
    assert!(matches!(mem.read_slice(1, 2).await, Err(Error::OutOfBounds { index: 2, len: 2 })));
    assert!(matches!(
        mem.write_slice(3, vec![1]).await,
        Err(Error::OverGrow { to_grow: 1, available: 0 })
    ));
    assert!(matches!(
        mem.read_slice(usize::MAX, 2).await,
        Err(Error::OutOfBounds { index: usize::MAX, len: 2 })
    ));
}

#[tokio::test]
async fn async_mem_survives_a_panicking_task() {
    let mem = AsyncFileMem::<u64>::temp().unwrap();
    mem.grow_filled(2, 5).await.unwrap();
    // Shrinking more than the length panics on the I/O thread.
    assert!(mem.shrink(3).await.is_err());
    assert!(mem.with(|_| panic!("custom task panics")).await.is_err());
    // The thread keeps serving, and the memory is intact.
    assert_eq!(mem.read_slice(0, 2).await.unwrap(), [5, 5]);
}

#[tokio::test]
async fn async_mem_rejects_operations_after_shutdown() {
    let mut mem = AsyncFileMem::<u64>::temp().unwrap();
    mem.shutdown().await.unwrap();
    let Err(platform_mem::Error::System(err)) = mem.len().await else {
        panic!("operations after shutdown must fail");
    };
    assert_eq!(err.kind(), std::io::ErrorKind::BrokenPipe);
    let expected = platform_mem::async_mem::broken_pipe("x");
    assert!(matches!(expected, platform_mem::Error::System(e) if e.kind() == err.kind()));
    // A second shutdown is a no-op.
    mem.shutdown().await.unwrap();
    assert!(format!("{mem:?}").contains("active: false"));
}

#[tokio::test]
async fn spawn_io_thread_is_reusable() {
    use platform_mem::{
        Global, RawMem,
        async_mem::{Task, spawn_io_thread},
    };
    use std::sync::mpsc;

    let (tasks, receiver) = mpsc::channel::<Task<Global<u8>>>();
    let (done_sender, done) = tokio::sync::oneshot::channel();
    let thread = spawn_io_thread(Global::new(), receiver, done_sender).unwrap();
    let (reply, len) = tokio::sync::oneshot::channel();
    tasks
        .send(Box::new(move |mem| {
            mem.grow_filled(2, 0).unwrap();
            reply.send(mem.len()).unwrap();
        }))
        .unwrap();
    assert_eq!(len.await.unwrap(), 2);
    drop(tasks);
    done.await.unwrap();
    thread.join().unwrap();
}

#[tokio::test]
async fn async_file_mem_opens_syncs_and_flushes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("open.bin");
    {
        let mut mem = AsyncFileMem::<u64>::from_path(&path).unwrap();
        mem.grow_filled(3, 7).await.unwrap();
        mem.set(1, 8).await.unwrap();
        mem.flush().await.unwrap();
        mem.sync().await.unwrap();
        let flusher = mem.flusher().await.unwrap();
        assert!(flusher.is_alive());
        flusher.flush().unwrap();
        mem.shutdown().await.unwrap();
        // The memory is gone with its thread.
        assert!(!flusher.is_alive());
        assert!(flusher.sync().is_err());
    }
    // `open` adopts every stored element: the written ones, then zeros up
    // to the end of the page.
    let mem = AsyncFileMem::<u64>::open(&path).unwrap();
    assert_eq!(mem.read_slice(0, 4).await.unwrap(), [7, 8, 7, 0]);
    assert_eq!(mem.len().await.unwrap() * 8 % 4096, 0);
}

#[tokio::test]
async fn async_file_mem_works_with_every_mapper() {
    async fn round_trip<M: platform_mem::map::Mapper>() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(M::NAME);
        let mut mem = AsyncFileMem::<u32, M>::from_path(&path).unwrap();
        mem.grow_filled(10, 3).await.unwrap();
        mem.sync().await.unwrap();
        assert_eq!(mem.with(|mem| mem.stored_len()).await.unwrap(), 10);
        mem.shutdown().await.unwrap();
        // The file is a whole number of pages long.
        assert_eq!(std::fs::metadata(&path).unwrap().len() % 4096, 0);
        let mem = AsyncFileMem::<u32, M>::open(&path).unwrap();
        assert_eq!(mem.read_slice(0, 11).await.unwrap(), [3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 0]);
    }
    round_trip::<platform_mem::map::Native>().await;
    #[cfg(feature = "memmap2")]
    round_trip::<platform_mem::map::Memmap2>().await;
    #[cfg(feature = "mmap-rs")]
    round_trip::<platform_mem::map::MmapRs>().await;
}
