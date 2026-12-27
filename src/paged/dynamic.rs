use super::region::Region;
use crate::{
    Result, capacity,
    file_array::{read_exact_at, write_all_at},
};
use std::{fs::File, io, ops::Range, path::Path};

/// Reclaims whole zero pages after each access. With file storage, successful
/// callbacks save their changes and all touched pages are released. The file
/// is raw bytes with implicit zeros past EOF.
#[derive(Debug)]
pub struct DynamicMemory {
    region: Region,
    file: Option<File>,
    reclaimed: usize,
}

impl DynamicMemory {
    /// Creates a volatile region with a positive byte limit.
    pub fn new(capacity: usize) -> Result<Self> {
        Ok(Self { region: Region::new(capacity)?, file: None, reclaimed: 0 })
    }

    /// Creates or reopens a raw file up to the given byte limit. Keep the
    /// file exclusive to this instance. No space is allocated for unused bytes.
    pub fn from_path(path: impl AsRef<Path>, capacity: usize) -> Result<Self> {
        let mut memory = Self::new(capacity)?;
        let file =
            File::options().create(true).truncate(false).read(true).write(true).open(path)?;
        if file.metadata()?.len() > capacity as u64 {
            return Err(
                io::Error::new(io::ErrorKind::InvalidInput, "file exceeds reservation").into()
            );
        }
        memory.file = Some(file);
        Ok(memory)
    }

    /// The exact byte limit.
    pub fn capacity(&self) -> usize {
        self.region.limit
    }

    /// Number of pages successfully decommitted, including repeated reuse.
    pub fn reclaimed_pages(&self) -> usize {
        self.reclaimed
    }

    /// Syncs file changes to disk. A no-op for volatile memory.
    pub fn sync(&self) -> io::Result<()> {
        self.file.as_ref().map_or(Ok(()), File::sync_all)
    }

    /// Temporarily lends a byte range. Volatile edits survive callback errors
    /// and panics. File edits are written only after success. I/O errors may
    /// leave partial writes. Clearing the final nonzero byte can require a
    /// backward scan of the whole file.
    pub fn access<R>(
        &mut self,
        offset: usize,
        count: usize,
        f: impl FnOnce(&mut [u8]) -> Result<R>,
    ) -> Result<R> {
        let pages = self.region.pages(offset, count)?;
        if count == 0 {
            return f(&mut []);
        }
        self.region.change(pages.clone(), true)?;
        let mut window = Window { memory: self, pages };
        // SAFETY: the requested bytes are within the committed window.
        let bytes = unsafe { window.memory.region.bytes(offset..offset + count) };
        let result = match &window.memory.file {
            Some(file) => access_file(file, offset, bytes, f),
            None => f(bytes),
        };
        let cleanup = window.release();
        let value = result?;
        cleanup?;
        Ok(value)
    }
}

// Also clean up on unwind, once the callback's borrow has ended.
struct Window<'a> {
    memory: &'a mut DynamicMemory,
    pages: Range<usize>,
}

impl Window<'_> {
    fn release(&mut self) -> io::Result<()> {
        let size = capacity::page_size();
        let pages = std::mem::take(&mut self.pages);
        let memory = &mut *self.memory;
        if memory.file.is_some() {
            let count = pages.len() / size;
            memory.region.change(pages, false)?;
            memory.reclaimed = memory.reclaimed.saturating_add(count);
        } else {
            for start in pages.step_by(size) {
                let page = start..start + size;
                // SAFETY: each whole page, including padding, was committed
                // before access. Check outside the borrowed subrange too.
                if unsafe { memory.region.bytes(page.clone()) }.iter().all(|&b| b == 0) {
                    memory.region.change(page, false)?;
                    memory.reclaimed = memory.reclaimed.saturating_add(1);
                }
            }
        }
        Ok(())
    }
}

impl Drop for Window<'_> {
    fn drop(&mut self) {
        if let Err(error) = self.release() {
            log::error!("failed to reclaim pages: {error}");
        }
    }
}

fn used(bytes: &[u8]) -> usize {
    bytes.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1)
}

fn file_end(file: &File, mut end: u64) -> io::Result<u64> {
    let mut buffer = [0; 4096];
    while end != 0 {
        let len = end.min(buffer.len() as u64) as usize;
        end -= len as u64;
        read_exact_at(file, &mut buffer[..len], end)?;
        let last = used(&buffer[..len]);
        if last != 0 {
            return Ok(end + last as u64);
        }
    }
    Ok(0)
}

fn access_file<R>(
    file: &File,
    offset: usize,
    bytes: &mut [u8],
    f: impl FnOnce(&mut [u8]) -> Result<R>,
) -> Result<R> {
    let offset = offset as u64;
    let size = file.metadata()?.len();
    let count = size.saturating_sub(offset).min(bytes.len() as u64) as usize;
    read_exact_at(file, &mut bytes[..count], offset)?;
    bytes[count..].fill(0);
    let previous = used(&bytes[..count]);
    let value = f(bytes)?;
    let last = used(bytes);
    let end = offset + bytes.len() as u64;
    let trim = last < previous && (end >= size || file_end(file, size)? <= end);
    let write = if trim { last } else { previous.max(last) };
    write_all_at(file, &bytes[..write], offset)?;
    if trim {
        file.set_len(if last == 0 { file_end(file, offset)? } else { offset + last as u64 })?;
    }
    Ok(value)
}
