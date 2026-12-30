use std::{
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use coral_command::{
    CommandDispatcher,
    list::{self, usage::ResourceMonitor},
};
use coral_protocol::packets::play::{
    entity::{EntityAnimationType, EntityMetadata, TileEntity},
    game::EntityStatusType,
    movement::MovementBroadcast,
};
use coral_server::{
    mob::MobRegistry,
    ops::OpsFile,
    player::{Player, registry::PlayerRegistry},
    projectile::ProjectileKind,
    tile_entities::TileEntityStore,
    whitelist::WhitelistFile,
};
use coral_types::{
    BedUpdate, BlockActionEvent, BlockUpdate, BreakAnimation, DamageEvent, DespawnEntity,
    EntityStatusBroadcast, EntityVelocityUpdate, EquipmentUpdate, ExplosionEvent, ExplosionRequest,
    FallingMove, FallingSpawn, GamemodeUpdate, ItemDrop, ItemPickup, ItemRest, KickRequest,
    MobAttackBroadcast, MobDeath, MobMoveBroadcast, MobSpawnBroadcast, ParticleEffect, PingUpdate,
    PrivateMessage, ProjectileMove, SignUpdate, SoundEffect, SplashEffect, TeleportRequest,
    TimeUpdate, TntPrime, WorldEffectEvent, XpOrbMove, XpOrbSpawn, XpPickup,
};
use coral_world::{spawn::SpawnPos, weather::WeatherState, world::World};
use tokio::sync::{
    RwLock,
    broadcast::{Sender, channel},
};
use uuid::Uuid;

pub type JoinLeave = (Player, bool);
type AnimationUpdate = (i32, EntityAnimationType);
type EntityStatusUpdate = (i32, EntityStatusType);
type ProjectileSpawn = (i32, i32, ProjectileKind, f64, f64, f64, f64, f64, f64);
pub type BlockEntityUpdate = (i32, i32, i32, u8, TileEntity);

#[derive(Clone)]
pub struct Channels {
    pub chat_tx: Arc<Sender<String>>,
    pub join_tx: Arc<Sender<JoinLeave>>,
    pub pos_tx: Arc<Sender<MovementBroadcast>>,
    pub gm_tx: Arc<Sender<GamemodeUpdate>>,
    pub ping_tx: Arc<Sender<PingUpdate>>,
    pub block_tx: Arc<Sender<BlockUpdate>>,
    pub break_tx: Arc<Sender<BreakAnimation>>,
    pub anim_tx: Arc<Sender<AnimationUpdate>>,
    pub meta_tx: Arc<Sender<EntityMetadata>>,
    pub dmg_tx: Arc<Sender<DamageEvent>>,
    pub item_tx: Arc<Sender<ItemDrop>>,
    pub item_rest_tx: Arc<Sender<ItemRest>>,
    pub despawn_tx: Arc<Sender<DespawnEntity>>,
    pub pickup_tx: Arc<Sender<ItemPickup>>,
    pub time_tx: Arc<Sender<TimeUpdate>>,
    pub weather_tx: Arc<Sender<WeatherState>>,
    pub tick_tx: Arc<Sender<()>>,
    pub status_tx: Arc<Sender<EntityStatusUpdate>>,
    pub equip_tx: Arc<Sender<EquipmentUpdate>>,
    pub sound_tx: Arc<Sender<SoundEffect>>,
    pub shutdown_tx: Arc<Sender<bool>>,
    pub stop_tx: Arc<Sender<Option<PathBuf>>>,
    pub particle_tx: Arc<Sender<ParticleEffect>>,
    pub projectile_spawn_tx: Arc<Sender<ProjectileSpawn>>,
    pub projectile_move_tx: Arc<Sender<ProjectileMove>>,
    pub splash_effect_tx: Arc<Sender<SplashEffect>>,
    pub xp_orb_spawn_tx: Arc<Sender<XpOrbSpawn>>,
    pub xp_orb_move_tx: Arc<Sender<XpOrbMove>>,
    pub xp_pickup_tx: Arc<Sender<XpPickup>>,
    pub bed_tx: Arc<Sender<BedUpdate>>,
    pub wake_tx: Arc<Sender<()>>,
    pub private_msg_tx: Arc<Sender<PrivateMessage>>,
    pub teleport_rq_tx: Arc<Sender<TeleportRequest>>,
    pub kick_rq_tx: Arc<Sender<KickRequest>>,
    pub sign_update_tx: Arc<Sender<SignUpdate>>,
    pub velocity_broadcast_tx: Arc<Sender<EntityVelocityUpdate>>,
    pub block_action_tx: Arc<Sender<BlockActionEvent>>,
    pub furnace_update_tx: Arc<Sender<(i32, i32, i32)>>,
    pub difficulty_tx: Arc<Sender<u8>>,
    pub explosion_rq_tx: Arc<Sender<ExplosionRequest>>,
    pub explosion_tx: Arc<Sender<ExplosionEvent>>,
    pub falling_spawn_tx: Arc<Sender<FallingSpawn>>,
    pub falling_move_tx: Arc<Sender<FallingMove>>,
    pub tnt_prime_tx: Arc<Sender<TntPrime>>,
    pub mob_spawn_tx: Arc<Sender<MobSpawnBroadcast>>,
    pub mob_move_tx: Arc<Sender<MobMoveBroadcast>>,
    pub mob_attack_tx: Arc<Sender<MobAttackBroadcast>>,
    pub mob_death_tx: Arc<Sender<MobDeath>>,
    pub entity_status_tx: Arc<Sender<EntityStatusBroadcast>>,
    pub world_effect_tx: Arc<Sender<WorldEffectEvent>>,
    pub arrow_stuck_tx: Arc<Sender<Uuid>>,
    pub impulse_tx: Arc<Sender<(Uuid, f64, f64, f64)>>,
    pub ignite_tx: Arc<Sender<(Uuid, u32)>>,
    pub block_entity_tx: Arc<Sender<BlockEntityUpdate>>,
}
impl Channels {
    pub fn new() -> Self {
        Self {
            chat_tx: Arc::new(channel::<String>(50).0),
            join_tx: Arc::new(channel::<JoinLeave>(16).0),
            pos_tx: Arc::new(channel::<MovementBroadcast>(100).0),
            gm_tx: Arc::new(channel::<GamemodeUpdate>(16).0),
            ping_tx: Arc::new(channel::<PingUpdate>(16).0),
            block_tx: Arc::new(channel::<BlockUpdate>(100).0),
            break_tx: Arc::new(channel::<BreakAnimation>(100).0),
            anim_tx: Arc::new(channel::<AnimationUpdate>(100).0),
            meta_tx: Arc::new(channel::<EntityMetadata>(100).0),
            dmg_tx: Arc::new(channel::<DamageEvent>(100).0),
            item_tx: Arc::new(channel::<ItemDrop>(1000).0),
            item_rest_tx: Arc::new(channel::<ItemRest>(1000).0),
            despawn_tx: Arc::new(channel::<DespawnEntity>(50).0),
            pickup_tx: Arc::new(channel::<ItemPickup>(100).0),
            time_tx: Arc::new(channel::<TimeUpdate>(1).0),
            weather_tx: Arc::new(channel::<WeatherState>(1).0),
            tick_tx: Arc::new(channel(5).0),
            status_tx: Arc::new(channel::<EntityStatusUpdate>(100).0),
            equip_tx: Arc::new(channel::<EquipmentUpdate>(100).0),
            sound_tx: Arc::new(channel::<SoundEffect>(100).0),
            shutdown_tx: Arc::new(channel::<bool>(1).0),
            stop_tx: Arc::new(channel::<Option<PathBuf>>(1).0),
            particle_tx: Arc::new(channel::<ParticleEffect>(100).0),
            projectile_spawn_tx: Arc::new(channel::<ProjectileSpawn>(100).0),
            projectile_move_tx: Arc::new(channel::<ProjectileMove>(200).0),
            splash_effect_tx: Arc::new(channel::<SplashEffect>(100).0),
            xp_orb_spawn_tx: Arc::new(channel::<XpOrbSpawn>(100).0),
            xp_orb_move_tx: Arc::new(channel::<XpOrbMove>(200).0),
            xp_pickup_tx: Arc::new(channel::<XpPickup>(100).0),
            bed_tx: Arc::new(channel::<BedUpdate>(50).0),
            wake_tx: Arc::new(channel::<()>(4).0),
            private_msg_tx: Arc::new(channel::<PrivateMessage>(50).0),
            teleport_rq_tx: Arc::new(channel::<TeleportRequest>(5).0),
            kick_rq_tx: Arc::new(channel::<KickRequest>(5).0),
            sign_update_tx: Arc::new(channel::<SignUpdate>(5).0),
            velocity_broadcast_tx: Arc::new(channel::<EntityVelocityUpdate>(100).0),
            block_action_tx: Arc::new(channel::<BlockActionEvent>(30).0),
            furnace_update_tx: Arc::new(channel::<(i32, i32, i32)>(100).0),
            difficulty_tx: Arc::new(channel::<u8>(4).0),
            explosion_rq_tx: Arc::new(channel::<ExplosionRequest>(16).0),
            explosion_tx: Arc::new(channel::<ExplosionEvent>(16).0),
            falling_spawn_tx: Arc::new(channel::<FallingSpawn>(256).0),
            falling_move_tx: Arc::new(channel::<FallingMove>(1024).0),
            tnt_prime_tx: Arc::new(channel::<TntPrime>(256).0),
            mob_spawn_tx: Arc::new(channel::<MobSpawnBroadcast>(256).0),
            mob_move_tx: Arc::new(channel::<MobMoveBroadcast>(2048).0),
            mob_attack_tx: Arc::new(channel::<MobAttackBroadcast>(256).0),
            mob_death_tx: Arc::new(channel::<MobDeath>(256).0),
            entity_status_tx: Arc::new(channel::<EntityStatusBroadcast>(256).0),
            world_effect_tx: Arc::new(channel::<WorldEffectEvent>(1000).0),
            arrow_stuck_tx: Arc::new(channel::<Uuid>(100).0),
            impulse_tx: Arc::new(channel::<(Uuid, f64, f64, f64)>(100).0),
            ignite_tx: Arc::new(channel::<(Uuid, u32)>(100).0),
            block_entity_tx: Arc::new(channel::<BlockEntityUpdate>(100).0),
        }
    }
}

pub mod updater;

pub fn world_path(name: &str) -> std::io::Result<&Path> {
    let world_path = Path::new(name);

    if name.ends_with('/')
        || name.ends_with('\\')
        || world_path.components().count() != 1
        || !matches!(world_path.components().next(), Some(Component::Normal(_)))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "Invalid world name {:?}: world_name must be a single directory name",
                name
            ),
        ));
    }
    Ok(world_path)
}

pub async fn register_commands(
    dispatcher: &Arc<CommandDispatcher>,
    channels: &Channels,
    player_registry: &Arc<PlayerRegistry>,
    mob_registry: &Arc<MobRegistry>,
    ops: &Arc<RwLock<OpsFile>>,
    whitelist: &Arc<RwLock<WhitelistFile>>,
    resource_monitor: &Arc<ResourceMonitor>,
    spawn_point: &Arc<RwLock<SpawnPos>>,
    world_dir: &Arc<PathBuf>,
    world: &Arc<World>,
    tile_entities: &Arc<RwLock<TileEntityStore>>,
) {
    dispatcher.register(list::version::command()).await;
    dispatcher
        .register(list::summon::command(
            player_registry.clone(),
            mob_registry.clone(),
            channels.mob_spawn_tx.clone(),
        ))
        .await;
    dispatcher
        .register(list::player_list::command(player_registry.clone()))
        .await;
    dispatcher
        .register(list::gamemode::command(
            player_registry.clone(),
            channels.gm_tx.clone(),
        ))
        .await;
    dispatcher
        .register(list::kill::command(
            player_registry.clone(),
            channels.dmg_tx.clone(),
        ))
        .await;
    dispatcher
        .register(list::op::command(player_registry.clone(), ops.clone()))
        .await;
    dispatcher
        .register(list::deop::command(player_registry.clone(), ops.clone()))
        .await;
    dispatcher
        .register(list::whitelist::command(
            player_registry.clone(),
            whitelist.clone(),
        ))
        .await;
    dispatcher.register(list::say::command()).await;
    dispatcher
        .register(list::msg::command(
            player_registry.clone(),
            channels.private_msg_tx.clone(),
        ))
        .await;
    dispatcher
        .register(list::reply::command(
            player_registry.clone(),
            channels.private_msg_tx.clone(),
        ))
        .await;
    dispatcher
        .register(list::usage::command(resource_monitor.clone()))
        .await;
    dispatcher
        .register(
            list::setworldspawn::command(
                player_registry.clone(),
                spawn_point.clone(),
                world_dir.clone(),
            )
            .await,
        )
        .await;
    dispatcher
        .register(list::teleport::command(
            player_registry.clone(),
            channels.teleport_rq_tx.clone(),
        ))
        .await;
    dispatcher
        .register(list::kick::command(
            player_registry.clone(),
            channels.kick_rq_tx.clone(),
        ))
        .await;
    dispatcher
        .register(list::ping::command(player_registry.clone()))
        .await;
    dispatcher
        .register(list::time::command(world.time.clone()))
        .await;
    dispatcher
        .register(list::difficulty::command(
            channels.difficulty_tx.clone(),
            world.difficulty.clone(),
        ))
        .await;
    dispatcher
        .register(list::stop::command(channels.stop_tx.clone()))
        .await;
    dispatcher
        .register(list::save_all::command(
            world.clone(),
            world_dir.as_ref().clone(),
            tile_entities.clone(),
        ))
        .await;
}

#[cfg(test)]
mod tests {
    use super::world_path;
    use std::path::Path;

    #[test]
    fn valid_world_name() {
        assert_eq!(world_path("world").unwrap(), Path::new("world"));
    }

    #[test]
    fn invalid_world_name() {
        assert!(world_path("world/").is_err());
        assert!(world_path("world\\").is_err());
        assert!(world_path("/world").is_err());
        assert!(world_path("../world").is_err());
        assert!(world_path("foo/bar").is_err());
        assert!(world_path("./world").is_err());
        assert!(world_path("..").is_err());
        assert!(world_path(".").is_err());
        assert!(world_path("").is_err());
    }
}
