use bitflags::bitflags;
use bytemuck::{Pod, Zeroable};
use range_alloc::{RangeAllocationError, RangeAllocator};
use std::ops::Range;
use std::ptr::null;
use tavcubed_block::VoxelId;

pub struct Octree {
    pages: Vec<Box<OctreePage>>,
    root: *const OctreeNode,
}

impl Default for Octree {
    fn default() -> Self {
        Self {
            pages: vec![],
            root: null(),
        }
    }
}

impl Octree {
    pub fn root(&'_ self) -> Option<&'_ OctreeNode> {
        Some(unsafe { self.root.as_ref()? })
    }

    fn new_page(&mut self) -> &mut OctreePage {
        let page = self.pages.push_mut(Box::new(OctreePage::default()));

        if self.root.is_null() {
            let root = &page.alloc_nodes(1).unwrap()[0];
            self.root = root;
        }

        page
    }
}

#[repr(C, align(512))]
#[derive(Debug)]
struct OctreePage {
    nodes: [OctreeNode; 128],
    allocator: RangeAllocator<usize>,
    // Todo: reduce.
    voxel_ids: [Option<VoxelId>; 127],
}

impl Default for OctreePage {
    fn default() -> Self {
        Self {
            nodes: [Default::default(); 128],
            allocator: RangeAllocator::new(0..128),
            voxel_ids: [None; 127],
        }
    }
}

impl OctreePage {
    pub fn alloc_nodes(
        &mut self,
        count: usize,
    ) -> Result<&mut [OctreeNode], RangeAllocationError<usize>> {
        let range = self.allocator.allocate_range(count)?;
        Ok(&mut self.nodes[range])
    }

    pub fn free_range(&mut self, range: Range<usize>) {
        self.allocator.free_range(range);
    }

    pub fn voxel_id(&self, local_voxel_id: u8) -> Option<VoxelId> {
        if local_voxel_id == 0 {
            return None;
        }
        self.voxel_ids[local_voxel_id as usize - 1]
    }
}

#[repr(C, align(4))]
#[derive(Pod, Zeroable, Copy, Clone, Eq, PartialEq, Debug)]
pub struct OctreeNode {
    /// A pointer offset from this node to the contiguous child nodes.
    /// If [`OctreeNodeFlags::FAR`] is set, then the offset instead points to another pointer,
    /// which points to the contiguous children in another [`OctreePage`]. On 64bit platforms,
    /// the indirect pointer takes up two nodes.
    child_pointer: i8,
    flags: OctreeNodeFlags,
    valid_mask: u8,
    /// The local ID of the voxel, referencing [`OctreePage::voxel_ids`].
    page_voxel_id: u8,
}

impl Default for OctreeNode {
    fn default() -> Self {
        Self {
            child_pointer: 0,
            flags: OctreeNodeFlags::LEAF,
            valid_mask: 0,
            page_voxel_id: 0,
        }
    }
}

impl OctreeNode {
    /// SAFETY: Octree node must be internal, have a near (not far) child pointer, and be stored in an [`OctreePage`].
    #[inline(always)]
    unsafe fn children_near(&self) -> *const [Self] {
        debug_assert!(!self.flags.contains(OctreeNodeFlags::FAR));
        debug_assert!(self.valid_mask != 0);

        unsafe {
            (self as *const Self)
                .offset(self.child_pointer as isize)
                .cast_slice(self.valid_mask.count_ones() as usize)
        }
    }

    /// SAFETY: Octree node must be internal, have a far child pointer, and be stored in an [`OctreePage`].
    #[inline(always)]
    unsafe fn children_far(&self) -> *const [Self] {
        debug_assert!(self.flags.contains(OctreeNodeFlags::FAR));
        debug_assert!(self.valid_mask != 0);

        let indirect =
            unsafe { (self as *const Self).offset(self.child_pointer as isize) } as *const u32;

        #[cfg(target_pointer_width = "32")]
        let ptr = unsafe { *indirect };

        #[cfg(target_pointer_width = "64")]
        let ptr = unsafe {
            let (high, low) = (indirect.read(), indirect.offset(1).read());
            ((high as usize) << 32) | low as usize
        };

        (ptr as *const OctreeNode).cast_slice(self.valid_mask.count_ones() as usize)
    }

    /// SAFETY: Octree node must be internal and stored in an [`OctreePage`].
    unsafe fn children(&self) -> Option<*const [Self]> {
        if self.valid_mask == 0 {
            return None;
        }

        // SAFETY: Node has children (valid mask is non-zero) and far flag matches function requirements.
        Some(match self.flags.contains(OctreeNodeFlags::FAR) {
            true => unsafe { self.children_far() },
            false => unsafe { self.children_near() },
        })
    }

    /// Gets a pointer to the [`OctreePage`] this node is contained in.
    ///
    /// SAFETY: Octree node must be stored in an [`OctreePage`].
    unsafe fn page(&self) -> *const OctreePage {
        (self as *const Self)
            .map_addr(|addr| addr & !(512 - 1))
            .cast()
    }

    #[cfg(target_pointer_width = "32")]
    unsafe fn indirect_from_ptr(ptr: *const OctreeNode) -> Self {
        bytemuck::cast(ptr.addr())
    }

    #[cfg(target_pointer_width = "64")]
    unsafe fn indirect_from_ptr(ptr: *const OctreeNode) -> [Self; 2] {
        [
            bytemuck::cast((ptr.addr() >> 32) as u32),
            bytemuck::cast(ptr.addr() as u32),
        ]
    }
}

bitflags! {
    /// Status flags for an [`OctreeNode`].
    #[repr(transparent)]
    #[derive(Default, Debug, Copy, Clone, Eq, PartialEq, Pod, Zeroable)]
    pub struct OctreeNodeFlags: u8 {
        /// Indicates that [`OctreeNode::child_pointer`] points to an indirect node.
        const FAR = 1 << 0;
        /// Indicates that the current node is a leaf.
        const LEAF = 1 << 1;
        /// Indicates that the most common voxel in the node's descendants is air/`None`.
        /// [`OctreeNode::voxel`] will return the *second* most common voxel.
        const MINORITY = 1 << 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn children_near() {
        let mut page = OctreePage::default();
        page.nodes[0].child_pointer = 1;
        page.nodes[0].valid_mask = 0b11;
        page.nodes[1].valid_mask = 1;
        page.nodes[2].valid_mask = 2;

        let children = unsafe { page.nodes[0].children_near().as_ref().unwrap() };

        assert_eq!(children, &page.nodes[1..=2]);
    }

    #[test]
    fn children_far() {
        let mut page_1 = OctreePage::default();
        let mut page_2 = OctreePage::default();

        // Test node at P1[0]
        page_1.nodes[0].child_pointer = 1;
        page_1.nodes[0].flags.insert(OctreeNodeFlags::FAR);
        page_1.nodes[0].valid_mask = 0b11;

        // Set indirect at P1[1] (and P1[2] on 64bit platforms) pointing to P2[0].
        #[cfg(target_pointer_width = "32")]
        {
            page_1.nodes[1] = unsafe { OctreeNode::indirect_from_ptr(&page_2.nodes[0]) };
        }
        #[cfg(target_pointer_width = "64")]
        {
            let [high, low] = unsafe { OctreeNode::indirect_from_ptr(&page_2.nodes[0]) };
            page_1.nodes[1] = high;
            page_1.nodes[2] = low;
        }

        // Test data in P2.
        page_2.nodes[0].valid_mask = 1;
        page_2.nodes[1].valid_mask = 2;

        let children = unsafe { page_1.nodes[0].children_far().as_ref().unwrap() };

        assert_eq!(children, &page_2.nodes[0..=1]);
    }

    #[test]
    fn page() {
        let page = OctreePage::default();

        for node in &page.nodes {
            assert_eq!(unsafe { node.page() }, &page as *const OctreePage)
        }
    }

    #[test]
    fn new_page_alloc_nodes() {
        let mut octree = Octree::default();
        octree.new_page();

        assert_eq!(unsafe { *octree.root }, OctreeNode::default());
    }
}
