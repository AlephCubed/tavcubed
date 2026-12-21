use bitflags::bitflags;
use glam::U8Vec3;
use smallvec::{SmallVec, smallvec};
use std::collections::HashMap;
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

    #[must_use]
    pub fn get_block(&self, position: U8Vec3) -> Option<VoxelId> {
        let mut current = self.root();

        for depth in 0..=MAX_DEPTH {
            if current.is_uniform() {
                return current.voxel_id;
            }

            match current.get_child_index(position, depth) {
                Some(index) => current = &self.nodes[index as usize],
                None => return None,
            }
        }

        unreachable!()
    }

    pub fn set_block(&mut self, position: U8Vec3, voxel_id: Option<VoxelId>) -> Option<VoxelId> {
        if self.nodes.is_empty() {
            match voxel_id {
                Some(_) => self.nodes.push(OctreeNode::default()),
                None => return None,
            }
        }

        self.set_block_helper(position, voxel_id, 0, 0)
    }

    fn set_block_helper(
        &mut self,
        position: U8Vec3,
        voxel_id: Option<VoxelId>,
        depth: u8,
        current: u16,
    ) -> Option<VoxelId> {
        if depth == MAX_DEPTH {
            // Reached single voxel.
            return std::mem::replace(&mut self[current].voxel_id, voxel_id);
        }

        if self[current].is_uniform() && self[current].voxel_id == voxel_id {
            // Block already set.
            return voxel_id;
        }

        let octant = OctreeNode::get_child_octant(position, depth);

        let child_index = self[current]
            .get_child_index(position, depth)
            .unwrap_or_else(|| self.create_child(current, octant));

        let existing_block = self.set_block_helper(position, voxel_id, depth + 1, child_index);

        if self[current].voxel_id.is_none() {
            self[current].voxel_id = self[child_index].voxel_id;
            self[current].flags.insert(OctreeNodeFlags::MINORITY);
        } else {
            self.update_node(current);
        }

        existing_block
    }

    fn create_child(&mut self, parent_index: u16, child_octant: u8) -> u16 {
        let children = self.children(parent_index).to_vec();
        let new_children_index = self.nodes.len() as u16;
        let parent = &mut self.nodes[parent_index as usize];

        debug_assert!((parent.child_mask & (1 << child_octant)) == 0);
        parent.child_mask |= 1 << child_octant;
        parent.children_index = new_children_index;

        let relative_index = parent.get_relative_child_index(child_octant).unwrap() as usize;

        self.nodes.reserve(children.len() + 1);
        self.nodes.extend_from_slice(&children[..relative_index]);
        let new_node_index = self.nodes.len() as u16;
        self.nodes.push(OctreeNode::default());
        self.nodes.extend_from_slice(&children[relative_index..]);

        new_node_index
    }

    fn update_node(&mut self, node_index: u16) {
        if self[node_index].is_uniform() {
            return;
        }

        let mut counts = HashMap::with_capacity(8);

        for child in self.children(node_index) {
            debug_assert!(child.voxel_id != None);

            let count = counts.entry(child.voxel_id).or_insert(0);
            *count += 1;
        }

        let (voxel_id, count) = counts
            .iter()
            .reduce(|a, b| match b.1 > a.1 {
                true => b,
                false => a,
            })
            .unwrap();

        println!("Updating parent.");

        let node = &mut self[node_index];
        node.voxel_id = *voxel_id;
        node.flags.set(OctreeNodeFlags::MINORITY, *count < 4);

        if *count == 8 {
            node.child_mask = 0;
            node.children_index = 0;
        }
    }

    fn children(&self, node_index: u16) -> &[OctreeNode] {
        let indices = self.nodes[node_index as usize].get_children_indices();
        &self.nodes[indices.start as usize..indices.end as usize]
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

    fn get_children_indices(&self) -> Range<u16> {
        self.children_index..(self.children_index + self.child_count() as u16)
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
    use itertools::iproduct;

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

    #[test]
    fn get_block_empty() {
        let octree = Octree::default();

        for (x, y, z) in iproduct!(0..32, 0..32, 0..32) {
            assert_eq!(octree.get_block(U8Vec3::new(x, y, z)), None);
        }
    }

    #[test]
    fn get_block_full() {
        let octree = Octree::filled(Some(VoxelId::default()));

        for (x, y, z) in iproduct!(0..32, 0..32, 0..32) {
            assert_eq!(
                octree.get_block(U8Vec3::new(x, y, z)),
                Some(VoxelId::default())
            );
        }
    }

    #[test]
    fn set_block_single() {
        for (x, y, z) in iproduct!(0..32, 0..32, 0..32) {
            let set_pos = U8Vec3::new(x, y, z);
            let mut octree = Octree::default();
            assert_eq!(octree.set_block(set_pos, Some(VoxelId::default())), None);

            assert_eq!(octree.nodes.len(), MAX_DEPTH as usize + 1);
            assert_eq!(octree.get_block(set_pos), Some(VoxelId::default()));

            for (x, y, z) in iproduct!(0..32, 0..32, 0..32) {
                let get_pos = U8Vec3::new(x, y, z);

                if set_pos == get_pos {
                    continue;
                }

                assert_eq!(octree.get_block(get_pos), None);
            }
        }
    }

    #[test]
    fn merge_blocks() {
        let mut octree = Octree::default();

        for (x, y, z) in iproduct!(0..2, 0..2, 0..2) {
            octree.set_block(U8Vec3::new(x, y, z), Some(VoxelId::default()));
            assert_eq!(
                octree.get_block(U8Vec3::new(x, y, z)),
                Some(VoxelId::default())
            );
            println!();
        }

        for (i, node) in octree.nodes.iter().enumerate() {
            println!("{i:<2} {:?}", node);
        }

        assert_eq!(octree.nodes.len(), MAX_DEPTH as usize);
    }
}
