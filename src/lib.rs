mod debug;

use bevy::camera_controller::free_camera::FreeCameraPlugin;
use bevy::pbr::wireframe::WireframePlugin;
use bevy::prelude::*;
use bevy::render::settings::WgpuLimits;
use bevy::window::PresentMode;
use clap::Parser;

#[derive(Parser)]
struct Args {
    #[clap(long, env, default_value = "true")]
    vsync: bool,
    #[clap(long, env, default_value = "true")]
    bindless: bool,
}

pub fn app() -> App {
    let mut app = App::new();

    let args = Args::parse();

    app.add_plugins(
        DefaultPlugins
            .set(ImagePlugin::default_nearest())
            .set(WindowPlugin {
                primary_window: Some(Window {
                    present_mode: if args.vsync {
                        PresentMode::AutoVsync
                    } else {
                        PresentMode::AutoNoVsync
                    },
                    ..default()
                }),
                ..default()
            })
            .set(bevy::render::RenderPlugin {
                render_creation: bevy::render::settings::RenderCreation::Automatic(Box::new(
                    bevy::render::settings::WgpuSettings {
                        features: bevy::render::settings::WgpuFeatures::IMMEDIATES,
                        disabled_features: if args.bindless {
                            None
                        } else {
                            Some(bevy::render::settings::WgpuFeatures::TEXTURE_BINDING_ARRAY)
                        },
                        limits: WgpuLimits {
                            max_immediate_size: 4,
                            ..default()
                        },
                        ..default()
                    },
                )),
                ..default()
            }),
    )
    .add_plugins((FreeCameraPlugin, WireframePlugin::default()))
    .add_plugins((
        tavcubed_block::BlockRegistryPlugin,
        tavcubed_chunk::ChunkPlugin,
        tavcubed_realm::RealmPlugin,
        tavcubed_realm::player::PlayerPlugin,
        tavcubed_render::TavCubedRenderPlugin,
    ))
    .add_plugins(debug::DebugPlugin);

    app
}
