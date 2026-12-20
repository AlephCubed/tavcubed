use crate::buffer::QuadArena;
use crate::material::{ChunkMaterial, ChunkMaterialHandle};
use crate::mesh::ChunkLOD;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{self, VisibilityClass};
use bevy::core_pipeline::core_3d::{
    CORE_3D_DEPTH_FORMAT, Opaque3d, Opaque3dBatchSetKey, Opaque3dBinKey,
};
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::query::{QueryItem, ROQueryItem};
use bevy::ecs::system::SystemParamItem;
use bevy::ecs::system::lifetimeless::SRes;
use bevy::ecs::world::DeferredWorld;
use bevy::extract::MainEntityHashSet;
use bevy::extract::extract_component::ExtractComponent;
use bevy::extract::sync_component::SyncComponent;
use bevy::pbr::{PreparedMaterial, SetMeshViewBindGroup, SetMeshViewBindingArrayBindGroup};
use bevy::prelude::*;
use bevy::render::camera::{DirtySpecializations, PendingQueues};
use bevy::render::erased_render_asset::ErasedRenderAssets;
use bevy::render::extract_component::ExtractComponentPlugin;
use bevy::render::material_bind_groups::MaterialBindGroupAllocators;
use bevy::render::mesh::allocator::MeshSlabs;
use bevy::render::render_phase::{
    AddRenderCommand, BinnedRenderPhaseType, DrawFunctions, InputUniformIndex, PhaseItem,
    RenderCommand, RenderCommandResult, SetItemPipeline, TrackedRenderPass, ViewBinnedRenderPhases,
};
use bevy::render::render_resource::{
    Canonical, ColorTargetState, ColorWrites, CompareFunction, DepthStencilState, FragmentState,
    RenderPipelineDescriptor, Specializer, SpecializerKey, TextureFormat, VertexState,
};
use bevy::render::render_resource::{PipelineCache, RenderPipeline, Variants};
use bevy::render::view::{ExtractedView, RenderVisibleEntities};
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy_auto_plugin::prelude::*;
use std::any::TypeId;
use tavcubed_chunk::ChunkPos;
use tavcubed_chunk::DIAMETER;

#[derive(AutoPlugin)]
#[auto_add_plugin(plugin = TavCubedRenderPlugin)]
pub struct ChunkRenderPhasePlugin;

impl Plugin for ChunkRenderPhasePlugin {
    #[auto_plugin]
    fn build(&self, app: &mut App) {
        app.add_plugins(ExtractComponentPlugin::<ChunkMesh>::default());

        app.sub_app_mut(RenderApp)
            .init_resource::<ChunkPhasePipeline>()
            .init_resource::<PendingChunkPhaseItemQueues>()
            .add_systems(Render, queue_chunk_phase_item.in_set(RenderSystems::Queue))
            .add_render_command::<Opaque3d, DrawChunkMeshCommands>();
    }
}

#[derive(Component, Clone)]
#[require(VisibilityClass, ChunkLOD, ChunkPos, Aabb::from_min_max(Vec3::ZERO, Vec3::splat(DIAMETER as f32)))]
#[component(on_add = visibility::add_visibility_class::<ChunkMesh>, on_discard)]
pub struct ChunkMesh {
    pub allocation: offset_allocator::Allocation,
    pub quad_count: u32,
}

impl ChunkMesh {
    fn on_discard(mut world: DeferredWorld, ctx: HookContext) {
        let allocation = world.get::<ChunkMesh>(ctx.entity).unwrap().allocation;
        let mut arena = world.resource_mut::<QuadArena>();
        arena.free(allocation);
    }
}

impl SyncComponent<RenderApp> for ChunkMesh {
    type Target = ExtractedChunkMesh;
}

impl ExtractComponent<RenderApp> for ChunkMesh {
    type QueryData = &'static ChunkMesh;
    type QueryFilter = ();
    type Out = ExtractedChunkMesh;

    fn extract_component(item: QueryItem<'_, '_, Self::QueryData>) -> Option<Self::Out> {
        Some(item.clone().into())
    }
}

#[derive(Component, Clone)]
pub struct ExtractedChunkMesh {
    pub allocation: offset_allocator::Allocation,
    pub quad_count: u32,
}

impl From<ChunkMesh> for ExtractedChunkMesh {
    fn from(value: ChunkMesh) -> Self {
        Self {
            allocation: value.allocation,
            quad_count: value.quad_count,
        }
    }
}

struct SetChunkMaterialBindGroup<const I: usize>;

impl<P, const I: usize> RenderCommand<P> for SetChunkMaterialBindGroup<I>
where
    P: PhaseItem,
{
    type Param = (
        SRes<ChunkMaterialHandle>,
        SRes<ErasedRenderAssets<PreparedMaterial>>,
        SRes<MaterialBindGroupAllocators>,
    );
    type ViewQuery = ();
    type ItemQuery = ();

    fn render<'w>(
        _item: &P,
        _view: ROQueryItem<'w, '_, Self::ViewQuery>,
        _entity: Option<ROQueryItem<'w, '_, Self::ItemQuery>>,
        (handle, materials, allocators): SystemParamItem<'w, '_, Self::Param>,
        pass: &mut TrackedRenderPass<'w>,
    ) -> RenderCommandResult {
        let Some(material) = materials.into_inner().get(handle.0.id()) else {
            return RenderCommandResult::Skip;
        };

        let Some(allocator) = allocators.into_inner().get(&TypeId::of::<ChunkMaterial>()) else {
            return RenderCommandResult::Skip;
        };
        let Some(bind_group) = allocator.get(material.binding.group) else {
            return RenderCommandResult::Skip;
        };

        pass.set_bind_group(I, bind_group.bind_group().unwrap(), &[]);
        RenderCommandResult::Success
    }
}

struct DrawChunkMesh;

impl<P> RenderCommand<P> for DrawChunkMesh
where
    P: PhaseItem,
{
    type Param = ();
    type ViewQuery = ();
    type ItemQuery = &'static ChunkMesh;

    fn render<'w>(
        _item: &P,
        _view: ROQueryItem<'w, '_, Self::ViewQuery>,
        entity: Option<ROQueryItem<'w, '_, Self::ItemQuery>>,
        _param: SystemParamItem<'w, '_, Self::Param>,
        pass: &mut TrackedRenderPass<'w>,
    ) -> RenderCommandResult {
        let Some(entity) = entity else {
            return RenderCommandResult::Skip;
        };

        let chunk_offset: u32 = entity.allocation.offset;
        pass.set_immediates(0, bytemuck::bytes_of(&chunk_offset));

        pass.draw(0..6, 0..entity.quad_count);
        RenderCommandResult::Success
    }
}

type DrawChunkMeshCommands = (
    SetItemPipeline,
    SetMeshViewBindGroup<0>,
    SetMeshViewBindingArrayBindGroup<1>,
    SetChunkMaterialBindGroup<2>,
    DrawChunkMesh,
);

#[derive(Resource, Default, Deref, DerefMut)]
pub struct PendingChunkPhaseItemQueues(pub PendingQueues);

fn queue_chunk_phase_item(
    pipeline_cache: Res<PipelineCache>,
    mut pipeline: ResMut<ChunkPhasePipeline>,
    mut opaque_render_phases: ResMut<ViewBinnedRenderPhases<Opaque3d>>,
    opaque_draw_functions: Res<DrawFunctions<Opaque3d>>,
    views: Query<(&ExtractedView, &RenderVisibleEntities, &Msaa)>,
    dirty_specializations: Res<DirtySpecializations>,
    mut pending_chunk_phase_item_queues: ResMut<PendingChunkPhaseItemQueues>,
    mut mesh_instances_queued_this_iteration_scratch_space: Local<MainEntityHashSet>,
) {
    let draw_chunk_phase_item = opaque_draw_functions.read().id::<DrawChunkMeshCommands>();

    // Render to each camera.
    for (view, view_visible_entities, msaa) in views.iter() {
        let Some(opaque_phase) = opaque_render_phases.get_mut(&view.retained_view_entity) else {
            continue;
        };

        let Some(render_visible_mesh_entities) = view_visible_entities.get::<ChunkMesh>() else {
            continue;
        };

        let view_pending_chunk_phase_item_queues =
            pending_chunk_phase_item_queues.prepare_for_new_frame(view.retained_view_entity);

        // Re-specialization:
        for &main_entity in dirty_specializations
            .iter_to_dequeue(view.retained_view_entity, render_visible_mesh_entities)
        {
            opaque_phase.remove(main_entity);
        }

        // For each visible entity:
        for (render_entity, main_entity) in dirty_specializations.iter_to_queue(
            view.retained_view_entity,
            render_visible_mesh_entities,
            &view_pending_chunk_phase_item_queues.prev_frame,
            &mut mesh_instances_queued_this_iteration_scratch_space,
        ) {
            // Per view settings (hard-coded):
            let Ok(pipeline_id) = pipeline
                .variants
                .specialize(&pipeline_cache, ChunkPhaseKey(*msaa))
            else {
                continue;
            };

            opaque_phase.add(
                Opaque3dBatchSetKey {
                    draw_function: draw_chunk_phase_item,
                    pipeline: pipeline_id,
                    material_bind_group_index: None,
                    lightmap_slab: None,
                    slabs: MeshSlabs::default(),
                },
                Opaque3dBinKey {
                    asset_id: AssetId::<Mesh>::default().untyped(),
                },
                (*render_entity, *main_entity),
                InputUniformIndex::default(),
                BinnedRenderPhaseType::NonMesh,
            );
        }
    }
}

struct ChunkPhaseSpecializer;

#[derive(Resource)]
struct ChunkPhasePipeline {
    variants: Variants<RenderPipeline, ChunkPhaseSpecializer>,
}

impl FromWorld for ChunkPhasePipeline {
    fn from_world(world: &mut World) -> Self {
        let asset_server = world.resource::<AssetServer>();
        let shader = asset_server.load("shaders/chunk.wesl");

        // let layouts = world.resource::<MeshPipelineViewLayouts>();

        let base_descriptor = RenderPipelineDescriptor {
            label: Some("chunk render pipeline".into()),
            // Todo: layout: ,
            immediate_size: 4,
            vertex: VertexState {
                shader: shader.clone(),
                ..default()
            },
            fragment: Some(FragmentState {
                shader: shader.clone(),
                targets: vec![Some(ColorTargetState {
                    // Todo: Add HDR support.
                    format: TextureFormat::Rgba8UnormSrgb,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            // Doesn't support views without a depth buffer.
            depth_stencil: Some(DepthStencilState {
                format: CORE_3D_DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(CompareFunction::Always),
                stencil: default(),
                bias: default(),
            }),
            ..default()
        };

        let variants = Variants::new(ChunkPhaseSpecializer, base_descriptor);

        Self { variants }
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Hash, SpecializerKey)]
struct ChunkPhaseKey(Msaa);

impl Specializer<RenderPipeline> for ChunkPhaseSpecializer {
    type Key = ChunkPhaseKey;

    fn specialize(
        &self,
        key: Self::Key,
        descriptor: &mut RenderPipelineDescriptor,
    ) -> std::result::Result<Canonical<Self::Key>, BevyError> {
        descriptor.multisample.count = key.0.samples();
        Ok(key)
    }
}
