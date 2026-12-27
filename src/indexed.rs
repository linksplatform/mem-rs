//! Indexed storage and explicit, contiguous snapshots.
use crate::{Error, FileArray, RawMem, Result, Segmented, capacity};
use std::{fmt, io, ops::Deref};

/// A finite index space backed by callbacks.
///
/// Repeated reads always call
/// the reader. Retaining writes, for example in a sparse map, is up to the
/// callbacks. Storage overhead is independent of the element count.
#[doc(alias = "FunctionArrayMemory")]
pub struct FunctionArray<T, R, W = fn(usize, T) -> Result<()>> {
    len: usize,
    reader: R,
    writer: Option<W>,
    item: std::marker::PhantomData<fn() -> T>,
}

impl<T, R, W> fmt::Debug for FunctionArray<T, R, W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FunctionArray")
            .field("len", &self.len)
            .field("read_only", &self.writer.is_none())
            .finish()
    }
}

impl<T, R: FnMut(usize) -> Result<T>> FunctionArray<T, R> {
    /// Creates a read-only function array, rejecting byte size overflow.
    pub fn read_only(len: usize, reader: R) -> Result<Self> {
        capacity::bytes_of::<T>(len)?;
        Ok(Self { len, reader, writer: None, item: std::marker::PhantomData })
    }
}

impl<T, R: FnMut(usize) -> Result<T>, W: FnMut(usize, T) -> Result<()>> FunctionArray<T, R, W> {
    /// Creates a writable function array, rejecting byte size overflow.
    pub fn new(len: usize, reader: R, writer: W) -> Result<Self> {
        capacity::bytes_of::<T>(len)?;
        Ok(Self { len, reader, writer: Some(writer), item: std::marker::PhantomData })
    }

    /// Number of addressable elements.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether no indices are addressable.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn check(&self, index: usize) -> Result<()> {
        if index >= self.len { Err(Error::OutOfBounds { index, len: self.len }) } else { Ok(()) }
    }

    /// Computes one element, checking bounds first.
    pub fn get(&mut self, index: usize) -> Result<T> {
        self.check(index)?;
        (self.reader)(index)
    }

    /// Checks bounds and write permission before calling the writer.
    pub fn set(&mut self, index: usize, value: T) -> Result<()> {
        self.check(index)?;
        self.writer.as_mut().ok_or(Error::ReadOnly)?(index, value)
    }
}

/// Fallible element access for storage without a contiguous slice. Implement
/// this trait to use [Snapshot] with a custom backend.
pub trait IndexedMemory {
    /// A value returned by a read and accepted by a write.
    type Item;
    /// Current number of addressable elements.
    fn indexed_len(&self) -> Result<usize>;
    /// Whether snapshots must reject write-back.
    fn is_read_only(&self) -> bool;
    /// Reads a single element.
    fn read_index(&mut self, index: usize) -> Result<Self::Item>;
    /// Replaces an existing element.
    fn write_index(&mut self, index: usize, value: Self::Item) -> Result<()>;

    /// Copies each element once into an owned snapshot. Stops at the first
    /// failure, with no calls to the writer.
    fn snapshot(&mut self) -> Result<Snapshot<Self::Item>> {
        let len = self.indexed_len()?;
        let mut items = Vec::new();
        items.try_reserve_exact(len).map_err(|_| Error::CapacityOverflow)?;
        for index in 0..len {
            items.push(self.read_index(index)?);
        }
        Ok(Snapshot { items, read_only: self.is_read_only() })
    }

    /// Copies a snapshot that cannot write back even to a writable source.
    fn read_only_snapshot(&mut self) -> Result<Snapshot<Self::Item>> {
        let mut copy = self.snapshot()?;
        copy.read_only = true;
        Ok(copy)
    }
}

/// A contiguous owned copy. Dropping a snapshot never writes any elements.
/// The source may change independently. Coordinate access to avoid overwriting
/// intervening changes when explicitly copying back.
#[derive(Debug)]
pub struct Snapshot<T> {
    items: Vec<T>,
    read_only: bool,
}

impl<T> Deref for Snapshot<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.items
    }
}

impl<T> Snapshot<T> {
    /// Whether edits and write-back are disabled.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Edits the local copy without touching its source.
    pub fn as_mut_slice(&mut self) -> Result<&mut [T]> {
        if self.read_only {
            return Err(Error::ReadOnly);
        }
        Ok(&mut self.items)
    }

    /// Writes all elements in ascending order after checking permissions
    /// and length. On error, earlier writes remain and later writes are
    /// skipped. The snapshot is retained for inspection or retry.
    pub fn write_back(&self, target: &mut (impl IndexedMemory<Item = T> + ?Sized)) -> Result<()>
    where
        T: Clone,
    {
        if self.read_only || target.is_read_only() {
            return Err(Error::ReadOnly);
        }
        if target.indexed_len()? != self.len() {
            return Err(
                io::Error::new(io::ErrorKind::InvalidInput, "snapshot length mismatch").into()
            );
        }
        for (index, value) in self.items.iter().enumerate() {
            target.write_index(index, value.clone())?;
        }
        Ok(())
    }
}

impl<T, R: FnMut(usize) -> Result<T>, W: FnMut(usize, T) -> Result<()>> IndexedMemory
    for FunctionArray<T, R, W>
{
    type Item = T;
    fn indexed_len(&self) -> Result<usize> {
        Ok(self.len)
    }
    fn is_read_only(&self) -> bool {
        self.writer.is_none()
    }
    fn read_index(&mut self, index: usize) -> Result<T> {
        self.get(index)
    }
    fn write_index(&mut self, index: usize, value: T) -> Result<()> {
        self.set(index, value)
    }
}

impl<T: bytemuck::Pod> IndexedMemory for FileArray<T> {
    type Item = T;
    fn indexed_len(&self) -> Result<usize> {
        self.len()
    }
    fn is_read_only(&self) -> bool {
        false
    }
    fn read_index(&mut self, index: usize) -> Result<T> {
        match self.get(index)? {
            Some(value) => Ok(value),
            None => Err(Error::OutOfBounds { index, len: self.len()? }),
        }
    }
    fn write_index(&mut self, index: usize, value: T) -> Result<()> {
        let len = self.len()?;
        if index >= len {
            return Err(Error::OutOfBounds { index, len });
        }
        self.set(index, value)
    }
}

impl<M: RawMem, F> IndexedMemory for Segmented<M, F>
where
    M::Item: Clone,
{
    type Item = M::Item;
    fn indexed_len(&self) -> Result<usize> {
        Ok(self.len())
    }
    fn is_read_only(&self) -> bool {
        false
    }
    fn read_index(&mut self, index: usize) -> Result<M::Item> {
        self.get(index).cloned().ok_or_else(|| Error::OutOfBounds { index, len: self.len() })
    }
    fn write_index(&mut self, index: usize, value: M::Item) -> Result<()> {
        let len = self.len();
        *self.get_mut(index).ok_or(Error::OutOfBounds { index, len })? = value;
        Ok(())
    }
}
