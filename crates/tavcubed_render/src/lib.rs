mod buffer;
pub mod material;
pub mod mesh;
mod packed_data;
mod phase;

use bevy_auto_plugin::prelude::*;

#[derive(AutoPlugin, Default)]
#[auto_plugin(impl_plugin_trait)]
pub struct TavCubedRenderPlugin;
