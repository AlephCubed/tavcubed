use crate::OctreeNode;
use std::alloc::{Layout, alloc};
use std::cmp::Ordering;
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::mem::MaybeUninit;
use std::num::NonZeroU16;
use std::ops::Range;
use std::ptr::NonNull;

// Todo Support 32-bit platforms better?
#[repr(C)]
pub(crate) union OctreeBuffer {
    inline: InlineOctreeBuffer,
    heap: HeapOctreeBuffer,
}

impl Default for OctreeBuffer {
    fn default() -> Self {
        Self {
            inline: InlineOctreeBuffer::default(),
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug)]
struct InlineOctreeBuffer {
    capacity: NonZeroU16,
    len: u16,
    buffer: [MaybeUninit<OctreeNode>; 2],
}

impl Default for InlineOctreeBuffer {
    fn default() -> Self {
        Self {
            capacity: NonZeroU16::new(2).unwrap(),
            len: 1,
            buffer: [
                MaybeUninit::new(OctreeNode::default()),
                MaybeUninit::uninit(),
            ],
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug)]
struct HeapOctreeBuffer {
    capacity: NonZeroU16,
    free_list_len: u16,
    buffer: NonNull<MaybeUninit<OctreeNode>>,
}

unsafe impl Send for OctreeBuffer {}
unsafe impl Sync for OctreeBuffer {}

impl OctreeBuffer {
    pub fn with_capacity(node_capacity: NonZeroU16) -> Self {
        assert!(node_capacity.get() > 1, "Minimum capacity is 2");
        if node_capacity.get() == 2 {
            Self {
                inline: InlineOctreeBuffer::default(),
            }
        } else {
            let buffer =
                NonNull::new(unsafe { alloc(Self::buffer_layout(node_capacity)).cast() }).unwrap();

            let result = Self {
                heap: HeapOctreeBuffer {
                    capacity: node_capacity,
                    free_list_len: 1,
                    buffer,
                },
            };

            unsafe {
                result
                    .free_list_ptr()
                    .write(MaybeUninit::new(1..node_capacity.get()))
            }

            result
        }
    }

    #[inline]
    pub fn capacity(&self) -> NonZeroU16 {
        // SAFETY: Both variants have capacity as the first field and use repr C.
        unsafe { self.inline.capacity }
    }

    #[inline]
    pub fn len(&self) -> u16 {
        self.capacity().get() - self.free_capacity()
    }

    pub fn free_capacity(&self) -> u16 {
        match self.is_inline() {
            true => unsafe { self.inline.capacity.get() - self.inline.len },
            false => self
                .free_blocks()
                .iter()
                .fold(0, |count, range| count + range.len() as u16),
        }
    }

    #[inline]
    pub fn is_full(&self) -> bool {
        self.is_free_list_empty()
    }

    #[inline]
    pub fn free_list_capacity(&self) -> u16 {
        self.capacity().get() >> 2
    }

    #[inline]
    pub fn free_list_len(&self) -> u16 {
        match self.is_inline() {
            true => 0,
            false => unsafe { self.heap.free_list_len },
        }
    }

    #[inline]
    pub fn is_free_list_empty(&self) -> bool {
        self.free_list_len() == 0
    }

    #[inline]
    pub fn is_free_list_full(&self) -> bool {
        self.free_list_len() >= self.free_list_capacity()
    }

    #[inline]
    pub fn is_inline(&self) -> bool {
        !self.is_heap()
    }

    #[inline]
    pub fn is_heap(&self) -> bool {
        self.capacity().get() > 2
    }

    #[inline]
    pub fn root(&self) -> &OctreeNode {
        // SAFETY: The root node is always initialized.
        match self.is_inline() {
            true => unsafe { self.inline.buffer[0].assume_init_ref() },
            false => unsafe { self.heap.buffer.as_ref().assume_init_ref() },
        }
    }

    pub fn nodes(&self) -> &[MaybeUninit<OctreeNode>] {
        match self.is_inline() {
            true => unsafe { &self.inline.buffer },
            false => unsafe {
                self.heap
                    .buffer
                    .cast_slice(self.capacity().get() as usize)
                    .as_ref()
            },
        }
    }

    pub fn nodes_mut(&mut self) -> &mut [MaybeUninit<OctreeNode>] {
        match self.is_inline() {
            true => unsafe { &mut self.inline.buffer },
            false => unsafe {
                self.heap
                    .buffer
                    .cast_slice(self.capacity().get() as usize)
                    .as_mut()
            },
        }
    }

    unsafe fn free_list_ptr(&self) -> NonNull<MaybeUninit<Range<u16>>> {
        unsafe {
            self.heap
                .buffer
                .offset(self.capacity().get() as isize)
                .cast()
        }
    }

    pub fn free_blocks(&self) -> &[Range<u16>] {
        if self.free_list_capacity() == 0 {
            return &[];
        }

        // SAFETY: If there is free list capacity, then we are using heap.
        unsafe {
            self.free_list_ptr()
                .cast()
                .cast_slice(self.free_list_len() as usize)
                .as_ref()
        }
    }

    pub fn free_blocks_mut(&mut self) -> &mut [Range<u16>] {
        if self.free_list_capacity() == 0 {
            return &mut [];
        }

        // SAFETY: If there is free list capacity, then we are using heap.
        unsafe {
            self.free_list_ptr()
                .cast()
                .cast_slice(self.free_list_len() as usize)
                .as_mut()
        }
    }

    fn buffer_layout(node_capacity: NonZeroU16) -> Layout {
        let node_capacity = node_capacity.get() as usize;
        const {
            assert!(align_of::<OctreeNode>() >= align_of::<Range<u16>>());
        }

        let free_list_capacity = node_capacity >> 2;

        let nodes_layout = Layout::array::<OctreeNode>(node_capacity).unwrap();
        let free_list_layout = Layout::array::<Range<u16>>(free_list_capacity).unwrap();

        let (combined, _free_list_offset) = nodes_layout.extend(free_list_layout).unwrap();
        combined.pad_to_align()
    }

    /// Allocates a range of the given length without reallocating the buffer.
    /// Will return an error if there is not enough room in the buffer.
    pub fn allocate_within_capacity(
        &mut self,
        length: u16,
    ) -> Result<Range<u16>, RangeAllocationError> {
        if self.is_inline() {
            if length == 1 && unsafe { self.inline.len < 2 } {
                unsafe { self.inline.len += 1 };
                return Ok(1..2);
            }

            return Err(RangeAllocationError::NoSpace {
                contiguous_requested: length,
                fragmented_free_space: self.capacity().get() - unsafe { self.inline.len },
            });
        }

        for (i, free_block) in self.free_blocks_mut().iter_mut().enumerate() {
            match free_block.len().cmp(&(length as usize)) {
                Ordering::Less => continue,
                Ordering::Equal => {
                    // Remove free list block.
                    let range = free_block.clone();

                    self.delete_free_list_node(i as u16);

                    return Ok(range);
                }
                Ordering::Greater => {
                    // Reduce free list block.
                    let range = free_block.start..(free_block.start + length);
                    free_block.start += length;
                    return Ok(range);
                }
            }
        }

        Err(RangeAllocationError::NoSpace {
            contiguous_requested: length,
            fragmented_free_space: self.free_capacity(),
        })
    }

    /// Marks a buffer range as free, without reallocating the free list.
    /// May return an error if the free list is full.
    // Based on https://docs.rs/range-alloc/latest/range_alloc/struct.RangeAllocator.html#method.free_range
    pub fn free_within_capacity(&mut self, range: Range<u16>) -> Result<(), RangeAllocationError> {
        if self.is_inline() {
            assert_eq!(range, 1..2);
            assert_eq!(unsafe { self.inline.len }, 2);

            unsafe { self.inline.len -= 1 };
            return Ok(());
        }

        // Insert position.
        let i = self
            .free_blocks()
            .iter()
            .position(|r| r.start > range.start)
            .unwrap_or(self.free_list_len() as usize);

        // Try to merge with existing nodes.
        // |left|-(range)-|right|

        if i > 0 && range.start == self.free_blocks_mut()[i - 1].end {
            self.free_blocks_mut()[i - 1].end = if i < self.free_list_len() as usize
                && range.end == self.free_blocks_mut()[i].start
            {
                // Merge with both.
                let right = self.delete_free_list_node(i as u16).unwrap();
                right.end
            } else {
                // Merge with left only.
                range.end
            };

            return Ok(());
        } else if i < self.free_list_len() as usize && range.end == self.free_blocks_mut()[i].start
        {
            self.free_blocks_mut()[i].start =
                if i > 0 && range.start == self.free_blocks_mut()[i - 1].end {
                    // Merge with both.
                    let right = self.delete_free_list_node(i as u16).unwrap();
                    right.end
                } else {
                    // Merge with right only.
                    range.start
                };
            return Ok(());
        }

        self.insert_free_list_node(i as u16, range)
    }

    fn insert_free_list_node(
        &mut self,
        index: u16,
        range: Range<u16>,
    ) -> Result<(), RangeAllocationError> {
        if self.is_free_list_full() {
            return Err(RangeAllocationError::FreeListFull);
        }

        let ptr = unsafe {
            self.free_list_ptr()
                .cast_slice(self.free_list_len() as usize + 1)
                .as_mut()
        };

        for i in index..self.free_list_len() {
            ptr[i as usize + 1] =
                unsafe { MaybeUninit::new(ptr[i as usize].assume_init_ref().clone()) };
        }

        ptr[index as usize] = MaybeUninit::new(range);

        unsafe { self.heap.free_list_len += 1 };

        Ok(())
    }

    fn delete_free_list_node(&mut self, index: u16) -> Option<Range<u16>> {
        // Todo this is kind of dumb.
        let free_list = self.free_blocks_mut();
        let target = free_list[index as usize].clone();
        free_list.get_mut((index as usize)..)?.rotate_left(1);

        // SAFETY: If `free_list_nodes_mut` returns entries, then we are using heap.
        unsafe {
            self.heap.free_list_len -= 1;
        }
        Some(target)
    }
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum RangeAllocationError {
    NoSpace {
        contiguous_requested: u16,
        fragmented_free_space: u16,
    },
    FreeListFull,
}

impl Display for RangeAllocationError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            RangeAllocationError::NoSpace {
                contiguous_requested,
                fragmented_free_space,
            } => write!(
                f,
                "There is no contiguous section of {} free nodes (there are {} fragmented free slots).",
                contiguous_requested, fragmented_free_space
            ),
            RangeAllocationError::FreeListFull => {
                write!(f, "The free list is at capacity for the current size.")
            }
        }
    }
}

impl Error for RangeAllocationError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_size_variants() {
        assert_eq!(
            size_of::<InlineOctreeBuffer>(),
            size_of::<HeapOctreeBuffer>()
        );
    }

    #[test]
    fn allocate_free_within_capacity_inline() {
        let mut buffer = OctreeBuffer::default();

        for _ in 0..2 {
            assert_eq!(
                buffer.allocate_within_capacity(2),
                Err(RangeAllocationError::NoSpace {
                    contiguous_requested: 2,
                    fragmented_free_space: 1,
                })
            );
            assert_eq!(buffer.allocate_within_capacity(1), Ok(1..2));
            assert_eq!(
                buffer.allocate_within_capacity(1),
                Err(RangeAllocationError::NoSpace {
                    contiguous_requested: 1,
                    fragmented_free_space: 0,
                })
            );

            assert_eq!(buffer.free_within_capacity(1..2), Ok(()));
        }
    }

    #[test]
    fn allocate_free_within_capacity_heap() {
        let mut buffer = OctreeBuffer::with_capacity(4.try_into().unwrap());

        assert_eq!(buffer.free_blocks(), &[1..4]);

        assert_eq!(
            buffer.allocate_within_capacity(4),
            Err(RangeAllocationError::NoSpace {
                contiguous_requested: 4,
                fragmented_free_space: 3,
            })
        );
        assert_eq!(buffer.allocate_within_capacity(3), Ok(1..4));
        assert_eq!(
            buffer.allocate_within_capacity(1),
            Err(RangeAllocationError::NoSpace {
                contiguous_requested: 1,
                fragmented_free_space: 0,
            })
        );

        assert_eq!(buffer.free_blocks(), &[]);

        buffer.free_within_capacity(1..4).unwrap();
        assert_eq!(buffer.free_blocks(), &[1..4]);

        assert_eq!(buffer.allocate_within_capacity(1), Ok(1..2));
        assert_eq!(buffer.free_blocks(), &[2..4]);
        assert_eq!(buffer.allocate_within_capacity(1), Ok(2..3));
        assert_eq!(buffer.free_blocks(), &[3..4]);
        assert_eq!(buffer.allocate_within_capacity(1), Ok(3..4));
        assert_eq!(buffer.free_blocks(), &[]);
    }

    #[test]
    fn allocate_free_within_capacity_heap_small_hole() {
        let mut buffer = OctreeBuffer::with_capacity(8.try_into().unwrap());

        assert_eq!(buffer.allocate_within_capacity(4), Ok(1..5));
        assert_eq!(buffer.free_blocks(), &[5..8]);

        buffer.free_within_capacity(1..2).unwrap();
        assert_eq!(buffer.free_blocks(), &[1..2, 5..8]);
        buffer.allocate_within_capacity(3).unwrap();
        assert_eq!(buffer.free_blocks(), &[1..2]);
    }
}
