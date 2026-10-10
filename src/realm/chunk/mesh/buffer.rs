use crate::realm::chunk::mesh::material::ChunkMaterialPlugin;
use crate::realm::chunk::mesh::packed_data::PackedVoxelData;
use bevy::asset::RenderAssetUsages;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;
use bevy::extract::Extract;
use bevy::mesh::MeshTag;
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::render_asset::RenderAssets;
use bevy::render::renderer::RenderQueue;
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy_auto_plugin::prelude::*;
use std::collections::VecDeque;
use std::fmt::Formatter;
use std::sync::Mutex;

#[derive(AutoPlugin)]
#[auto_add_plugin(plugin = ChunkMaterialPlugin)]
pub struct ChunkMaterialBufferPlugin;

impl Plugin for ChunkMaterialBufferPlugin {
    #[auto_plugin]
    fn build(&self, app: &mut App) {
        app.get_sub_app_mut(RenderApp)
            .unwrap()
            .add_systems(ExtractSchedule, extract_changed_chunks);
    }
}

#[derive(Resource)]
pub struct QuadArena {
    allocator: offset_allocator::Allocator,
    buffer: Handle<ShaderBuffer>,
    pending: Mutex<Vec<Upload>>,
    retiring: VecDeque<(u64, offset_allocator::Allocation)>,
}

impl QuadArena {
    pub fn new(buffers: &mut Assets<ShaderBuffer>, quad_count: u32) -> Self {
        let buffer = buffers.add(ShaderBuffer::with_size(
            quad_count as u64 * size_of::<PackedVoxelData>() as u64,
            RenderAssetUsages::RENDER_WORLD,
        ));

        Self {
            allocator: offset_allocator::Allocator::new(quad_count),
            buffer,
            pending: Default::default(),
            retiring: Default::default(),
        }
    }

    pub fn buffer(&self) -> &Handle<ShaderBuffer> {
        &self.buffer
    }

    pub fn upload(
        &mut self,
        quad_data: Vec<PackedVoxelData>,
    ) -> Result<QuadAllocation, QuadArenaError> {
        let allocation = self
            .allocator
            .allocate(quad_data.len() as u32)
            .ok_or(QuadArenaError::NoSpace)?;

        self.pending.lock().unwrap().push(Upload {
            offset: allocation.offset,
            quad_data,
        });

        Ok(QuadAllocation(allocation))
    }

    pub fn free(&mut self, allocation: &QuadAllocation) {
        self.retiring.push_back((2, allocation.0))
    }

    fn update_retire_queue(&mut self) {
        if self.retiring.is_empty() {
            return;
        }

        let stop_index = self
            .retiring
            .iter()
            .position(|(frames, _)| *frames > 0)
            .unwrap_or(self.retiring.len());

        for (_, allocation) in self.retiring.range(..stop_index) {
            self.allocator.free(*allocation);
        }

        self.retiring.drain(..stop_index);

        for (frames, _) in &mut self.retiring {
            *frames -= 1;
        }
    }
}

#[derive(Eq, PartialEq, Copy, Clone, Debug)]
pub enum QuadArenaError {
    NoSpace,
}

impl std::fmt::Display for QuadArenaError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            QuadArenaError::NoSpace => write!(f, "No space available"),
        }
    }
}

impl std::error::Error for QuadArenaError {}

/// Chunk mesh data to upload to the GPU.
struct Upload {
    offset: u32,
    quad_data: Vec<PackedVoxelData>,
}

impl Upload {
    pub fn byte_offset(&self) -> u32 {
        self.offset * size_of::<PackedVoxelData>() as u32
    }
}

#[derive(Component, Copy, Clone)]
#[component(immutable, on_discard)]
pub struct QuadAllocation(offset_allocator::Allocation);

impl QuadAllocation {
    pub fn tag(&self) -> MeshTag {
        MeshTag::new(self.0.offset)
    }

    pub fn bundle(self) -> impl Bundle {
        (self, self.tag())
    }

    fn on_discard(mut world: DeferredWorld, ctx: HookContext) {
        let allocation = *world.get::<QuadAllocation>(ctx.entity).unwrap();
        let mut arena = world.resource_mut::<QuadArena>();
        arena.free(&allocation);
    }
}

// Added to ExtractSchedule in render world.
fn extract_changed_chunks(
    arena: Extract<Option<Res<QuadArena>>>,
    render_queue: Res<RenderQueue>,
    buffers: Res<RenderAssets<GpuShaderBuffer>>,
) {
    let Some(arena) = arena.as_ref() else {
        return;
    };

    let Some(buffer) = buffers.get(&arena.buffer) else {
        return;
    };

    let mut pending = arena.pending.lock().unwrap();
    for upload in pending.drain(..) {
        let bytes: &[u8] = bytemuck::cast_slice(&upload.quad_data);

        render_queue.write_buffer(&buffer.buffer, upload.byte_offset() as u64, bytes);
    }
}

#[auto_system(plugin = ChunkMaterialPlugin, schedule = Last, config(run_if = resource_exists::<QuadArena>))]
fn retire_old_chunks(mut arena: ResMut<QuadArena>) {
    arena.update_retire_queue();
}
