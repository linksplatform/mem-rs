//! Asynchronous access to any memory through a dedicated I/O thread.
//!
//! [`AsyncMem`] moves a [`RawMem`] backend to its own thread and runs
//! [`Task`]s on it, one at a time. For a memory-mapped file
//! ([`AsyncFileMem`]), page faults therefore never block async task threads.
//!
//! Requires the `async` feature.
//!
//! # Architecture
//!
//! ```text
//! ┌──────────────┐     commands      ┌──────────────────┐
//! │  async tasks  │ ───────────────► │  I/O thread       │
//! │  (any runtime)│ ◄─────────────── │  (owns the memory)│
//! └──────────────┘     responses     └──────────────────┘
//! ```
//!
//! Every operation, including [`AsyncMem::with`] for custom ones, sends a
//! [`Task`] through a channel and awaits its result through a oneshot
//! channel. The building blocks, [`spawn_io_thread`] and [`Task`], are
//! public, so other designs (several memories per thread, other channels)
//! can reuse them.
//!
//! # Example
//!
//! ```
//! use platform_mem::{AsyncFileMem, AsyncMem, Global, RawMem};
//!
//! # tokio::runtime::Builder::new_current_thread().build()?.block_on(async {
//! let mut file = AsyncFileMem::<u64>::temp()?;
//! file.grow_filled(1000, 0).await?;
//! file.set(0, 42).await?;
//! assert_eq!(file.get(0).await?, Some(42));
//! file.sync().await?;
//! // Any operation of the backend, here `FileMapped::stored_len`.
//! assert!(file.with(|mem| mem.stored_len()).await? >= 1000);
//! file.shutdown().await?;
//!
//! // Any other backend works the same way.
//! let heap = AsyncMem::new(Global::<u8>::new());
//! heap.grow_filled(3, 1).await?;
//! assert_eq!(heap.with(|mem| mem.iter().sum::<u8>()).await?, 3);
//! # Ok::<_, platform_mem::Error>(())
//! # })?;
//! # Ok::<_, Box<dyn std::error::Error>>(())
//! ```

use {
    crate::{
        Error, RawMem, Resizable,
        file_mapped::{FileMapped, Flusher},
        map::{DefaultMapper, Mapper},
    },
    std::{
        fmt,
        fs::File,
        io,
        panic::{self, AssertUnwindSafe},
        path::Path,
        sync::mpsc,
        thread,
    },
    tokio::sync::oneshot,
};

/// An operation that the I/O thread runs on the memory it owns.
pub type Task<M> = Box<dyn FnOnce(&mut M) + Send>;

/// Moves `mem` to a new thread that runs the tasks received from `tasks`
/// until every sender is dropped, then drops `mem` (which syncs files) and
/// signals `done`.
///
/// A panicking task is caught, so its caller sees a closed reply channel
/// and the thread keeps serving the next tasks.
pub fn spawn_io_thread<M: Send + 'static>(
    mut mem: M,
    tasks: mpsc::Receiver<Task<M>>,
    done: oneshot::Sender<()>,
) -> io::Result<thread::JoinHandle<()>> {
    thread::Builder::new().name("platform-mem-io".into()).spawn(move || {
        log::debug!("the I/O thread started");
        while let Ok(task) = tasks.recv() {
            if panic::catch_unwind(AssertUnwindSafe(|| task(&mut mem))).is_err() {
                log::error!("a task of the I/O thread panicked");
            }
        }
        drop(mem);
        log::debug!("the I/O thread stopped");
        let _ = done.send(());
    })
}

/// The error [`AsyncMem`] returns when its I/O thread is gone (shut down or
/// a task panicked): [`BrokenPipe`](io::ErrorKind::BrokenPipe) with
/// `what` as the message.
pub fn broken_pipe(what: &str) -> Error {
    io::Error::new(io::ErrorKind::BrokenPipe, what).into()
}

/// Asynchronous access to the memory `M`, owned by a dedicated I/O thread.
///
/// See the [module documentation](self) for an example.
pub struct AsyncMem<M: Send + 'static> {
    tasks: Option<mpsc::Sender<Task<M>>>,
    done: Option<oneshot::Receiver<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

/// Asynchronous file-backed memory: a [`FileMapped`] on its own I/O thread,
/// mapped by `M`.
pub type AsyncFileMem<T, M = DefaultMapper> = AsyncMem<FileMapped<T, M>>;

impl<M: Send + 'static> AsyncMem<M> {
    /// Moves `mem` to a new I/O thread.
    ///
    /// # Panics
    /// Panics if the thread cannot be spawned, like `thread::spawn`; see
    /// [`try_new`](Self::try_new).
    pub fn new(mem: M) -> Self {
        Self::try_new(mem).expect("failed to spawn the I/O thread")
    }

    /// Moves `mem` to a new I/O thread.
    pub fn try_new(mem: M) -> io::Result<Self> {
        let (tasks, receiver) = mpsc::channel();
        let (done_sender, done) = oneshot::channel();
        let thread = spawn_io_thread(mem, receiver, done_sender)?;
        Ok(Self { tasks: Some(tasks), done: Some(done), thread: Some(thread) })
    }

    /// Runs `f` on the I/O thread with the memory and returns its result:
    /// the primitive every other operation is built on.
    ///
    /// # Errors
    /// A broken pipe error if the memory was [shut down](Self::shutdown) or
    /// `f` panicked.
    pub async fn with<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut M) -> R + Send + 'static,
    ) -> Result<R, Error> {
        let (reply, result) = oneshot::channel();
        let task: Task<M> = Box::new(move |mem| {
            let _ = reply.send(f(mem));
        });
        let tasks =
            self.tasks.as_ref().ok_or_else(|| broken_pipe("the I/O thread is shut down"))?;
        tasks.send(task).map_err(|_| broken_pipe("the I/O thread terminated unexpectedly"))?;
        result.await.map_err(|_| broken_pipe("the I/O thread dropped the reply"))
    }

    /// Stops the I/O thread after the pending tasks and waits until the
    /// memory is dropped (and files are synced). Later operations fail.
    ///
    /// Dropping the `AsyncMem` does the same, but blocks the current thread.
    pub async fn shutdown(&mut self) -> Result<(), Error> {
        drop(self.tasks.take());
        if let Some(done) = self.done.take() {
            let _ = done.await;
        }
        if let Some(thread) = self.thread.take() {
            thread.join().map_err(|_| io::Error::other("I/O thread panicked"))?;
        }
        Ok(())
    }
}

impl<T: Send + 'static, M: Mapper> AsyncFileMem<T, M> {
    /// Opens (or creates) the file at `path`; see [`FileMapped::from_path`].
    pub fn from_path<P: AsRef<Path>>(path: P) -> Result<Self, Error> {
        Ok(Self::try_new(FileMapped::from_path_with_mapper(path)?)?)
    }

    /// Opens (or creates) the file at `path` and adopts its stored elements;
    /// see [`FileMapped::open`].
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, Error>
    where
        T: bytemuck::AnyBitPattern,
    {
        Ok(Self::try_new(FileMapped::open_with_mapper(path)?)?)
    }

    /// Uses a new temporary file.
    pub fn temp() -> Result<Self, Error> {
        Self::from_file(tempfile::tempfile()?)
    }

    /// Uses an opened file; see [`FileMapped::new`].
    pub fn from_file(file: File) -> Result<Self, Error> {
        Ok(Self::try_new(FileMapped::with_mapper(file)?)?)
    }

    /// Flushes the mapped elements and syncs the file to disk on the I/O
    /// thread; see [`FileMapped::sync`].
    pub async fn sync(&self) -> Result<(), Error> {
        Ok(self.with(|mem| mem.sync()).await??)
    }

    /// Writes the modified elements to the file on the I/O thread; see
    /// [`FileMapped::flush`].
    pub async fn flush(&self) -> Result<(), Error> {
        Ok(self.with(|mem| mem.flush()).await??)
    }

    /// A [`Flusher`] that flushes the file from any thread without waiting
    /// for the I/O thread's queue.
    pub async fn flusher(&self) -> Result<Flusher<M::View>, Error> {
        self.with(|mem| mem.flusher()).await
    }
}

impl<M: Resizable + Send + 'static> AsyncMem<M> {
    /// Reads capacity in worker queue order.
    pub async fn capacity(&self) -> Result<usize, Error> {
        self.with(|mem| mem.capacity()).await
    }
    /// Reserves additional capacity on the worker without changing length.
    pub async fn reserve(&self, additional: usize) -> Result<(), Error> {
        self.with(move |mem| mem.reserve(additional)).await?
    }
    /// Requests an exact reservation on the worker.
    pub async fn reserve_exact(&self, additional: usize) -> Result<(), Error> {
        self.with(move |mem| mem.reserve_exact(additional)).await?
    }
    /// Requests a specific capacity on the worker.
    pub async fn set_capacity(&self, capacity: usize) -> Result<(), Error> {
        self.with(move |mem| mem.set_capacity(capacity)).await?
    }
    /// Releases spare capacity on the worker.
    pub async fn shrink_to_fit(&self) -> Result<(), Error> {
        self.with(Resizable::shrink_to_fit).await?
    }
}

impl<M: RawMem + Send + 'static> AsyncMem<M> {
    /// Resizes the initialized elements in one worker operation.
    pub async fn resize(&self, len: usize, value: M::Item) -> Result<(), Error>
    where
        M::Item: Clone + Send + 'static,
    {
        self.with(move |mem| mem.resize(len, value).map(drop)).await?
    }
}

impl<M, T> AsyncMem<M>
where
    M: RawMem<Item = T> + Send + 'static,
    T: Copy + Send + 'static,
{
    /// Number of initialized elements.
    pub async fn len(&self) -> Result<usize, Error> {
        self.with(|mem| mem.len()).await
    }

    /// Whether there are no initialized elements.
    pub async fn is_empty(&self) -> Result<bool, Error> {
        self.with(|mem| mem.is_empty()).await
    }

    /// The element at `index`, or `None` if it is out of bounds.
    pub async fn get(&self, index: usize) -> Result<Option<T>, Error> {
        self.with(move |mem| mem.allocated().get(index).copied()).await
    }

    /// Replaces the element at `index`. Returns `false` if it is out of
    /// bounds.
    pub async fn set(&self, index: usize, value: T) -> Result<bool, Error> {
        self.with(move |mem| mem.allocated_mut().get_mut(index).map(|slot| *slot = value).is_some())
            .await
    }

    /// Copies `count` elements starting at `offset`.
    ///
    /// # Errors
    /// [`OutOfBounds`](Error::OutOfBounds) if the range is out of bounds.
    pub async fn read_slice(&self, offset: usize, count: usize) -> Result<Vec<T>, Error> {
        self.with(move |mem| {
            let all = mem.allocated();
            let len = all.len();
            offset
                .checked_add(count)
                .and_then(|end| all.get(offset..end))
                .map(<[T]>::to_vec)
                .ok_or_else(|| Error::OutOfBounds { index: offset.max(len), len })
        })
        .await?
    }

    /// Overwrites elements starting at `offset` with `values`.
    ///
    /// # Errors
    /// [`OverGrow`](Error::OverGrow) if the range is out of bounds.
    pub async fn write_slice(&self, offset: usize, values: Vec<T>) -> Result<(), Error> {
        self.with(move |mem| {
            let all = mem.allocated_mut();
            let available = all.len().saturating_sub(offset);
            offset
                .checked_add(values.len())
                .and_then(|end| all.get_mut(offset..end))
                .map(|slots| slots.copy_from_slice(&values))
                .ok_or(Error::OverGrow { to_grow: values.len(), available })
        })
        .await?
    }

    /// See [`RawMem::grow_filled`].
    pub async fn grow_filled(&self, count: usize, value: T) -> Result<(), Error> {
        self.with(move |mem| mem.grow_filled(count, value).map(drop)).await?
    }

    /// Grows by `count` zero-initialized elements on the I/O thread using
    /// [`RawMem::grow_zeroable`].
    pub async fn grow_zeroable(&self, count: usize) -> Result<(), Error>
    where
        T: bytemuck::Zeroable,
    {
        self.with(move |mem| mem.grow_zeroable(count).map(drop)).await?
    }

    /// See [`RawMem::grow_zeroed`].
    ///
    /// # Safety
    /// `T` must be valid when all bytes are zero.
    pub async unsafe fn grow_zeroed(&self, count: usize) -> Result<(), Error> {
        // SAFETY: guaranteed by the caller.
        self.with(move |mem| unsafe { mem.grow_zeroed(count) }.map(drop)).await?
    }

    /// See [`RawMem::grow_assumed`].
    ///
    /// # Safety
    /// The memory must already hold `count` valid elements after the
    /// initialized ones.
    pub async unsafe fn grow_assumed(&self, count: usize) -> Result<(), Error> {
        // SAFETY: guaranteed by the caller.
        self.with(move |mem| unsafe { mem.grow_assumed(count) }.map(drop)).await?
    }

    /// See [`RawMem::shrink`].
    ///
    /// # Errors
    /// Besides the errors of the backend, a broken pipe error if `count`
    /// exceeds the length, which panics on the I/O thread.
    pub async fn shrink(&self, count: usize) -> Result<(), Error> {
        self.with(move |mem| mem.shrink(count)).await?
    }
}

impl<M: Send + 'static> Drop for AsyncMem<M> {
    fn drop(&mut self) {
        // Closing the channel stops the thread, which drops (and syncs) the
        // memory; joining waits for that.
        drop(self.tasks.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl<M: Send + 'static> fmt::Debug for AsyncMem<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AsyncMem").field("active", &self.tasks.is_some()).finish()
    }
}
