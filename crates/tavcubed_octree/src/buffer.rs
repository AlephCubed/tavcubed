use crate::OctreeNode;
use std::alloc::{Layout, alloc};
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
}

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
}
