use super::{Flusher, View};
use std::{io, sync::mpsc, thread, time::Duration};

/// Cancels and joins its worker on drop. Use [stop](Self::stop) to observe
/// the first synchronization error. Release view locks before joining.
#[derive(Debug)]
#[must_use = "dropping the handle stops synchronization"]
pub struct PeriodicSync {
    cancel: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<io::Result<()>>>,
}

impl<V: View + 'static> Flusher<V> {
    /// Syncs after each nonzero interval until stopped or a sync fails.
    /// Dropping the mapped file causes the next sync to report BrokenPipe.
    pub fn periodic_sync(&self, interval: Duration) -> io::Result<PeriodicSync> {
        if interval.is_zero() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "zero sync interval"));
        }
        let (cancel, receiver) = mpsc::channel();
        let flusher = self.clone();
        let worker = thread::Builder::new().name("platform-mem-sync".into()).spawn(move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) = receiver.recv_timeout(interval) {
                flusher.sync()?;
            }
            Ok(())
        })?;
        Ok(PeriodicSync { cancel, worker: Some(worker) })
    }
}

impl PeriodicSync {
    /// Whether the worker has already stopped.
    pub fn is_finished(&self) -> bool {
        self.worker.as_ref().is_none_or(thread::JoinHandle::is_finished)
    }

    /// Interrupts the wait, waits for in-flight I/O and returns the worker result.
    /// This does not request a final sync.
    pub fn stop(mut self) -> io::Result<()> {
        self.join()
    }

    fn join(&mut self) -> io::Result<()> {
        if let Some(worker) = self.worker.take() {
            let _ = self.cancel.send(());
            worker.join().map_err(|_| io::Error::other("periodic sync worker panicked"))??;
        }
        Ok(())
    }
}

impl Drop for PeriodicSync {
    fn drop(&mut self) {
        if let Err(error) = self.join() {
            log::error!("periodic sync failed: {error}");
        }
    }
}
