//! [`Segmented`]: one logical array spread over many memories, for example
//! files on several drives (C# `DistributedDirectMemory`, Memory#21).

use {
    crate::{Error, RawMem, Result, utils},
    std::{
        fmt,
        ops::{Index, IndexMut, Range},
    },
};

/// Splits a global `index` into the index of its segment and the offset in
/// that segment, for segments of `segment_len` elements.
///
/// # Panics
/// Panics if `segment_len` is zero.
pub const fn locate(index: usize, segment_len: usize) -> (usize, usize) {
    (index / segment_len, index % segment_len)
}

/// Creates the segments of a [`Segmented`]; implemented by every
/// `FnMut(usize) -> Result<M, E>` whose error converts into [`Error`], for
/// example `|segment| FileMapped::from_path(...)`.
pub trait SegmentFactory<M> {
    /// Creates the empty segment with index `segment`.
    fn create(&mut self, segment: usize) -> Result<M>;
}

impl<M, E: Into<Error>, F: FnMut(usize) -> std::result::Result<M, E>> SegmentFactory<M> for F {
    fn create(&mut self, segment: usize) -> Result<M> {
        self(segment).map_err(Into::into)
    }
}

/// One logical array of `M::Item` spread over segments of `segment_len`
/// elements, each a separate memory `M` created on demand by `factory`
/// with the index of the segment.
///
/// Every used segment but the last is full, so an element is found in constant
/// time with [`locate`]. Elements are not contiguous: access them with
/// [`get`](Self::get), indexing, [`iter`](Self::iter) or the per-segment
/// [`chunks`](Self::chunks).
///
/// ```
/// use platform_mem::{FileMapped, RawMem, Segmented};
///
/// // Each segment is a file, which could be on a different drive.
/// let dirs = [tempfile::tempdir()?, tempfile::tempdir()?];
/// let mut mem = Segmented::new(1024, |segment: usize| {
///     FileMapped::<u64>::from_path(dirs[segment % 2].path().join(format!("{segment}.bin")))
/// });
/// mem.grow_filled(3000, 7)?;
/// assert_eq!(mem.segments().len(), 3);
/// mem[2500] = 1;
/// assert_eq!(mem.iter().sum::<u64>(), 2999 * 7 + 1);
/// mem.shrink(1000)?;
/// assert_eq!((mem.len(), mem.segments().len()), (2000, 2));
/// # Ok::<_, Box<dyn std::error::Error>>(())
/// ```
#[doc(alias = "DistributedDirectMemory")]
#[doc(alias = "DistributedMem")]
pub struct Segmented<M, F> {
    segments: Vec<M>,
    segment_len: usize,
    factory: F,
    reserved: usize,
}

impl<M: RawMem, F: SegmentFactory<M>> Segmented<M, F> {
    /// Creates an empty array whose segments hold `segment_len` elements.
    ///
    /// # Panics
    /// Panics if `segment_len` is zero.
    pub const fn new(segment_len: usize, factory: F) -> Self {
        assert!(segment_len != 0, "segments must hold at least one element");
        Self { segments: Vec::new(), segment_len, factory, reserved: 0 }
    }

    /// Reuses existing `segments`, for example files opened again and grown
    /// with [`grow_assumed`](RawMem::grow_assumed). Empty trailing segments
    /// are dropped.
    ///
    /// # Panics
    /// Panics if `segment_len` is zero, a segment holds more than
    /// `segment_len` elements, or a segment other than the last non-empty
    /// one is not full.
    pub fn from_segments(segment_len: usize, mut segments: Vec<M>, factory: F) -> Self {
        assert!(segment_len != 0, "segments must hold at least one element");
        while segments.last().is_some_and(RawMem::is_empty) {
            segments.pop();
        }
        if let Some((last, full)) = segments.split_last() {
            assert!(last.len() <= segment_len, "the last segment exceeds {segment_len} elements");
            assert!(
                full.iter().all(|segment| segment.len() == segment_len),
                "every segment but the last must hold exactly {segment_len} elements"
            );
        }
        Self { segments, segment_len, factory, reserved: 0 }
    }

    /// Returns the segments and the factory.
    pub fn into_parts(self) -> (Vec<M>, F) {
        (self.segments, self.factory)
    }
}

impl<M: RawMem, F> Segmented<M, F> {
    /// Number of elements each segment holds.
    pub const fn segment_len(&self) -> usize {
        self.segment_len
    }

    /// All segments, including any empty reservations at the end.
    pub fn segments(&self) -> &[M] {
        &self.segments
    }

    /// The segments, to call their own methods.
    ///
    /// # Safety
    /// Empty segments must trail used segments. Every used segment but
    /// the last must stay full, and the last must hold
    /// at most [`segment_len`](Self::segment_len) elements.
    pub unsafe fn segments_mut(&mut self) -> &mut Vec<M> {
        &mut self.segments
    }

    /// The factory that creates new segments.
    pub fn factory_mut(&mut self) -> &mut F {
        &mut self.factory
    }

    fn used_segments(&self) -> usize {
        if self.segments.last().is_some_and(RawMem::is_empty) {
            self.segments.partition_point(|segment| !segment.is_empty())
        } else {
            self.segments.len()
        }
    }

    /// Number of initialized elements across all segments.
    pub fn len(&self) -> usize {
        let used = self.used_segments();
        if used == 0 { 0 } else { (used - 1) * self.segment_len + self.segments[used - 1].len() }
    }

    /// Logical slots covered by existing segments. Each backend manages
    /// its own physical allocation as its elements are initialized.
    pub fn capacity(&self) -> usize {
        self.segments.len().saturating_mul(self.segment_len)
    }

    /// Drops all spare segments without removing elements.
    pub fn shrink_to_fit(&mut self) {
        self.reserved = 0;
        self.segments.truncate(self.used_segments());
    }

    /// Whether there are no elements.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The element at the global `index`, or `None` if it is out of bounds.
    pub fn get(&self, index: usize) -> Option<&M::Item> {
        let (segment, offset) = locate(index, self.segment_len);
        self.segments.get(segment)?.allocated().get(offset)
    }

    /// The element at the global `index`, or `None` if it is out of bounds.
    pub fn get_mut(&mut self, index: usize) -> Option<&mut M::Item> {
        let (segment, offset) = locate(index, self.segment_len);
        self.segments.get_mut(segment)?.allocated_mut().get_mut(offset)
    }

    /// The elements of each segment, in order.
    pub fn chunks(&self) -> impl DoubleEndedIterator<Item = &[M::Item]> {
        self.segments[..self.used_segments()].iter().map(RawMem::allocated)
    }

    /// The elements of each segment, in order.
    pub fn chunks_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut [M::Item]> {
        let used = self.used_segments();
        self.segments[..used].iter_mut().map(RawMem::allocated_mut)
    }

    /// Every element, in order.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &M::Item> {
        self.chunks().flatten()
    }

    /// Every element, in order.
    pub fn iter_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut M::Item> {
        self.chunks_mut().flatten()
    }

    /// Removes the last `count` elements, dropping the segments that become
    /// empty unless explicitly reserved.
    ///
    /// # Panics
    /// Panics if `count` is larger than [`len`](Self::len).
    pub fn shrink(&mut self, count: usize) -> Result<()> {
        // Panics like `RawMem::shrink`, before removing anything.
        utils::shrunk_len(self.len(), count);
        let mut count = count;
        while count > 0 {
            let index = self.used_segments() - 1;
            let last = &mut self.segments[index];
            let removed = count.min(last.len());
            last.shrink(removed)?;
            count -= removed;
            if last.is_empty() && self.segments.len() > self.reserved {
                self.segments.pop();
            }
        }
        Ok(())
    }

    /// Keeps the first `len` elements; does nothing if there are fewer.
    pub fn truncate(&mut self, len: usize) -> Result<()> {
        let current = self.len();
        if len < current { self.shrink(current - len) } else { Ok(()) }
    }

    /// Removes every element, keeping explicit reservations.
    pub fn clear(&mut self) -> Result<()> {
        self.shrink(self.len())
    }
}

impl<M: RawMem, F: SegmentFactory<M>> Segmented<M, F> {
    fn create_segment(&mut self) -> Result<()> {
        let index = self.segments.len();
        let segment = self.factory.create(index)?;
        assert!(segment.is_empty(), "the factory must create empty segments");
        log::trace!("created segment {index} of {} elements", self.segment_len);
        self.segments.push(segment);
        Ok(())
    }

    /// Ensures at least `count` total segments, creating empty ones in order.
    /// Successfully created segments survive a factory error. Reservations
    /// survive logical shrink until [shrink_to_fit](Self::shrink_to_fit).
    pub fn reserve_segments(&mut self, count: usize) -> Result<()> {
        count.checked_mul(self.segment_len).ok_or(Error::CapacityOverflow)?;
        self.segments
            .try_reserve(count.saturating_sub(self.segments.len()))
            .map_err(|_| Error::CapacityOverflow)?;
        while self.segments.len() < count {
            self.create_segment()?;
            self.reserved = self.segments.len();
        }
        self.reserved = self.reserved.max(count);
        Ok(())
    }

    /// Creates enough segments for `additional` more elements without
    /// initializing any elements or changing the logical length.
    pub fn reserve(&mut self, additional: usize) -> Result<()> {
        let required = self.len().checked_add(additional).ok_or(Error::CapacityOverflow)?;
        self.reserve_segments(required.div_ceil(self.segment_len))
    }

    /// Adds `count` elements, the primitive every other growing method is
    /// built on: fills the last segment and creates new ones, calling
    /// `step` with each segment and the range of the new elements (within
    /// `0..count`) it must grow the segment by.
    ///
    /// On error the elements added so far stay.
    ///
    /// # Panics
    /// Panics if the factory returns a non-empty segment or `step` does not
    /// grow the segment by exactly the length of the range.
    pub fn grow_segments(
        &mut self,
        count: usize,
        mut step: impl FnMut(&mut M, Range<usize>) -> Result<()>,
    ) -> Result<()> {
        let start = self.len();
        start.checked_add(count).ok_or(Error::CapacityOverflow)?;
        let mut done = 0;
        while done < count {
            let index = (start + done) / self.segment_len;
            if index == self.segments.len() {
                self.create_segment()?;
            }
            let segment_len = self.segment_len;
            let last = &mut self.segments[index];
            let before = last.len();
            let taken = (count - done).min(segment_len - before);
            let result = step(last, done..done + taken);
            if last.is_empty() && index >= self.reserved {
                self.segments.pop();
            }
            result?;
            let last = &self.segments[index];
            assert_eq!(last.len(), before + taken, "the step must grow the segment by {taken}");
            done += taken;
        }
        Ok(())
    }

    /// Adds `count` clones of `value`.
    pub fn grow_filled(&mut self, count: usize, value: M::Item) -> Result<()>
    where
        M::Item: Clone,
    {
        self.grow_segments(count, |segment, range| {
            segment.grow_filled(range.len(), value.clone()).map(drop)
        })
    }

    /// Adds `count` elements returned by `f`.
    pub fn grow_with(&mut self, count: usize, mut f: impl FnMut() -> M::Item) -> Result<()> {
        self.grow_segments(count, |segment, range| segment.grow_with(range.len(), &mut f).map(drop))
    }

    /// Adds clones of `src`.
    pub fn grow_from_slice(&mut self, src: &[M::Item]) -> Result<()>
    where
        M::Item: Clone,
    {
        self.grow_segments(src.len(), |segment, range| {
            segment.grow_from_slice(&src[range]).map(drop)
        })
    }

    /// Adds `count` zeroed elements.
    ///
    /// # Safety
    /// See [`RawMem::grow_zeroed`].
    pub unsafe fn grow_zeroed(&mut self, count: usize) -> Result<()> {
        // SAFETY: guaranteed by the caller.
        self.grow_segments(count, |segment, range| {
            unsafe { segment.grow_zeroed(range.len()) }.map(drop)
        })
    }

    /// Appends `value`.
    pub fn push(&mut self, value: M::Item) -> Result<()> {
        let mut value = Some(value);
        self.grow_segments(1, |segment, _| {
            segment.grow_with(1, || value.take().expect("the step runs once")).map(drop)
        })
    }
}

impl<M: RawMem, F> Index<usize> for Segmented<M, F> {
    type Output = M::Item;

    #[track_caller]
    fn index(&self, index: usize) -> &M::Item {
        let len = self.len();
        self.get(index).unwrap_or_else(|| {
            panic!("index out of bounds: the len is {len} but the index is {index}")
        })
    }
}

impl<M: RawMem, F> IndexMut<usize> for Segmented<M, F> {
    #[track_caller]
    fn index_mut(&mut self, index: usize) -> &mut M::Item {
        let len = self.len();
        self.get_mut(index).unwrap_or_else(|| {
            panic!("index out of bounds: the len is {len} but the index is {index}")
        })
    }
}

impl<M: RawMem, F> fmt::Debug for Segmented<M, F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Segmented")
            .field("len", &self.len())
            .field("segment_len", &self.segment_len)
            .field("segments", &self.segments.len())
            .finish()
    }
}
