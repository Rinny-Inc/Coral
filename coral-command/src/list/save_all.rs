use std::{path::PathBuf, sync::Arc, time::Instant};

use coral_protocol::packets::play::chat::builder::ChatBuilder;
use coral_server::tile_entities::{TileEntityStore, prepare_save};
use coral_world::world::World;
use tokio::sync::RwLock;

use crate::{Command, CommandResult, make_handler};

pub fn command(
    world: Arc<World>,
    world_dir: PathBuf,
    tile_entities: Arc<RwLock<TileEntityStore>>,
) -> Command {
    Command {
        name: "save-all",
        aliases: vec!["save"],
        description: "Write the world to disk now",
        usage: "/save-all",
        handler: make_handler(move |ctx| {
            let world = world.clone();
            let world_dir = world_dir.clone();
            let tile_entities = tile_entities.clone();
            async move {
                if !ctx.is_op {
                    return CommandResult::NoPermission;
                }
                let started = Instant::now();
                let by_chunk = prepare_save(&world, &tile_entities).await;
                world.save(&world_dir, &by_chunk).await;

                CommandResult::Success(ChatBuilder::plain_json(&format!(
                    "Saved the world in {}ms",
                    started.elapsed().as_millis()
                )))
            }
        }),
    }
}
