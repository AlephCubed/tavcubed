//! The world/realm that the game takes place in.

pub mod chunk_loading;
pub mod generation;
pub mod player;

use bevy_auto_plugin::prelude::AutoPlugin;

#[derive(AutoPlugin)]
#[auto_plugin(impl_plugin_trait)]
pub struct RealmPlugin;
