use bitflags::bitflags;
use glam::U8Vec3;
use smallvec::{SmallVec, smallvec};
use std::ops::{Index, IndexMut, Range};
use tavcubed_block::VoxelId;

const MAX_DEPTH: u8 = 5;

/// Ensures the small vec always takes up the same amount of space as a normal vec.
const INLINE_CAP: usize = (2 * size_of::<usize>()) / size_of::<OctreeNode>();

pub struct Octree {
    nodes: SmallVec<[OctreeNode; INLINE_CAP]>,
}

impl Default for Octree {
    fn default() -> Self {
        Self::filled(None)
    }
}

impl Octree {
    #[must_use]
    pub fn filled(voxel_id: Option<VoxelId>) -> Self {
        Self {
            nodes: smallvec![OctreeNode::filled(voxel_id)],
        }
    }

    #[must_use]
    pub fn root(&'_ self) -> &'_ OctreeNode {
        self.nodes.first().unwrap()
    }
}

impl Index<u16> for Octree {
    type Output = OctreeNode;

    fn index(&self, index: u16) -> &Self::Output {
        &self.nodes[index as usize]
    }
}

impl IndexMut<u16> for Octree {
    fn index_mut(&mut self, index: u16) -> &mut Self::Output {
        &mut self.nodes[index as usize]
    }
}

#[derive(Default, Copy, Clone, Eq, PartialEq, Debug)]
pub struct OctreeNode {
    children_index: u16,
    flags: OctreeNodeFlags,
    child_mask: u8,
    voxel_id: Option<VoxelId>,
}

impl OctreeNode {
    #[must_use]
    fn filled(voxel_id: Option<VoxelId>) -> Self {
        Self {
            voxel_id,
            ..Default::default()
        }
    }

    #[must_use]
    #[inline(always)]
    fn child_count(&self) -> u32 {
        self.child_mask.count_ones()
    }

    #[doc(alias = "is_leaf")]
    #[must_use]
    #[inline(always)]
    fn is_uniform(&self) -> bool {
        self.child_count() == 0
    }

    #[must_use]
    #[inline]
    fn get_child_octant(position: U8Vec3, depth: u8) -> u8 {
        debug_assert!(depth < MAX_DEPTH);

        let x = (position.x >> (MAX_DEPTH - depth - 1)) & 1;
        let y = (position.y >> (MAX_DEPTH - depth - 1)) & 1;
        let z = (position.z >> (MAX_DEPTH - depth - 1)) & 1;

        x | y << 1 | z << 2
    }

    #[must_use]
    #[inline]
    fn get_relative_child_index(&self, child_octant: u8) -> Option<u8> {
        if (self.child_mask & (1 << child_octant)) == 0 {
            return None;
        }

        Some(
            self.child_mask
                .unbounded_shl(8 - child_octant as u32)
                .count_ones() as u8,
        )
    }
    #[must_use]
    fn get_child_index(&self, position: U8Vec3, depth: u8) -> Option<u16> {
        let octant = Self::get_child_octant(position, depth);
        let relative_index = self.get_relative_child_index(octant)?;
        Some(self.children_index + relative_index as u16)
    }
}

bitflags! {
    /// Status flags for an [`OctreeNode`].
    #[derive(Default, Debug, Copy, Clone, Eq, PartialEq)]
    pub struct OctreeNodeFlags: u8 {
        /// Indicates that the most common voxel in the node's descendants is air/`None`.
        /// [`OctreeNode::voxel`] will return the *second* most common voxel.
        const MINORITY = 1 << 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_octants_at_boundary(depth: u8, lo: u8, hi: u8) {
        let cases = [
            (U8Vec3::new(lo, lo, lo), 0),
            (U8Vec3::new(hi, lo, lo), 1),
            (U8Vec3::new(lo, hi, lo), 2),
            (U8Vec3::new(hi, hi, lo), 3),
            (U8Vec3::new(lo, lo, hi), 4),
            (U8Vec3::new(hi, lo, hi), 5),
            (U8Vec3::new(lo, hi, hi), 6),
            (U8Vec3::new(hi, hi, hi), 7),
        ];

        for (pos, expected_octant) in cases {
            assert_eq!(
                OctreeNode::get_child_octant(pos, depth),
                expected_octant,
                "Failed at depth {depth} for pos {pos:?}"
            );
        }
    }

    #[test]
    fn get_child_octant_all_depths() {
        assert_octants_at_boundary(0, 15, 16);
        assert_octants_at_boundary(1, 7, 8);
        assert_octants_at_boundary(2, 3, 4);
        assert_octants_at_boundary(3, 1, 2);
        assert_octants_at_boundary(4, 0, 1);
    }
}
