//! Mesh generation for chunks.

mod buffer;
mod material;
mod packed_data;

use crate::realm::block::data::BlockFace;
use crate::realm::block::data::registry::{BlockRegistry, BlockRegistryInner};
use crate::realm::chunk::mesh::buffer::{QuadAllocation, QuadArena};
use crate::realm::chunk::mesh::material::ChunkMaterialHandle;
use crate::realm::chunk::mesh::packed_data::{PackedVoxelData, VoxelData, pack};
use crate::realm::chunk::{Chunk, ChunkPlugin, ChunkPos, DIAMETER, OCTREE_DEPTH, VoxelGroupRef};
use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::Aabb;
use bevy::ecs::bundle::InsertMode;
use bevy::ecs::system::entity_command::insert;
use bevy::math::U8Vec2;
use bevy::mesh::{Indices, MeshVertexAttribute, PrimitiveTopology, VertexFormat};
use bevy::prelude::*;
use bevy::tasks::AsyncComputeTaskPool;
use bevy_auto_plugin::prelude::{auto_resource, auto_system};
use crossbeam_channel::{Receiver, Sender};

pub const INDICES_PER_FACE: usize = 6;
pub const VERTICES_PER_FACE: usize = 4;

#[derive(Component, Default, Debug)]
#[require(ChunkLOD, ChunkPos, Aabb::from_min_max(Vec3::ZERO, Vec3::splat(DIAMETER as f32)))]
pub struct ChunkMesh(pub Handle<Mesh>);

impl ChunkMesh {
    pub const ATTRIBUTE_PACKED_DATA: MeshVertexAttribute =
        MeshVertexAttribute::new("packed_data", 806567756968, VertexFormat::Uint32);
}

/// Stores the current level-of-detail that a [`Chunk`] should be meshed at.
///
/// Ranges from five (full detail) to zero (single cube).
#[doc(alias = "ChunkLevelOfDetail")]
#[derive(Component, Deref, Debug, Eq, PartialEq, Clone, Copy)]
pub struct ChunkLOD(u8);

impl Default for ChunkLOD {
    fn default() -> Self {
        Self((OCTREE_DEPTH + 1) as u8)
    }
}

impl ChunkLOD {
    pub fn new(lod: u8) -> Self {
        assert!(
            lod <= (OCTREE_DEPTH + 1) as u8,
            "LOD must be less than or equal to {}, got {}",
            OCTREE_DEPTH + 1,
            lod
        );
        Self(lod)
    }

    pub fn set(&mut self, lod: u8) {
        assert!(
            lod <= (OCTREE_DEPTH + 1) as u8,
            "LOD must be less than or equal to {}, got {}",
            OCTREE_DEPTH + 1,
            lod
        );
        self.0 = lod;
    }

    pub fn get(&self) -> u8 {
        self.0
    }
}

/// A channel to send finished meshes through to be applied.
#[derive(Resource)]
#[auto_resource(plugin = ChunkPlugin, init)]
struct ChunkMeshChannel {
    sender: Sender<ChunkMeshFinished>,
    receiver: Receiver<ChunkMeshFinished>,
}

impl Default for ChunkMeshChannel {
    fn default() -> Self {
        let (sender, receiver) = crossbeam_channel::unbounded();
        ChunkMeshChannel { sender, receiver }
    }
}

/// A message to send down the [`ChunkMeshChannel`].
struct ChunkMeshFinished {
    chunk: Entity,
    mesh: Mesh,
    quad_data: Vec<PackedVoxelData>,
}

/// Spins up meshing tasks for changed chunks.
#[auto_system(plugin = ChunkPlugin, schedule = Update, config(before = mesh_finished))]
fn mesh_changed_chunks(
    channel: Res<ChunkMeshChannel>,
    registry: Res<BlockRegistry>,
    chunks: Query<(Entity, &Chunk, &ChunkLOD), Or<(Changed<Chunk>, Changed<ChunkLOD>)>>,
) {
    let pool = AsyncComputeTaskPool::get();

    for (entity, chunk, lod) in &chunks {
        let sender = channel.sender.clone();

        trace!("Meshing {entity}");

        let chunk = chunk.clone();
        let lod = *lod;
        let registry = registry.clone();

        pool.spawn(async move {
            let (mesh, quad_data) = mesh_chunk(chunk, lod, &registry);

            _ = sender.send(ChunkMeshFinished {
                chunk: entity,
                mesh,
                quad_data,
            });
        })
        .detach();
    }
}

/// Creates a mesh from a chunk.
pub fn mesh_chunk(
    chunk: Chunk,
    lod: ChunkLOD,
    registry: &BlockRegistryInner,
) -> (Mesh, Vec<PackedVoxelData>) {
    let face_estimate = chunk.len() * 3; // Estimate half faces.

    let mut indices = Vec::with_capacity(face_estimate);
    let mut packed: Vec<PackedVoxelData> = Vec::with_capacity(face_estimate);

    for group in chunk.iter_depth(lod.0 as usize) {
        if group.voxel().is_none() {
            continue;
        }

        let data = VoxelData {
            position: group.pos(),
            size: U8Vec2::splat(group.size()),
            texture: registry[group.voxel().unwrap().id].texture,
        };

        if !group.right_is_some() {
            indices.extend(get_indices(packed.len() as u32 * 4));
            packed.push(pack(data, BlockFace::Right));
        }

        if !group.left_is_some() {
            indices.extend(get_indices(packed.len() as u32 * 4));
            packed.push(pack(data, BlockFace::Left));
        }

        if !group.up_is_some() {
            indices.extend(get_indices(packed.len() as u32 * 4));
            packed.push(pack(data, BlockFace::Top));
        }

        if !group.down_is_some() {
            indices.extend(get_indices(packed.len() as u32 * 4));
            packed.push(pack(data, BlockFace::Bottom));
        }

        if !group.backward_is_some() {
            indices.extend(get_indices(packed.len() as u32 * 4));
            packed.push(pack(data, BlockFace::Back));
        }

        if !group.forward_is_some() {
            indices.extend(get_indices(packed.len() as u32 * 4));
            packed.push(pack(data, BlockFace::Front));
        }
    }

    let mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_indices(Indices::U32(indices))
    .with_inserted_attribute(
        ChunkMesh::ATTRIBUTE_PACKED_DATA,
        vec![0u32; packed.len() * 4],
    );

    (mesh, packed)
}

/// Applies finished meshes to changed chunks.
#[auto_system(plugin = ChunkPlugin, schedule = Update, config(run_if = resource_exists::<QuadArena>))]
fn mesh_finished(
    mut commands: Commands,
    channel: Res<ChunkMeshChannel>,
    material: Res<ChunkMaterialHandle>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut arena: ResMut<QuadArena>,
    mut chunk_meshes: Query<&ChunkPos>,
) {
    for msg in channel.receiver.try_iter() {
        if msg.quad_data.is_empty() {
            trace!("Skipping empty chunk with ID {}", msg.chunk);
            commands
                .entity(msg.chunk)
                .remove::<(Mesh3d, QuadAllocation)>();
            continue;
        }

        let Ok(pos) = chunk_meshes.get_mut(msg.chunk) else {
            warn!("Mesh finished for deleted chunk with ID {}", msg.chunk);
            continue;
        };

        let allocation = match arena.upload(msg.quad_data) {
            Ok(alloc) => alloc,
            Err(e) => {
                error!("Unable to upload quad data: {e}");
                continue;
            }
        };

        trace!("Finished meshing chunk at {} with ID {}", pos.0, msg.chunk);

        let handle = meshes.add(msg.mesh);
        commands.entity(msg.chunk).queue_handled(
            insert(
                (
                    Mesh3d(handle),
                    MeshMaterial3d(material.0.clone()),
                    allocation.bundle(),
                ),
                InsertMode::Replace,
            ),
            |_error, _ctx| {
                error!("Unable to insert new mesh!");
            },
        );
    }
}

#[inline]
#[allow(clippy::identity_op)]
pub const fn get_indices(index: u32) -> [u32; INDICES_PER_FACE] {
    [
        index + 0,
        index + 3,
        index + 1,
        index + 1,
        index + 3,
        index + 2,
    ]
}
