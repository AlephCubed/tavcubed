//! Data and identifiers for blocks/voxels.
//!
//! In general, "block" refers to stable data stored on disk
//! while "voxel" refers to ephemeral data stored in memory,
//! although this distinction is somewhat fuzzy.

mod registry;

use bevy::prelude::*;
use namespaced_id::NamespacedId;
pub use registry::*;
use serde::Deserialize;
use std::num::NonZeroU16;

/// The *unstable* ID of a [`Block`]. This is determined at runtime by [`BlockRegistry::register`].
///
/// See [`BlockId`] for the block's stable ID.
#[derive(Deref, Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct VoxelId(NonZeroU16);

impl Default for VoxelId {
    fn default() -> Self {
        Self::new(1).unwrap()
    }
}

impl VoxelId {
    /// Creates a new voxel ID if the value is not zero.
    pub fn new(id: u16) -> Option<Self> {
        Some(Self(NonZeroU16::new(id)?))
    }
}

impl From<NonZeroU16> for VoxelId {
    fn from(value: NonZeroU16) -> Self {
        Self(value)
    }
}

/// The *stable* ID of a [`Block`]. This is determined by the [block data](Block),
/// and is constant across sessions.
///
/// See [`VoxelId`] for the block's unstable ID.
pub type BlockId = NamespacedId<Block>;

/// Global ephemeral data on a specific block type.
#[derive(Debug, Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Block {
    id: BlockId,
    pub name: String,
    pub texture: VoxelTexture,
}

impl Block {
    pub fn new(id: BlockId, name: String, texture: VoxelTexture) -> Block {
        Block { id, name, texture }
    }

    pub fn id(&self) -> &BlockId {
        &self.id
    }
}

/// Stores ephemeral texture ID(s) for a block. See [`BlockTexture`] for a stable equivalent.
#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum VoxelTexture {
    Uniform(u16),
    PerFace {
        top: u16,
        bottom: u16,
        right: u16,
        left: u16,
        back: u16,
        front: u16,
    },
}

impl VoxelTexture {
    #[inline]
    pub fn get_face(&self, face: BlockFace) -> u16 {
        match self {
            VoxelTexture::Uniform(i) => *i,
            VoxelTexture::PerFace {
                top,
                bottom,
                right,
                left,
                back,
                front,
            } => match face {
                BlockFace::Top => *top,
                BlockFace::Bottom => *bottom,
                BlockFace::Right => *left,
                BlockFace::Left => *right,
                BlockFace::Back => *back,
                BlockFace::Front => *front,
            },
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Debug)]
pub enum BlockFace {
    Top,
    Bottom,
    Right,
    Left,
    Back,
    Front,
}

/// Deserialized block config data. See [`Block`] for a [resolved](registry::BlockRegistryInner::register) equivalent.
#[derive(Deserialize, Debug, Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
struct BlockData {
    pub id: BlockId,
    pub name: String,
    pub texture: BlockTexture,
}

/// Stores ephemeral texture ID(s) for a block. See [`VoxelTexture`] for a stable equivalent.
#[derive(Deserialize, Debug, Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
#[serde(untagged)]
enum BlockTexture {
    Uniform(String),
    PerFace {
        top: String,
        bottom: String,
        right: String,
        left: String,
        back: String,
        front: String,
    },
}
