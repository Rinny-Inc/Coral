use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use coral::updater::RestartPlan;
use coral_command::{
    CommandContext, CommandDispatcher, CommandResult, list::usage::ResourceMonitor,
};
use coral_protocol::packets::play::{
    chat::builder::{ChatBuilder, ChatColor},
    entity::{EntityMetadata, MetadataValue, TileEntity, block_entity_action},
    inventory::ItemStack,
};
use coral_server::{
    beacon,
    bounding_box::EntityBounds,
    brewing::{brew_result, worth_brewing},
    effects::EffectKind,
    enchantment::effect::{
        self, Harm, THORNS_EXTRA_DURABILITY, apply_protection, thorns_damage, thorns_procs,
    },
    entity_sync::{Encoded, encode, needs_sync},
    entity_tracker::{EntityTracker, TrackedEntity},
    experience::{XpOrb, orb_split},
    explosion::{
        blast_reach, destroyed_blocks, drop_chance, entity_effect, entity_radius,
        explosion_resistance, exposure,
    },
    falling::{
        FallingEntity, FallingKind, MAX_FALL_TICKS, TNT_POWER, bounce as falling_bounce,
        can_fall_through, chained_fuse, should_start_falling, spawn_object_data, spawn_object_type,
        step as falling_step, tnt_launch_velocity,
    },
    fishing::{MAX_BITE_TICKS, MIN_BITE_TICKS, bite_delay, catchable_ticks},
    growth::{self, FarmlandOutcome, ReedOutcome, farmland_outcome, reed_outcome},
    items::{
        ItemRegistry,
        armor::{self, apply_armor_reduction, armor_durability_cost},
        drops::{DroppedItems, block_drop},
        physics::{ItemMotion, step as item_step},
    },
    mob::{MobRegistry, ai::tick_mob, kill},
    player::{
        Player,
        registry::{NearbyPlayer, PlayerPositions, PlayerRegistry, next_entity_id},
    },
    projectile::{
        self, ARROW_GROUND_LIFETIME_TICKS, Arrow, ENDER_EYE_DROP_IN_FIVE, Flight,
        LARGE_FIREBALL_DAMAGE, LARGE_FIREBALL_POWER, OWNER_GRACE_TICKS, Projectile, ProjectileKind,
        SMALL_FIREBALL_DAMAGE, advance, arrow_critical_bonus_range, arrow_damage,
    },
    smelting::{can_smelt_into, fuel_burn_ticks, fuel_residue, furnace_needs_tick, smelt_result},
    tile_entities::{TileEntityStore, prepare_save},
    voxel_walk::{self, MAX_BLOCKS_PER_STEP, VoxelWalk},
};
use coral_types::{
    DespawnEntity, ExplosionEvent, GameMode, dist3,
    ext::TicksExt,
    ids::{blocks, effects as effects_ids, items, particles},
};
use coral_world::{
    blocks::{Block, fluid::occludes_ray, registry::BlockRegistry},
    nbt::NbtTag,
    random_tick,
    weather::{Weather, WeatherState},
    world::World,
};
use rand::RngExt;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    sync::{RwLock, broadcast::Sender},
    time::interval,
};
use uuid::Uuid;

use crate::{
    Channels,
    fluid_sim::{FluidQueue, queue_fluid_update},
};

const SPLASH_RADIUS: f64 = 4.0;
const ARROW_SCAN_RADIUS: f64 = 2.0;
const ORB_PICKUP_RADIUS: f64 = 1.0;
const ARROW_HIT_MARGIN: f64 = 0.3;

const RANDOM_TICK_CHUNK_RADIUS: i32 = 8;
const RANDOM_TICK_INDEX_BUILDS_PER_TICK: usize = 4;

/// Why the server is stopping
#[derive(PartialEq)]
enum Stop {
    Exit,
    /// Re-exec this binary
    /// The path comes from the updater rather than from `current_exe()` see [`coral::updater::RestartRequest`]
    Restart(PathBuf),
}

pub fn spawn_shutdown_task(
    shutdown_signal: Arc<Sender<bool>>,
    stop_tx: Arc<Sender<Option<PathBuf>>>,
    chat_tx: Arc<Sender<String>>,
    restart_grace: Duration,
    restart_plan: RestartPlan,
    player_registry: Arc<PlayerRegistry>,
    world: Arc<World>,
    world_dir: PathBuf,
    tile_entities: Arc<RwLock<TileEntityStore>>,
) {
    let mut stop_rx = stop_tx.subscribe();
    tokio::spawn(async move {
        drop(stop_tx);
        let stop = tokio::select! {
            _ = tokio::signal::ctrl_c() => Stop::Exit,
            Ok(exe_opt) = stop_rx.recv() => {
                if let Some(exe) = exe_opt {
                    warn_players(&chat_tx, &player_registry, restart_grace).await;
                    return Stop::Restart(exe);
                }
                Stop::Exit
            }
        };
        tracing::info!("Shutting down, kicking players..");
        shutdown_signal.send(stop != Stop::Exit).ok();

        for _ in 0..50 {
            if player_registry.get_online_count().await == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tracing::info!("Saving world..");

        let tile_entities_by_chunk = prepare_save(&world, &tile_entities).await;
        world.save(&world_dir, &tile_entities_by_chunk).await;
        match stop {
            Stop::Exit => {
                tracing::info!("World saved. Server closed!");
                std::process::exit(0);
            }
            Stop::Restart(exe) => {
                tracing::info!("World saved. Restarting..");
                restart_into(&restart_plan, &exe);
            }
        }
    });
}

/// Tell whoever is online that the server is about to go, and give them the
/// grace period to get somewhere safe
/// Skipped entirely on an empty server
async fn warn_players(
    chat_tx: &Arc<Sender<String>>,
    player_registry: &Arc<PlayerRegistry>,
    grace: Duration,
) {
    if player_registry.get_online_count().await == 0 || grace.is_zero() {
        return;
    }

    let secs = grace.as_secs();
    chat_tx
        .send(ChatBuilder::colored_json(
            &format!("Update installed - restarting in {secs}s"),
            ChatColor::Yellow,
        ))
        .ok();

    // a last call
    if grace > Duration::from_secs(6) {
        tokio::time::sleep(grace - Duration::from_secs(5)).await;
        chat_tx
            .send(ChatBuilder::colored_json(
                "Restarting in 5s",
                ChatColor::Red,
            ))
            .ok();
        tokio::time::sleep(Duration::from_secs(5)).await;
    } else {
        tokio::time::sleep(grace).await;
    }
}

fn restart_into(plan: &RestartPlan, exe: &std::path::Path) -> ! {
    let (program, args): (&std::path::Path, Vec<std::ffi::OsString>) = match plan {
        RestartPlan::Command { program, args } => (
            program.as_path(),
            args.iter().map(std::ffi::OsString::from).collect(),
        ),
        RestartPlan::Binary => (exe, std::env::args_os().skip(1).collect()),
    };

    let mut command = std::process::Command::new(program);
    command.args(&args);
    command.env("CORAL_UPDATED_EXE", exe);

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = command.exec();
        tracing::error!("[Updater] Could not exec {}: {err}", program.display());
    }

    #[cfg(windows)]
    {
        match command.spawn() {
            Ok(child) => {
                tracing::info!("[Updater] Restarted as pid {}", child.id());
                std::process::exit(0);
            }
            Err(e) => tracing::error!("[Updater] Could not start {}: {e}", program.display()),
        }
    }

    if matches!(plan, RestartPlan::Command { .. }) {
        tracing::error!("[Updater] Falling back to the updated binary");
        restart_into(&RestartPlan::Binary, exe);
    }

    tracing::error!("[Updater] Start it again manually to pick up the update.");
    std::process::exit(70);
}

pub fn spawn_tick_task(tick_tx: Arc<Sender<()>>, player_registry: Arc<PlayerRegistry>) {
    tokio::spawn(async move {
        let mut interval = interval(Duration::from_ticks(1));
        loop {
            interval.tick().await;
            player_registry.tick().await;
            tick_tx.send(()).ok();
        }
    });
}
pub fn spawn_world_time_task(
    time_tx: Arc<Sender<(i64, i64)>>,
    player_registry: Arc<PlayerRegistry>,
    wake_tx: Arc<Sender<()>>,
) {
    tokio::spawn(async move {
        let mut interval = interval(Duration::from_ticks(1));
        let mut world_age: i64 = 0;
        let mut time_of_day: i64 = 0;

        loop {
            interval.tick().await;
            world_age += 1;

            let online = player_registry.get_online_count().await as usize;
            let sleeping = player_registry.count_sleeping().await;

            if online > 0 && sleeping >= online && (12542..=23459).contains(&time_of_day) {
                time_of_day = 0;
                player_registry.clear_all_sleeping().await;
                wake_tx.send(()).ok();
                time_tx.send((world_age, time_of_day)).ok();
                continue;
            }

            time_of_day = (time_of_day + 1) % 24000;

            if world_age % 20 == 0 {
                time_tx.send((world_age, time_of_day)).ok();
            }
        }
    });
}
pub fn spawn_weather_task(weather_tx: Arc<Sender<WeatherState>>) {
    tokio::spawn(async move {
        let mut interval = interval(Duration::from_ticks(1));
        let mut weather = Weather::new();

        loop {
            interval.tick().await;
            if let Some(new_state) = weather.tick() {
                weather_tx.send(new_state).ok();
            }
        }
    });
}
pub fn spawn_item_despawn_task(
    despawn_tx: Arc<Sender<DespawnEntity>>,
    item_despawn_secs: u64,
    item_spawn_times: Arc<RwLock<HashMap<i32, Instant>>>,
    item_positions: Arc<RwLock<DroppedItems>>,
    entity_tracker: Arc<RwLock<EntityTracker>>,
) {
    tokio::spawn(async move {
        let mut interval = interval(Duration::from_secs(1));
        loop {
            interval.tick().await;
            let expired: Vec<i32> = {
                let times = item_spawn_times.read().await;
                times
                    .iter()
                    .filter(|(_, t)| t.elapsed().as_secs() >= item_despawn_secs)
                    .map(|(eid, _)| *eid)
                    .collect()
            };

            if expired.is_empty() {
                continue;
            }
            {
                let mut times = item_spawn_times.write().await;
                let mut positions = item_positions.write().await;

                for eid in &expired {
                    times.remove(eid);
                    positions.remove(*eid);
                }
            }

            entity_tracker.write().await.untrack_many(&expired);
            despawn_tx.send(expired).ok();
        }
    });
}
pub fn spawn_console_task(dispatcher: Arc<CommandDispatcher>, chat_tx: Arc<Sender<String>>) {
    tokio::spawn(async move {
        let stdin = tokio::io::stdin();
        let mut lines = BufReader::new(stdin).lines();

        while let Ok(Some(line)) = lines.next_line().await {
            let line = line.trim().to_string();
            if line.is_empty() {
                continue;
            }

            let input = if let Some(stripped) = line.strip_prefix('/') {
                stripped.to_string()
            } else {
                line.clone()
            };

            let args: Vec<String> = input.split_whitespace().map(|s| s.to_string()).collect();

            if args.is_empty() {
                continue;
            }

            let ctx = CommandContext {
                sender: "CONSOLE".to_string(),
                args,
                reply_target: None,
                is_op: true,
            };

            match dispatcher.dispatch(ctx).await {
                CommandResult::Success(msg) => tracing::info!("[CONSOLE] {}", msg),
                CommandResult::Error(msg) => tracing::error!("[CONSOLE ERROR] {}", msg),
                CommandResult::Unknown => tracing::info!("[CONSOLE] Unknown command."),
                CommandResult::Broadcast(msg) => {
                    chat_tx.send(ChatBuilder::plain_json(&msg)).ok();
                }
                _ => continue,
            }
        }
    });
}
pub fn spawn_world_save_task(
    world: Arc<World>,
    world_dir: PathBuf,
    tile_entities: Arc<RwLock<TileEntityStore>>,
    auto_save_interval: u64,
) {
    tokio::spawn(async move {
        let mut interval = interval(Duration::from_secs(auto_save_interval));
        loop {
            interval.tick().await;
            let tile_entities_by_chunk = prepare_save(&world, &tile_entities).await;
            world.save(&world_dir, &tile_entities_by_chunk).await;
            tracing::info!("[World] Auto-Saved.");
        }
    });
}
pub fn spawn_chunk_cache_cleanup_task(
    world: Arc<World>,
    player_registry: Arc<PlayerRegistry>,
    tile_entities: Arc<RwLock<TileEntityStore>>,
    server_loaded_chunks: Arc<RwLock<HashSet<(i32, i32)>>>,
    view_distance: i32,
) {
    tokio::spawn(async move {
        let mut interval = interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            world
                .blocks
                .evict_stale_chunks(Duration::from_secs(120))
                .await;
            forget_unreachable_chunks(
                &player_registry,
                &tile_entities,
                &server_loaded_chunks,
                view_distance,
            )
            .await;
        }
    });
}

fn reachable_chunks(players: &[Player], view_distance: i32) -> HashSet<(i32, i32)> {
    let margin = view_distance + 2;
    let mut live = HashSet::new();
    for p in players {
        let (pcx, pcz) = ((p.x.floor() as i32) >> 4, (p.z.floor() as i32) >> 4);
        for cx in (pcx - margin)..=(pcx + margin) {
            for cz in (pcz - margin)..=(pcz + margin) {
                live.insert((cx, cz));
            }
        }
    }
    live
}

async fn forget_unreachable_chunks(
    player_registry: &Arc<PlayerRegistry>,
    tile_entities: &Arc<RwLock<TileEntityStore>>,
    server_loaded_chunks: &Arc<RwLock<HashSet<(i32, i32)>>>,
    view_distance: i32,
) {
    let live = reachable_chunks(&player_registry.get_all().await, view_distance);

    let (forgotten_chunks, forgotten_tiles) = {
        let mut store = tile_entities.write().await;
        let mut chunks = 0usize;
        let mut tiles = 0usize;
        for chunk in store.loaded_chunks() {
            if live.contains(&chunk) || store.is_chunk_dirty(&chunk) {
                continue;
            }
            let dropped = store.forget_chunk(chunk);
            if dropped > 0 {
                chunks += 1;
                tiles += dropped;
            }
        }
        (chunks, tiles)
    };

    let dropped_marks = {
        let mut loaded = server_loaded_chunks.write().await;
        let before = loaded.len();
        loaded.retain(|chunk| live.contains(chunk));
        before - loaded.len()
    };

    if forgotten_tiles > 0 || dropped_marks > 0 {
        tracing::debug!(
            "[World] Forgot {} tile entities in {} chunks, and {} chunk marks",
            forgotten_tiles,
            forgotten_chunks,
            dropped_marks
        );
    }
}

const PEARL_FALL_DAMAGE: f32 = 5.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Blockable {
    /// Armor reduces hit and wears by a quarter of it
    ByArmor(Harm),
    /// Armor neither reduce nor notices it
    Never,
}

async fn hurt_player(
    target: &NearbyPlayer,
    damage: f32,
    attacker_entity_id: i32,
    player_registry: &Arc<PlayerRegistry>,
    item_registry: &Arc<ItemRegistry>,
    channels: &Channels,
    blockable: Blockable,
) {
    let Some(hit) = player_registry.get_by_entity_id(target.entity_id).await else {
        return;
    };
    let (reduced, wear) = match blockable {
        Blockable::Never => (damage, 0),
        Blockable::ByArmor(harm) => {
            let armor = armor::total_defense(
                item_registry,
                hit.helmet,
                hit.chestplate,
                hit.leggings,
                hit.boots,
            );
            let resistance = player_registry
                .get_effects(&target.uuid)
                .await
                .iter()
                .find(|e| e.kind == EffectKind::Resistance)
                .map(|e| 0.2 * (e.amplifier + 1) as f32)
                .unwrap_or(0.0);
            let after_armor = apply_armor_reduction(damage, armor) * (1.0 - resistance);
            let roll = rand::rng().random::<f32>();
            (
                apply_protection(after_armor, hit.protection_epf[harm.slot()], roll),
                armor_durability_cost(damage),
            )
        }
    };
    let new_health = (hit.health - reduced).max(0.0);

    let mut wear = wear;
    if blockable != Blockable::Never && thorns_procs(hit.thorns, rand::rng().random()) {
        let four = rand::rng().random_range(0..4u8);
        let reflected = thorns_damage(hit.thorns, four);
        if let Some(shooter) = player_registry
            .get_by_entity_id(attacker_entity_id)
            .await
            .filter(|_| attacker_entity_id >= 0)
        {
            let shooter_health = (shooter.health - reflected).max(0.0);
            player_registry
                .update_health(
                    &shooter.uuid,
                    shooter.health,
                    shooter.food,
                    shooter.food_saturation,
                )
                .await;
            channels
                .dmg_tx
                .send((
                    shooter.uuid,
                    shooter_health,
                    shooter.food,
                    shooter.food_saturation,
                    target.entity_id,
                    0,
                ))
                .ok();
        }
        wear += THORNS_EXTRA_DURABILITY;
    }

    player_registry
        .update_health(&target.uuid, new_health, hit.food, hit.food_saturation)
        .await;
    channels
        .dmg_tx
        .send((
            target.uuid,
            new_health,
            hit.food,
            hit.food_saturation,
            attacker_entity_id,
            wear,
        ))
        .ok();
}

async fn arrow_struck_player(
    proj: &Projectile,
    target: &NearbyPlayer,
    player_registry: &Arc<PlayerRegistry>,
    item_registry: &Arc<ItemRegistry>,
    channels: &Channels,
    to_remove: &mut Vec<i32>,
) {
    let Some(arrow) = proj.arrow() else {
        return;
    };
    let speed = (proj.vx.powi(2) + proj.vy.powi(2) + proj.vz.powi(2)).sqrt();
    let mut damage = arrow_damage(speed, arrow.damage_rating);
    if proj.kind.is_critical() {
        damage += rand::rng().random_range(0..arrow_critical_bonus_range(damage));
    }

    hurt_player(
        target,
        damage as f32,
        proj.owner_entity_id,
        player_registry,
        item_registry,
        channels,
        Blockable::ByArmor(Harm::Projectile),
    )
    .await;

    if let Some(impulse) = effect::punch_impulse(arrow.knockback_strength, proj.vx, proj.vz) {
        channels
            .impulse_tx
            .send((target.uuid, impulse.0, impulse.1, impulse.2))
            .ok();
    }
    if arrow.burn_ticks > 0 {
        channels
            .ignite_tx
            .send((target.uuid, arrow.burn_ticks))
            .ok();
    }

    channels.arrow_stuck_tx.send(target.uuid).ok();
    to_remove.push(proj.entity_id);
}

pub fn spawn_projectile_task(
    projectiles: Arc<RwLock<Vec<Projectile>>>,
    world: Arc<World>,
    player_registry: Arc<PlayerRegistry>,
    item_registry: Arc<ItemRegistry>,
    entity_tracker: Arc<RwLock<EntityTracker>>,
    item_spawn_times: Arc<RwLock<HashMap<i32, Instant>>>,
    item_positions: Arc<RwLock<DroppedItems>>,
    tracking_range: f64,
    channels: Channels,
) {
    tokio::spawn(async move {
        let mut interval = interval(Duration::from_ticks(1));
        let mut last_sent: HashMap<i32, Encoded> = HashMap::new();
        loop {
            interval.tick().await;

            let positions = player_registry.position_snapshot().await;

            let (
                to_remove,
                moves,
                splash_effects,
                pearl_landing,
                xp_drops,
                eye_drop,
                bursts,
                explosions,
                fires,
                impact_particles,
                world_effects,
                landings,
                crit_cleared,
            ) = {
                let mut list = projectiles.write().await;
                let mut to_remove = vec![];
                let mut moves = vec![];
                let mut splash_effects: Vec<(Uuid, u8, u8, i32)> = vec![];
                let mut pearl_landing: Vec<(i32, f64, f64, f64)> = vec![];
                let mut xp_drops: Vec<(f64, f64, f64, i32)> = vec![];
                let mut eye_drops: Vec<(f64, f64, f64)> = vec![];
                let mut bursts: Vec<i32> = vec![];
                let mut explosions: Vec<(f64, f64, f64)> = vec![];
                let mut fires: Vec<(i32, i32, i32)> = vec![];

                #[allow(clippy::type_complexity)]
                let mut impact_particles: Vec<(
                    i32,
                    f64,
                    f64,
                    f64,
                    f32,
                    i32,
                    [i32; 2],
                )> = vec![];

                let mut world_effects: Vec<(i32, f64, f64, f64, i32)> = vec![];
                let mut landings: Vec<(f64, f64, f64)> = vec![];
                let mut crit_cleared: Vec<i32> = vec![];

                let mut block_scratch: Vec<Option<Block>> = Vec::with_capacity(MAX_BLOCKS_PER_STEP);

                for proj in list.iter_mut() {
                    proj.ticks_alive += 1;

                    let entity_id = proj.entity_id;
                    if let Some(arrow) = proj.arrow_mut()
                        && let Some(ticks) = arrow.ticks_in_ground
                    {
                        if ticks >= ARROW_GROUND_LIFETIME_TICKS {
                            to_remove.push(entity_id);
                        } else {
                            arrow.ticks_in_ground = Some(ticks + 1);
                        }
                        continue;
                    }
                    let stepped_from = (proj.x, proj.y, proj.z);
                    let next = advance(
                        &proj.kind,
                        Flight {
                            x: proj.x,
                            y: proj.y,
                            z: proj.z,
                            vx: proj.vx,
                            vy: proj.vy,
                            vz: proj.vz,
                        },
                    );
                    proj.x = next.x;
                    proj.y = next.y;
                    proj.z = next.z;
                    proj.vx = next.vx;
                    proj.vy = next.vy;
                    proj.vz = next.vz;

                    if let Some(lifetime) = proj.kind.expires_after()
                        && proj.ticks_alive >= lifetime
                    {
                        match &proj.kind {
                            ProjectileKind::EnderEye { .. } => {
                                if rand::rng().random_range(0..5) < ENDER_EYE_DROP_IN_FIVE {
                                    eye_drops.push((proj.x, proj.y, proj.z));
                                } else {
                                    world_effects.push((
                                        effects_ids::ENDER_EYE_SHATTER,
                                        proj.x,
                                        proj.y,
                                        proj.z,
                                        0,
                                    ));
                                }
                                to_remove.push(proj.entity_id);
                            }
                            ProjectileKind::Firework { .. } if proj.ticks_alive == lifetime => {
                                bursts.push(proj.entity_id);
                            }
                            _ => {
                                to_remove.push(proj.entity_id);
                            }
                        }
                        continue;
                    }

                    let stepped_to = (proj.x, proj.y, proj.z);
                    let mut hit: Option<(i32, i32, i32, f64)> = None;

                    if proj.kind.collides_with_blocks() {
                        let mut path = [(0i32, 0u8, 0i32); MAX_BLOCKS_PER_STEP];
                        let mut ts = [0.0f64; MAX_BLOCKS_PER_STEP];
                        let mut n = 0;
                        for crossing in VoxelWalk::new(stepped_from, stepped_to) {
                            if !(0..=255).contains(&crossing.block.1) {
                                continue;
                            }
                            path[n] = (crossing.block.0, crossing.block.1 as u8, crossing.block.2);
                            ts[n] = crossing.t;
                            n += 1;
                        }
                        world.get_many(&path[..n], &mut block_scratch).await;
                        for (i, found) in block_scratch.iter().enumerate() {
                            let solid = found.is_some_and(|b| !b.is_air());
                            if solid {
                                hit = Some((path[i].0, i32::from(path[i].1), path[i].2, ts[i]));
                                break;
                            }
                        }
                    }

                    let scan_to = match hit {
                        Some((_, _, _, t)) => voxel_walk::point_at(stepped_from, stepped_to, t),
                        None => stepped_to,
                    };

                    let mut struck: Option<NearbyPlayer> = None;
                    let mut struck_t = f64::INFINITY;
                    if proj.kind.collides_with_entities() {
                        for target in positions.candidates_near(
                            stepped_from.0,
                            stepped_from.2,
                            ARROW_SCAN_RADIUS,
                        ) {
                            if target.is_dead {
                                continue;
                            }
                            if target.entity_id == proj.owner_entity_id
                                && proj.ticks_alive < OWNER_GRACE_TICKS
                            {
                                continue;
                            }
                            if let Some(t) = EntityBounds::player(target.is_sneaking).path_entry(
                                target.x,
                                target.y,
                                target.z,
                                ARROW_HIT_MARGIN,
                                stepped_from,
                                scan_to,
                            ) && t < struck_t
                            {
                                struck_t = t;
                                struck = Some(*target);
                            }
                        }
                    }

                    let hit_block = hit.is_some() && struck.is_none();
                    let (bx, by, bz, hit_t) = hit.unwrap_or((0, 0, 0, 0.0));

                    if hit_block || struck.is_some() {
                        let (ix, iy, iz) = match &struck {
                            Some(_) => voxel_walk::point_at(stepped_from, scan_to, struck_t),
                            None => voxel_walk::point_at(stepped_from, stepped_to, hit_t),
                        };
                        match proj.kind {
                            ProjectileKind::Arrow(..) => {
                                if let Some(target) = &struck {
                                    arrow_struck_player(
                                        proj,
                                        target,
                                        &player_registry,
                                        &item_registry,
                                        &channels,
                                        &mut to_remove,
                                    )
                                    .await;
                                    continue;
                                }
                                let rest =
                                    voxel_walk::backed_off((ix, iy, iz), stepped_from, stepped_to);

                                proj.x = rest.0;
                                proj.y = rest.1;
                                proj.z = rest.2;
                                let (yaw, pitch) = projectile::rotation(proj.vx, proj.vy, proj.vz);

                                proj.vx = 0.0;
                                proj.vy = 0.0;
                                proj.vz = 0.0;

                                let entity_id = proj.entity_id;
                                if let Some(arrow) = proj.arrow_mut() {
                                    arrow.ticks_in_ground = Some(0);

                                    if std::mem::take(&mut arrow.critical) {
                                        crit_cleared.push(entity_id);
                                    }
                                }

                                landings.push((proj.x, proj.y, proj.z));

                                moves.push((proj.entity_id, proj.x, proj.y, proj.z, yaw, pitch));
                            }
                            ProjectileKind::FishingHook(..) => {
                                proj.vx = 0.0;
                                proj.vy = 0.0;
                                proj.vz = 0.0;

                                let in_water = {
                                    let block = world
                                        .get(
                                            proj.x.floor() as i32,
                                            proj.y.floor().clamp(0.0, 255.0) as u8,
                                            proj.z.floor() as i32,
                                        )
                                        .await
                                        .id;
                                    block == blocks::WATER || block == blocks::FLOWING_WATER
                                };
                                let mut bit = false;
                                if let Some(hook) = proj.hook_mut() {
                                    let fresh_delay = || -> i32 {
                                        bite_delay(
                                            rand::rng()
                                                .random_range(MIN_BITE_TICKS..=MAX_BITE_TICKS),
                                            hook.lure,
                                        )
                                    };
                                    if !in_water {
                                        hook.bite_ticks = 0;
                                        hook.catchable_ticks = 0;
                                    } else if hook.catchable_ticks > 0 {
                                        hook.catchable_ticks -= 1;
                                        if hook.catchable_ticks == 0 {
                                            hook.bite_ticks = fresh_delay();
                                        }
                                    } else if hook.bite_ticks > 0 {
                                        hook.bite_ticks -= 1;
                                        if hook.bite_ticks == 0 {
                                            hook.catchable_ticks =
                                                catchable_ticks(rand::rng().random_range(10..=30));
                                            bit = true;
                                        }
                                    } else {
                                        hook.bite_ticks = fresh_delay();
                                    }
                                }
                                if bit {
                                    channels
                                        .sound_tx
                                        .send(("random.splash", proj.x, proj.y, proj.z, 0.25, 63))
                                        .ok();
                                    channels
                                        .particle_tx
                                        .send((
                                            proj.owner_entity_id,
                                            4,
                                            proj.x as f32,
                                            proj.y as f32 + 0.1,
                                            proj.z as f32,
                                            0.2,
                                            0.0,
                                            0.2,
                                            0.0,
                                            8,
                                            [0, 0],
                                        ))
                                        .ok();
                                }
                            }
                            ProjectileKind::Fireball { large, .. } => {
                                if let Some(target) = &struck {
                                    let damage = if large {
                                        LARGE_FIREBALL_DAMAGE
                                    } else {
                                        SMALL_FIREBALL_DAMAGE
                                    };
                                    hurt_player(
                                        target,
                                        damage,
                                        proj.owner_entity_id,
                                        &player_registry,
                                        &item_registry,
                                        &channels,
                                        Blockable::ByArmor(Harm::Fire),
                                    )
                                    .await;
                                }
                                if large {
                                    explosions.push((ix, iy, iz));
                                } else if struck.is_none() {
                                    fires.push((bx, by, bz));
                                }
                                to_remove.push(proj.entity_id);
                            }
                            ProjectileKind::EnderEye { .. } | ProjectileKind::Firework { .. } => {
                                to_remove.push(proj.entity_id);
                            }
                            ProjectileKind::Snowball | ProjectileKind::Egg => {
                                let (id, extra) = match proj.kind {
                                    ProjectileKind::Egg => {
                                        (particles::ITEM_CRACK, [items::EGG as i32, 0])
                                    }
                                    _ => (particles::SNOWBALL, [0, 0]),
                                };
                                impact_particles.push((id, ix, iy, iz, 0.0, 8, extra));
                                if let Some(target) = &struck {
                                    hurt_player(
                                        target,
                                        0.0,
                                        proj.owner_entity_id,
                                        &player_registry,
                                        &item_registry,
                                        &channels,
                                        Blockable::Never,
                                    )
                                    .await;
                                }
                                to_remove.push(proj.entity_id);
                            }
                            ProjectileKind::EnderPearl => {
                                impact_particles.push((
                                    particles::PORTAL,
                                    ix,
                                    iy,
                                    iz,
                                    1.0,
                                    32,
                                    [0, 0],
                                ));
                                if let Some(target) = &struck {
                                    hurt_player(
                                        target,
                                        0.0,
                                        proj.owner_entity_id,
                                        &player_registry,
                                        &item_registry,
                                        &channels,
                                        Blockable::Never,
                                    )
                                    .await;
                                }
                                pearl_landing.push((proj.owner_entity_id, ix, iy, iz));
                                to_remove.push(proj.entity_id);
                            }
                            ProjectileKind::ExperienceBottle => {
                                world_effects.push((effects_ids::POTION_SMASH, ix, iy, iz, 0));
                                let mut remaining = {
                                    let mut rng = rand::rng();
                                    3 + rng.random_range(0..5) + rng.random_range(0..5)
                                };
                                while remaining > 0 {
                                    let orb = orb_split(remaining);
                                    remaining -= orb;
                                    xp_drops.push((ix, iy, iz, orb));
                                }
                                to_remove.push(proj.entity_id);
                            }
                            ProjectileKind::SplashPotion(meta) => {
                                world_effects.push((
                                    effects_ids::POTION_SMASH,
                                    ix,
                                    iy,
                                    iz,
                                    meta as i32,
                                ));
                                let effects = coral_server::items::potions::potion_effects(meta);
                                for target in positions.candidates_near(ix, iz, SPLASH_RADIUS) {
                                    let dist = dist3(target.x, target.y, target.z, ix, iy, iz);

                                    if dist <= SPLASH_RADIUS {
                                        let potency = 1.0 - (dist / 4.0);
                                        for pe in &effects {
                                            let scaled_duration =
                                                (pe.duration_ticks as f64 * potency) as i32;
                                            if scaled_duration < 1 {
                                                continue;
                                            }
                                            splash_effects.push((
                                                target.uuid,
                                                pe.kind as u8,
                                                pe.amplifier,
                                                scaled_duration,
                                            ));
                                        }
                                    }
                                }
                                to_remove.push(proj.entity_id);
                            }
                        }
                        continue;
                    }

                    if proj.ticks_alive > 6000 {
                        to_remove.push(proj.entity_id);
                        continue;
                    }

                    let current = encode(proj.x, proj.y, proj.z);
                    let previous = *last_sent.entry(proj.entity_id).or_insert(current);
                    if needs_sync(proj.ticks_alive, proj.kind.sync_ticks(), previous, current) {
                        last_sent.insert(proj.entity_id, current);
                        let (yaw, pitch) = projectile::rotation(proj.vx, proj.vy, proj.vz);
                        moves.push((proj.entity_id, proj.x, proj.y, proj.z, yaw, pitch));
                    }
                }

                list.retain(|p| !to_remove.contains(&p.entity_id));
                last_sent.retain(|eid, _| !to_remove.contains(eid));
                (
                    to_remove,
                    moves,
                    splash_effects,
                    pearl_landing,
                    xp_drops,
                    eye_drops,
                    bursts,
                    explosions,
                    fires,
                    impact_particles,
                    world_effects,
                    landings,
                    crit_cleared,
                )
            };

            for mv in moves {
                channels.projectile_move_tx.send(mv).ok();
            }
            for (owner_eid, x, y, z) in pearl_landing {
                let Some(thrower) = player_registry.get_by_entity_id(owner_eid).await else {
                    continue;
                };
                channels.teleport_rq_tx.send((thrower.uuid, x, y, z)).ok();

                let fall = apply_protection(
                    PEARL_FALL_DAMAGE,
                    thrower.protection_epf[Harm::Fall.slot()],
                    rand::rng().random(),
                );
                let new_health = (thrower.health - fall).max(0.0);
                player_registry
                    .update_health(
                        &thrower.uuid,
                        new_health,
                        thrower.food,
                        thrower.food_saturation,
                    )
                    .await;
                channels
                    .dmg_tx
                    .send((
                        thrower.uuid,
                        new_health,
                        thrower.food,
                        thrower.food_saturation,
                        owner_eid,
                        0,
                    ))
                    .ok();
            }
            for (x, y, z) in landings {
                let pitch = 1.2f32 / (rand::rng().random::<f32>() * 0.2 + 0.9);
                channels
                    .sound_tx
                    .send(("random.bowhit", x, y, z, 1.0, (pitch * 63.0) as u8))
                    .ok();
            }
            for eid in crit_cleared {
                channels
                    .meta_tx
                    .send(EntityMetadata {
                        entity_id: eid,
                        entries: vec![(Arrow::FLAGS_INDEX, MetadataValue::Byte(0))],
                    })
                    .ok();
            }
            for (effect_id, x, y, z, data) in world_effects {
                channels
                    .world_effect_tx
                    .send((
                        effect_id,
                        x.floor() as i32,
                        y.floor().clamp(0.0, 255.0) as u8,
                        z.floor() as i32,
                        data,
                    ))
                    .ok();
            }
            for (id, x, y, z, spread, count, extra) in impact_particles {
                channels
                    .particle_tx
                    .send((
                        0, id, x as f32, y as f32, z as f32, spread, spread, spread, 0.0, count,
                        extra,
                    ))
                    .ok();
            }
            for (x, y, z) in explosions {
                channels
                    .explosion_rq_tx
                    .send((x, y, z, LARGE_FIREBALL_POWER))
                    .ok();
            }
            for (bx, by, bz) in fires {
                let above = (by + 1).clamp(0, 255);
                if world.get(bx, above as u8, bz).await.is_air() {
                    world
                        .set(bx, above as u8, bz, Block::new(blocks::FIRE, 0))
                        .await;
                }
            }

            for eid in bursts {
                channels.entity_status_tx.send((eid, 17)).ok();
            }

            for (x, y, z) in eye_drop {
                spawn_world_drop(
                    (x, y, z),
                    (items::ENDER_EYE, 1, 0, None),
                    &entity_tracker,
                    &item_spawn_times,
                    &item_positions,
                    tracking_range,
                    &channels,
                )
                .await;
            }

            for (x, y, z, amount) in xp_drops {
                let orb = next_entity_id();
                entity_tracker
                    .write()
                    .await
                    .track(TrackedEntity::experience_orb(orb, x, y, z, tracking_range));
                channels.xp_orb_spawn_tx.send((orb, x, y, z, amount)).ok();
            }
            if !to_remove.is_empty() {
                channels.despawn_tx.send(to_remove).ok();
            }
            for (uuid, effect_id, amplifier, duration) in splash_effects {
                channels
                    .splash_effect_tx
                    .send((uuid, effect_id, amplifier, duration))
                    .ok();
            }
        }
    });
}
pub fn spawn_xp_orb_task(
    xp_orbs: Arc<RwLock<Vec<XpOrb>>>,
    world: Arc<World>,
    player_registry: Arc<PlayerRegistry>,
    entity_tracker: Arc<RwLock<EntityTracker>>,
    channels: Channels,
) {
    tokio::spawn(async move {
        let mut interval = interval(Duration::from_ticks(1));
        loop {
            interval.tick().await;

            let positions = player_registry.position_snapshot().await;

            let (moves, picked_up_per_player) = {
                let mut orbs = xp_orbs.write().await;
                let mut moves = vec![];
                let mut to_remove = vec![];
                let mut pickups: Vec<(Uuid, i32)> = vec![];

                for orb in orbs.iter_mut() {
                    orb.ticks_alive += 1;
                    orb.vy -= 0.01;
                    orb.vy = orb.vy.clamp(-0.3, 0.3);
                    orb.y += orb.vy;

                    let bx = orb.x.floor() as i32;
                    let by = (orb.y.floor() as i32).clamp(0, 255) as u8;
                    let bz = orb.z.floor() as i32;
                    let below = world.get(bx, by.saturating_sub(1), bz).await;
                    if !below.is_air() && orb.vy < 0.0 {
                        orb.vy = 0.0;
                    }

                    let mut picked = false;
                    for p in positions.candidates_near(orb.x, orb.z, ORB_PICKUP_RADIUS) {
                        if p.is_dead {
                            continue;
                        }
                        if dist3(p.x, p.y, p.z, orb.x, orb.y, orb.z) < ORB_PICKUP_RADIUS {
                            pickups.push((p.uuid, orb.amount));
                            to_remove.push(orb.entity_id);
                            picked = true;
                            break;
                        }
                    }
                    if picked {
                        continue;
                    }

                    if orb.ticks_alive > 6000 {
                        // TODO: make it customable
                        to_remove.push(orb.entity_id);
                        continue;
                    }

                    moves.push((orb.entity_id, orb.x, orb.y, orb.z));
                }
                orbs.retain(|o| !to_remove.contains(&o.entity_id));
                (moves, (to_remove, pickups))
            };

            for mv in moves {
                channels.xp_orb_move_tx.send(mv).ok();
            }
            if !picked_up_per_player.0.is_empty() {
                entity_tracker
                    .write()
                    .await
                    .untrack_many(&picked_up_per_player.0);
                channels.despawn_tx.send(picked_up_per_player.0).ok();
            }
            for (uuid, amount) in picked_up_per_player.1 {
                channels.xp_pickup_tx.send((uuid, amount)).ok();
            }
        }
    });
}
pub fn spawn_resource_monitor_task(monitor: Arc<ResourceMonitor>) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(1));
        loop {
            interval.tick().await;
            monitor.sample().await;
        }
    });
}
const BREW_TICKS: i16 = 400;
pub fn spawn_brewing_task(tile_entities: Arc<RwLock<TileEntityStore>>, channels: Channels) {
    tokio::spawn(async move {
        let mut interval = interval(Duration::from_ticks(1));
        loop {
            interval.tick().await;

            let positions: Vec<(i32, i32, i32)> = {
                let storage = tile_entities.read().await;
                storage
                    .brewing_positions()
                    .filter(|pos| storage.get(pos).is_some_and(brewing_needs_tick))
                    .collect()
            };
            if positions.is_empty() {
                continue;
            }
            let mut storage = tile_entities.write().await;
            for pos in &positions {
                let Some(TileEntity::Brewing {
                    bottles,
                    ingredient,
                    brew_ticks,
                    ..
                }) = storage.get_mut(pos)
                else {
                    continue;
                };
                if *brew_ticks > 0 {
                    *brew_ticks -= 1;
                    if *brew_ticks == 0 {
                        finish_brew(bottles, ingredient);
                    } else if !can_brew(bottles, ingredient.as_ref()) {
                        *brew_ticks = 0;
                    }
                } else if can_brew(bottles, ingredient.as_ref()) {
                    *brew_ticks = BREW_TICKS;
                }

                channels
                    .block_entity_tx
                    .send((
                        pos.0,
                        pos.1,
                        pos.2,
                        0,
                        TileEntity::Brewing {
                            bottles: bottles.clone(),
                            ingredient: ingredient.clone(),
                            brew_ticks: *brew_ticks,
                            viewers: 0,
                        },
                    ))
                    .ok();
            }
        }
    });
}

fn brewing_needs_tick(tile: &TileEntity) -> bool {
    match tile {
        TileEntity::Brewing {
            bottles,
            ingredient,
            brew_ticks,
            ..
        } => *brew_ticks > 0 || can_brew(bottles, ingredient.as_ref()),
        _ => false,
    }
}
fn can_brew(bottles: &[Option<ItemStack>; 3], ingredient: Option<&ItemStack>) -> bool {
    let Some(ingredient) = ingredient else {
        return false;
    };
    if ingredient.count == 0 {
        return false;
    }
    bottles.iter().flatten().any(|bottle| {
        bottle.item_id == items::POTION
            && worth_brewing(bottle.metadata, ingredient.item_id, ingredient.metadata)
    })
}
fn finish_brew(bottles: &mut [Option<ItemStack>; 3], ingredient: &mut Option<ItemStack>) {
    let Some(stack) = ingredient.as_mut() else {
        return;
    };
    let (id, meta) = (stack.item_id, stack.metadata);

    for bottle in bottles.iter_mut().flatten() {
        if bottle.item_id != items::POTION {
            continue;
        }
        if !worth_brewing(bottle.metadata, id, meta) {
            continue;
        }
        if let Some(result) = brew_result(bottle.metadata, id, meta) {
            bottle.metadata = result;
        }
    }
    stack.count -= 1;
    if stack.count == 0 {
        *ingredient = None;
    }
}

pub fn spawn_furnace_task(
    tile_entities: Arc<RwLock<TileEntityStore>>,
    world: Arc<World>,
    channels: Channels,
) {
    tokio::spawn(async move {
        let mut interval = interval(Duration::from_ticks(1));
        loop {
            interval.tick().await;

            let position: Vec<(i32, i32, i32)> = {
                let storage = tile_entities.read().await;
                storage
                    .furnace_positions()
                    .filter(|pos| storage.get(pos).is_some_and(furnace_needs_tick))
                    .collect()
            };

            if position.is_empty() {
                continue;
            }

            let mut storage = tile_entities.write().await;
            for pos in &position {
                let Some(tile) = storage.get_mut(pos) else {
                    continue;
                };
                let TileEntity::Furnace {
                    input,
                    fuel,
                    output,
                    burn_ticks,
                    burn_ticks_total,
                    cook_ticks,
                    ..
                } = tile
                else {
                    continue;
                };

                let was_burning = *burn_ticks > 0;

                let can_smelt = can_smelt_into(input.as_ref(), output.as_ref());
                if *burn_ticks == 0
                    && can_smelt
                    && let Some(f) = fuel
                    && let Some(burn) = fuel_burn_ticks(f.item_id)
                {
                    *burn_ticks = burn;
                    *burn_ticks_total = burn;
                    let spent = f.item_id;
                    f.count -= 1;
                    if f.count == 0 {
                        *fuel = fuel_residue(spent).map(|id| ItemStack {
                            item_id: id,
                            count: 1,
                            metadata: 0,
                            durability: 0,
                            nbt: None,
                        });
                    }
                }

                let mut changed = false;

                if *burn_ticks > 0 {
                    *burn_ticks -= 1;
                    if can_smelt {
                        *cook_ticks += 1;
                        if *cook_ticks >= 200 {
                            *cook_ticks = 0;
                            let inp = input.as_ref().unwrap();
                            let (rid, rmeta) = smelt_result(inp.item_id, inp.metadata).unwrap();
                            match output {
                                Some(o) => o.count += 1,
                                None => {
                                    *output = Some(ItemStack {
                                        item_id: rid,
                                        count: 1,
                                        metadata: rmeta,
                                        durability: 0,
                                        nbt: None,
                                    })
                                }
                            }
                            let inp = input.as_mut().unwrap();
                            inp.count -= 1;
                            if inp.count == 0 {
                                *input = None;
                            }
                        }
                    } else {
                        *cook_ticks = (*cook_ticks - 2).max(0);
                    }
                    changed = true;
                } else if *cook_ticks > 0 {
                    *cook_ticks = (*cook_ticks - 2).max(0);
                    changed = true;
                }

                let now_burning = *burn_ticks > 0;

                if was_burning != now_burning {
                    let current = world.get(pos.0, pos.1 as u8, pos.2).await;
                    let new_id = if now_burning { 62 } else { 61 };
                    world
                        .set(
                            pos.0,
                            pos.1 as u8,
                            pos.2,
                            Block::new(new_id, current.metadata),
                        )
                        .await;
                }

                if changed {
                    channels.furnace_update_tx.send(*pos).ok();
                }
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_explosion_task(
    world: Arc<World>,
    block_registry: Arc<BlockRegistry>,
    player_registry: Arc<PlayerRegistry>,
    item_registry: Arc<ItemRegistry>,
    mob_registry: Arc<MobRegistry>,
    entity_tracker: Arc<RwLock<EntityTracker>>,
    item_spawn_times: Arc<RwLock<HashMap<i32, Instant>>>,
    item_positions: Arc<RwLock<DroppedItems>>,
    fluid_queue: Arc<RwLock<FluidQueue>>,
    tracking_range: f64,
    channels: Channels,
) {
    tokio::spawn(async move {
        let mut requests = channels.explosion_rq_tx.subscribe();
        while let Ok((x, y, z, power)) = requests.recv().await {
            if power <= 0.0 {
                continue;
            }

            let radius = blast_reach(power).max(entity_radius(power).ceil() as i32 + 2);
            let (cx, cy, cz) = (x.floor() as i32, y.floor() as i32, z.floor() as i32);
            let mut nearby: HashMap<(i32, i32, i32), u8> = HashMap::new();
            for bx in cx - radius..=cx + radius {
                for by in (cy - radius).max(0)..=(cy + radius).min(255) {
                    for bz in cz - radius..=cz + radius {
                        let block = world.get(bx, by as u8, bz).await;
                        if block.id != blocks::AIR {
                            nearby.insert((bx, by, bz), block.id);
                        }
                    }
                }
            }
            let destroyed = {
                let mut rng = rand::rng();
                let registry = &block_registry;
                let nearby = &nearby;
                destroyed_blocks(x, y, z, power, &mut || rng.random::<f32>(), |bx, by, bz| {
                    nearby
                        .get(&(bx, by, bz))
                        .map(|&id| explosion_resistance(registry.blast_resitance(id)))
                })
            };

            let chance = drop_chance(power);
            let mut cleared = Vec::with_capacity(destroyed.len());
            for &(bx, by, bz) in &destroyed {
                if !(0..=255).contains(&by) {
                    continue;
                }
                let before = world.get(bx, by as u8, bz).await;
                if before.id == blocks::AIR {
                    continue;
                }
                world.set(bx, by as u8, bz, Block::air()).await;
                queue_fluid_update(bx, by, bz, &fluid_queue).await;
                cleared.push((bx, by, bz));

                if before.id == blocks::TNT {
                    let fuse = chained_fuse(rand::rng().random::<f64>());
                    channels
                        .tnt_prime_tx
                        .send((bx as f64 + 0.5, by as f64, bz as f64 + 0.5, fuse))
                        .ok();
                    continue;
                }

                if rand::rng().random::<f32>() < chance
                    && let Some((item_id, count, metadata)) = block_drop(before.id, before.metadata)
                {
                    spawn_world_drop(
                        (bx as f64 + 0.5, by as f64 + 0.5, bz as f64 + 0.5),
                        (item_id, count, metadata, None),
                        &entity_tracker,
                        &item_spawn_times,
                        &item_positions,
                        tracking_range,
                        &channels,
                    )
                    .await;
                }
            }

            let solid = |bx: i32, by: i32, bz: i32| {
                nearby
                    .get(&(bx, by, bz))
                    .is_some_and(|&id| occludes_ray(id))
            };
            let mut motion = HashMap::new();
            for player in player_registry.get_all().await {
                if player.is_dead {
                    continue;
                }
                let bound = EntityBounds::player(player.is_sneaking);
                let (dx, dy, dz) = (player.x - x, player.y - y, player.z - z);
                let distance = (dx * dx + dy * dy + dz * dz).sqrt();
                let to_eye = (dx, player.y + bound.height - y, dz);
                let seen = exposure(
                    x,
                    y,
                    z,
                    (player.x - 0.3, player.y, player.z - 0.3),
                    (player.x + 0.3, player.y + bound.height, player.z + 0.3),
                    solid,
                );
                let Some((damage, shove)) = entity_effect(distance, to_eye, power, seen) else {
                    continue;
                };
                motion.insert(player.uuid, shove);

                if player.gamemode == GameMode::Creative {
                    continue;
                }
                let armor = armor::total_defense(
                    &item_registry,
                    player.helmet,
                    player.chestplate,
                    player.leggings,
                    player.boots,
                );
                let after_armor = apply_armor_reduction(damage, armor);
                let reduced = apply_protection(
                    after_armor,
                    player.protection_epf[Harm::Blast.slot()],
                    rand::rng().random(),
                );
                let health = (player.health - reduced).max(0.0);
                player_registry
                    .update_health(&player.uuid, health, player.food, player.food_saturation)
                    .await;
                channels
                    .dmg_tx
                    .send((
                        player.uuid,
                        health,
                        player.food,
                        player.food_saturation,
                        -1,
                        armor_durability_cost(damage),
                    ))
                    .ok();
            }

            for mob in mob_registry.all().await {
                let (dx, dy, dz) = (mob.x - x, mob.y - y, mob.z - z);
                let distance = (dx * dx + dy * dy + dz * dz).sqrt();
                let size = mob.mob_type.size();
                let seen = exposure(
                    x,
                    y,
                    z,
                    (mob.x - size.width / 2.0, mob.y, mob.z - size.width / 2.0),
                    (
                        mob.x + size.width / 2.0,
                        mob.y + size.height,
                        mob.z + size.width / 2.0,
                    ),
                    solid,
                );
                let to_eyes = (dx, mob.y + size.height * 0.85 - y, dz);
                let Some((damage, _)) = entity_effect(distance, to_eyes, power, seen) else {
                    continue;
                };
                let Some((_, died)) = mob_registry.damage(mob.entity_id, damage).await else {
                    continue;
                };
                channels.entity_status_tx.send((mob.entity_id, 2)).ok();
                if died && let Some(death) = kill(&mob_registry, mob.entity_id).await {
                    channels.mob_death_tx.send(death).ok();
                }
            }

            channels
                .explosion_tx
                .send(ExplosionEvent {
                    x,
                    y,
                    z,
                    power,
                    destroyed: Arc::new(cleared),
                    motion: Arc::new(motion),
                })
                .ok();
        }
    });
}

#[allow(clippy::too_many_arguments)]
pub async fn spawn_world_drop(
    (x, y, z): (f64, f64, f64),
    (item_id, count, metadata, nbt): (i16, u8, i16, Option<NbtTag>),
    entity_tracker: &Arc<RwLock<EntityTracker>>,
    item_spawn_times: &Arc<RwLock<HashMap<i32, Instant>>>,
    item_positions: &Arc<RwLock<DroppedItems>>,
    tracking_range: f64,
    channels: &Channels,
) {
    let entity_id = next_entity_id();
    entity_tracker
        .write()
        .await
        .track(TrackedEntity::item(entity_id, x, y, z, tracking_range));
    item_spawn_times
        .write()
        .await
        .insert(entity_id, Instant::now());
    item_positions.write().await.insert((
        entity_id,
        x,
        y,
        z,
        item_id,
        count,
        metadata,
        nbt.clone(),
    ));

    let mut rng = rand::rng();
    let spread = |rng: &mut rand::rngs::ThreadRng| (rng.random::<f64>() - 0.5) * 0.4;
    channels
        .item_tx
        .send((
            entity_id,
            x,
            y,
            z,
            item_id,
            count,
            metadata,
            spread(&mut rng),
            0.2,
            spread(&mut rng),
            nbt,
        ))
        .ok();
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_falling_task(
    falling: Arc<RwLock<Vec<FallingEntity>>>,
    world: Arc<World>,
    entity_tracker: Arc<RwLock<EntityTracker>>,
    item_spawn_times: Arc<RwLock<HashMap<i32, Instant>>>,
    item_positions: Arc<RwLock<DroppedItems>>,
    tracking_range: f64,
    channels: Channels,
) {
    // Block changes come in on their own loop so a slow tick cannot make the task miss one and leave sand hanging
    {
        let world = world.clone();
        let falling = falling.clone();
        let channels = channels.clone();
        tokio::spawn(async move {
            let mut blocks_rx = channels.block_tx.subscribe();
            while let Ok((x, y, z, _, _)) = blocks_rx.recv().await {
                for check_y in [y, y + 1] {
                    if !(0..=255).contains(&check_y) {
                        continue;
                    }
                    let here = world.get(x, check_y as u8, z).await;
                    let below = world.get(x, (check_y - 1) as u8, z).await;
                    if !should_start_falling(here.id, below.id, check_y) {
                        continue;
                    }
                    world.set(x, check_y as u8, z, Block::air()).await;

                    let entity = FallingEntity {
                        entity_id: next_entity_id(),
                        kind: coral_server::falling::FallingKind::Block {
                            block_id: here.id,
                            metadata: here.metadata,
                        },
                        x: x as f64 + 0.5,
                        y: check_y as f64,
                        z: z as f64 + 0.5,
                        vx: 0.0,
                        vy: 0.0,
                        vz: 0.0,
                        ticks_alive: 0,
                    };
                    announce_falling(&entity, &channels);
                    falling.write().await.push(entity);
                }
            }
        });
    }

    tokio::spawn(async move {
        let mut lit_rx = channels.tnt_prime_tx.subscribe();
        let mut interval = interval(Duration::from_ticks(1));
        loop {
            tokio::select! {
                Ok((x, y, z, fuse)) = lit_rx.recv() => {
                    let roll = rand::rng().random::<f64>();
                    let (vx, vy, vz) = tnt_launch_velocity(roll);
                    let entity = FallingEntity {
                        entity_id: next_entity_id(),
                        kind: coral_server::falling::FallingKind::PrimedTnt { fuse },
                        x, y, z,
                        vx, vy, vz,
                        ticks_alive: 0
                    };
                    announce_falling(&entity, &channels);
                    falling.write().await.push(entity);
                }
                _ = interval.tick() => {
                    let mut landed = Vec::new();
                    let mut detonated = Vec::new();
                    let mut gone = Vec::new();
                    let mut moves = Vec::new();

                    {
                        let mut list = falling.write().await;
                        for entity in list.iter_mut() {
                            entity.ticks_alive += 1;

                            if let FallingKind::PrimedTnt { fuse } = &mut entity.kind {
                                *fuse = fuse.saturating_sub(1);
                                if *fuse == 0 {
                                    detonated.push((entity.entity_id, entity.x, entity.y, entity.z));
                                    continue;
                                }
                            }
                            let (position, velocity) = falling_step(entity);
                            let below = world.get(position.0.floor() as i32, position.1.floor().clamp(0.0, 255.0) as u8, position.2.floor() as i32).await;

                            if matches!(entity.kind, FallingKind::Block { .. }) && !can_fall_through(below.id) {
                                landed.push(entity.clone());
                                continue;
                            }

                            (entity.x, entity.y, entity.z) = position;
                            (entity.vx, entity.vy, entity.vz) = velocity;

                            if matches!(entity.kind, FallingKind::PrimedTnt { .. }) && !can_fall_through(below.id) {
                                (entity.vx, entity.vy, entity.vz) = falling_bounce(velocity);
                                entity.y = position.1.floor() + 1.0;
                            }

                            if entity.y < 0.0 || entity.ticks_alive > MAX_FALL_TICKS * 6 {
                                gone.push(entity.clone());
                                continue;
                            }

                            moves.push((entity.entity_id, entity.x, entity.y, entity.z));
                        }

                        let finished: Vec<i32> = landed.iter().chain(gone.iter()).map(|e| e.entity_id).chain(detonated.iter().map(|(id, ..)| *id)).collect();
                        list.retain(|e| !finished.contains(&e.entity_id));
                    }

                    for entity in landed {
                        land_falling_block(
                            &entity,
                            &world,
                            &entity_tracker,
                            &item_spawn_times,
                            &item_positions,
                            tracking_range,
                            &channels,
                        ).await;
                    }
                    for (_, x, y, z) in &detonated {
                        channels.explosion_rq_tx.send((*x, *y, *z, TNT_POWER)).ok();
                    }

                    let despawned: Vec<i32> = gone.iter().map(|e| e.entity_id).chain(detonated.iter().map(|(id, ..)| *id)).collect();
                    if !despawned.is_empty() {
                        channels.despawn_tx.send(despawned).ok();
                    }
                    for mv in moves {
                        channels.falling_move_tx.send(mv).ok();
                    }
                }
            }
        }
    });
}

fn announce_falling(entity: &FallingEntity, channels: &Channels) {
    channels
        .falling_spawn_tx
        .send((
            entity.entity_id,
            spawn_object_type(&entity.kind),
            spawn_object_data(&entity.kind),
            entity.x,
            entity.y,
            entity.z,
            entity.vx,
            entity.vy,
            entity.vz,
        ))
        .ok();
}

#[allow(clippy::too_many_arguments)]
async fn land_falling_block(
    entity: &FallingEntity,
    world: &Arc<World>,
    entity_tracker: &Arc<RwLock<EntityTracker>>,
    item_spawn_times: &Arc<RwLock<HashMap<i32, Instant>>>,
    item_positions: &Arc<RwLock<DroppedItems>>,
    tracking_range: f64,
    channels: &Channels,
) {
    let FallingKind::Block { block_id, metadata } = entity.kind else {
        return;
    };
    let (bx, by, bz) = (
        entity.x.floor() as i32,
        entity.y.floor() as i32,
        entity.z.floor() as i32,
    );
    channels.despawn_tx.send(vec![entity.entity_id]).ok();

    let resting = (0..=255).contains(&by);
    let occupied = resting && !can_fall_through(world.get(bx, by as u8, bz).await.id);

    if resting && !occupied {
        world
            .set(bx, by as u8, bz, Block::new(block_id, metadata))
            .await;
        return;
    }

    if let Some((item_id, count, item_meta)) = block_drop(block_id, metadata) {
        spawn_world_drop(
            (entity.x, entity.y, entity.z),
            (item_id, count, item_meta, None),
            entity_tracker,
            item_spawn_times,
            item_positions,
            tracking_range,
            channels,
        )
        .await;
    }
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_mob_task(
    mob_registry: Arc<MobRegistry>,
    player_registry: Arc<PlayerRegistry>,
    world: Arc<World>,
    entity_tracker: Arc<RwLock<EntityTracker>>,
    item_spawn_times: Arc<RwLock<HashMap<i32, Instant>>>,
    item_positions: Arc<RwLock<DroppedItems>>,
    tracking_range: f64,
    channels: Channels,
) {
    {
        let channels = channels.clone();
        tokio::spawn(async move {
            let mut deaths = channels.mob_death_tx.subscribe();
            while let Ok((entity_id, x, y, z, drops, xp)) = deaths.recv().await {
                channels.despawn_tx.send(vec![entity_id]).ok();
                for (item_id, count) in drops {
                    spawn_world_drop(
                        (x, y + 0.5, z),
                        (item_id, count, 0, None),
                        &entity_tracker,
                        &item_spawn_times,
                        &item_positions,
                        tracking_range,
                        &channels,
                    )
                    .await;
                }
                if xp > 0 {
                    let orb = next_entity_id();
                    entity_tracker
                        .write()
                        .await
                        .track(TrackedEntity::experience_orb(
                            orb,
                            x,
                            y + 0.5,
                            z,
                            tracking_range,
                        ));
                    channels.xp_orb_spawn_tx.send((orb, x, y + 0.5, z, xp)).ok();
                }
            }
        });
    }

    tokio::spawn(async move {
        let mut interval = interval(Duration::from_ticks(1));
        loop {
            interval.tick().await;
            if mob_registry.count().await == 0 {
                continue;
            }
            let (moves, attacks) =
                tick_mob(mob_registry.clone(), player_registry.clone(), world.clone()).await;
            for mv in moves {
                channels.mob_move_tx.send(mv).ok();
            }
            for attack in attacks {
                channels.mob_attack_tx.send(attack).ok();
            }
        }
    });
}

pub fn spawn_item_physics_task(
    world: Arc<World>,
    item_positions: Arc<RwLock<DroppedItems>>,
    block_registry: Arc<BlockRegistry>,
    channels: Channels,
) {
    tokio::spawn(async move {
        let mut drops = channels.item_tx.subscribe();
        let mut interval = interval(Duration::from_ticks(1));
        let mut moving: HashMap<i32, ItemMotion> = HashMap::new();

        loop {
            tokio::select! {
                Ok((eid, x, y, z, _, _, _, vx, vy, vz, _)) = drops.recv() => {
                    moving.insert(eid, ItemMotion::new(x, y, z, vx, vy, vz));
                }
                _ = interval.tick() => {
                    if moving.is_empty() {
                        continue;
                    }
                    let live: Vec<i32> = {
                        let items = item_positions.read().await;
                        moving.keys().copied().filter(|eid| items.contains(*eid)).collect()
                    };
                    moving.retain(|eid, _| live.contains(eid));

                    let mut solid: HashMap<(i32, i32, i32), bool> = HashMap::new();
                    for item in moving.values() {
                        for dx in -1..=1 {
                            for dy in -2..=2 {
                                for dz in -1..=1 {
                                    let key = (
                                        item.x.floor() as i32 + dx,
                                        item.y.floor() as i32 + dy,
                                        item.z.floor() as i32 + dz,
                                    );
                                    if solid.contains_key(&key) || !(0..=255).contains(&key.1) {
                                        continue;
                                    }
                                    let block = world.get(key.0, key.1 as u8, key.2).await;
                                    solid.insert(key, block_registry.is_solid(block.id));
                                }
                            }
                        }
                    }
                    let mut moves = Vec::new();
                    let mut settled = Vec::new();
                    for (eid, item) in moving.iter_mut() {
                        let next = item_step(item, |x, y, z| {
                            if y < 0 {
                                return true;
                            }
                            solid.get(&(x, y, z)).copied().unwrap_or(false)
                        });
                        let unchanged = next.x == item.x && next.y == item.y && next.z == item.z;
                        *item = next;
                        if !unchanged {
                            moves.push((*eid, item.x, item.y, item.z));
                        }
                        if item.at_rest() {
                            settled.push(*eid);
                        }
                    }
                    {
                        let mut items = item_positions.write().await;
                        for (eid, x, y, z) in &moves {
                            items.set_position(*eid, *x, *y, *z);
                        }
                    }
                    for eid in settled {
                        if let Some(item) = moving.remove(&eid) {
                            channels.item_rest_tx.send((eid, item.x, item.y, item.z)).ok();
                        }
                    }
                }
            }
        }
    });
}

pub fn spawn_beacon_task(
    world: Arc<World>,
    tile_entities: Arc<RwLock<TileEntityStore>>,
    player_registry: Arc<PlayerRegistry>,
    channels: Channels,
) {
    tokio::spawn(async move {
        let mut interval = interval(Duration::from_ticks(beacon::APPLY_INTERVAL_TICKS as u64));
        loop {
            interval.tick().await;

            let beacons: Vec<(i32, i32, i32, u8, u8)> = {
                let store = tile_entities.read().await;
                store
                    .chunks()
                    .flat_map(|(_, tiles)| tiles.iter())
                    .filter_map(|(pos, tile)| match tile {
                        TileEntity::Beacon {
                            primary, secondary, ..
                        } => Some((pos.0, pos.1, pos.2, *primary, *secondary)),
                        _ => None,
                    })
                    .collect()
            };
            if beacons.is_empty() {
                continue;
            }
            let players = player_registry.get_all().await;

            for (bx, by, bz, primary, secondary) in beacons {
                let mut solid: HashMap<(i32, i32, i32), bool> = HashMap::new();
                for layer in 1..=beacon::MAX_LEVELS as i32 {
                    let y = by - layer;
                    if y < 0 {
                        break;
                    }
                    for dx in -layer..=layer {
                        for dz in -layer..=layer {
                            let block = world.get(bx + dx, y as u8, bz + dz).await;
                            solid.insert((bx + dx, y, bz + dz), beacon::is_pyramid_block(block.id));
                        }
                    }
                }
                let levels = beacon::pyramid_levels(bx, by, bz, |x, y, z| {
                    solid.get(&(x, y, z)).copied().unwrap_or(false)
                });

                let changed = {
                    let mut store = tile_entities.write().await;
                    match store.get_mut(&(bx, by, bz)) {
                        Some(TileEntity::Beacon { levels: stored, .. }) if *stored != levels => {
                            *stored = levels;
                            true
                        }
                        _ => false,
                    }
                };
                if changed && let Some(tile) = tile_entities.read().await.get(&(bx, by, bz)) {
                    channels
                        .block_entity_tx
                        .send((bx, by, bz, block_entity_action::BEACON, tile.clone()))
                        .ok();
                }
                let granted = beacon::applied(
                    levels,
                    EffectKind::from_id(primary),
                    EffectKind::from_id(secondary),
                );
                if granted.is_empty() {
                    continue;
                }

                let range = beacon::range(levels);
                let duration = beacon::duration_ticks(levels);
                for player in &players {
                    if (player.x - bx as f64).abs() > range || (player.z - bz as f64).abs() > range
                    {
                        continue;
                    }
                    for (effect, amplifier) in &granted {
                        channels
                            .splash_effect_tx
                            .send((player.uuid, effect.id(), *amplifier, duration))
                            .ok();
                    }
                }
            }
        }
    });
}

pub fn spawn_random_tick_task(world: Arc<World>, player_registry: Arc<PlayerRegistry>) {
    tokio::spawn(async move {
        let mut interval = interval(Duration::from_ticks(1));
        let mut lcg = random_tick::TickLcg::new(0x9E37_79B9);

        loop {
            interval.tick().await;

            let players = player_registry.position_snapshot().await;
            let active = active_chunks(&players);
            if active.is_empty() {
                continue;
            }

            let mut builds = 0;
            let mut due: Vec<(i32, u8, i32)> = Vec::new();

            for (cx, cz) in active {
                let positions = match world.blocks.tickable_cache(cx, cz).await {
                    Some(positions) => positions,
                    None if builds < RANDOM_TICK_INDEX_BUILDS_PER_TICK => {
                        builds += 1;
                        world.blocks.tickable_positions(cx, cz).await
                    }
                    None => continue,
                };
                for position in positions.iter() {
                    if random_tick_due(&mut lcg) {
                        due.push(*position);
                    }
                }
            }
            for (x, y, z) in due {
                tick_block_at(&world, x, y, z).await;
            }
        }
    });
}

fn active_chunks(players: &PlayerPositions) -> Vec<(i32, i32)> {
    let mut seen = HashSet::new();
    for player in players.everyone() {
        let (pcx, pcz) = (
            (player.x.floor() as i32) >> 4,
            (player.z.floor() as i32) >> 4,
        );
        for cx in (pcx - RANDOM_TICK_CHUNK_RADIUS)..=(pcx + RANDOM_TICK_CHUNK_RADIUS) {
            for cz in (pcz - RANDOM_TICK_CHUNK_RADIUS)..=(pcz + RANDOM_TICK_CHUNK_RADIUS) {
                seen.insert((cx, cz));
            }
        }
    }
    seen.into_iter().collect()
}

fn random_tick_due(lcg: &mut random_tick::TickLcg) -> bool {
    let (x, y, z) = lcg.next_in_section();
    let roll = (x as u32) | ((y as u32) << 4) | ((z as u32) << 8);
    roll < random_tick::DEFAULT_RANDOM_TICK_SPEED
}

async fn tick_block_at(world: &Arc<World>, x: i32, y: u8, z: i32) {
    let block = world.get(x, y, z).await;

    if growth::is_crop(block.id) {
        tick_crop(world, x, y, z, block).await;
    } else if block.id == blocks::FARMLAND {
        tick_farmland(world, x, y, z, block).await;
    } else if block.id == blocks::REEDS || block.id == blocks::CACTUS {
        tick_reed(world, x, y, z, block).await;
    }
}

async fn sees_sky(world: &Arc<World>, x: i32, y: u8, z: i32) -> bool {
    for above in (y as i32 + 1)..=255 {
        if !world.get(x, above as u8, z).await.is_air() {
            return false;
        }
    }
    true
}

async fn tick_crop(world: &Arc<World>, x: i32, y: u8, z: i32, block: Block) {
    if block.metadata >= growth::CROP_RIPE {
        return;
    }
    // TODO: when adding light calculate light too
    if !sees_sky(world, x, y, z).await {
        return;
    }

    let below = y.saturating_sub(1);
    let mut soil = [[(0u8, 0u8); 3]; 3];
    for (dx, row) in soil.iter_mut().enumerate() {
        for (dz, cell) in row.iter_mut().enumerate() {
            let neighbour = world.get(x + dx as i32 - 1, below, z + dz as i32 - 1).await;
            *cell = (neighbour.id, neighbour.metadata);
        }
    }

    let same = |id: u8| id == block.id;
    let around = growth::CropSurroundings {
        soil,
        same_west: same(world.get(x - 1, y, z).await.id),
        same_east: same(world.get(x + 1, y, z).await.id),
        same_north: same(world.get(x, y, z - 1).await.id),
        same_south: same(world.get(x, y, z + 1).await.id),
        same_diagonal: same(world.get(x - 1, y, z - 1).await.id)
            || same(world.get(x - 1, y, z + 1).await.id)
            || same(world.get(x + 1, y, z - 1).await.id)
            || same(world.get(x + 1, y, z + 1).await.id),
    };

    let roll = growth::crop_growth_roll(growth::crop_growth_chance(&around));
    if rand::rng().random_range(0..roll) != 0 {
        return;
    }

    let grown = Block::new(block.id, block.metadata + 1);
    world.set(x, y, z, grown).await;
}

async fn tick_farmland(world: &Arc<World>, x: i32, y: u8, z: i32, block: Block) {
    let mut near_water = false;
    'search: for dx in -growth::FARMLAND_WATER_REACH..=growth::FARMLAND_WATER_REACH {
        for dz in -growth::FARMLAND_WATER_REACH..=growth::FARMLAND_WATER_REACH {
            for dy in 0..=1 {
                let at = (y as i32 + dy).clamp(0, 255) as u8;
                let found = world.get(x + dx, at, z + dz).await;
                if found.id == blocks::WATER || found.id == blocks::FLOWING_WATER {
                    near_water = true;
                    break 'search;
                }
            }
        }
    }

    let above = world.get(x, y.saturating_add(1), z).await;
    let has_crop = growth::is_crop(above.id);

    let next = match farmland_outcome(block.metadata, near_water, has_crop) {
        FarmlandOutcome::Unchanged => return,
        FarmlandOutcome::Moisture(moisture) => Block::new(blocks::FARMLAND, moisture),
        FarmlandOutcome::RevertToDirt => Block::new(blocks::DIRT, 0),
    };

    world.set(x, y, z, next).await;
}

async fn tick_reed(world: &Arc<World>, x: i32, y: u8, z: i32, block: Block) {
    if !world.get(x, y.saturating_add(1), z).await.is_air() {
        return;
    }

    let mut height = 1;
    while height < growth::REED_MAX_HEIGHT {
        let below = y as i32 - height;
        if below < 0 || world.get(x, below as u8, z).await.id != block.id {
            break;
        }
        height += 1;
    }

    match reed_outcome(block.metadata, height, true) {
        ReedOutcome::Unchanged => {}
        ReedOutcome::Age(age) => {
            let aged = Block::new(block.id, age);
            world.set_quiet(x, y, z, aged).await;
        }
        ReedOutcome::GrowUpward => {
            let reset = Block::new(block.id, 0);
            let grown = Block::new(block.id, 0);
            world.set_quiet(x, y, z, reset).await;
            world.set(x, y.saturating_add(1), z, grown).await;
        }
    }
}

#[cfg(test)]
mod reachability_tests {
    use super::*;
    use coral_types::GameMode;

    fn player_at(x: f64, z: f64) -> Player {
        Player::new(
            1,
            uuid::Uuid::nil(),
            "p".to_string(),
            vec![],
            x,
            4.0,
            z,
            0.0,
            0.0,
            GameMode::Survival,
            20.0,
            20,
            5.0,
            0,
            0,
        )
    }

    #[test]
    fn nobody_online_reaches_nothing() {
        assert!(reachable_chunks(&[], 10).is_empty());
    }

    #[test]
    fn one_player_reaches_a_square_two_past_the_view_distance() {
        let live = reachable_chunks(&[player_at(0.5, 0.5)], 10);

        assert_eq!(live.len(), 25 * 25);
        assert!(live.contains(&(0, 0)));
        assert!(
            live.contains(&(12, 12)),
            "the far corner is still reachable"
        );
        assert!(!live.contains(&(13, 0)), "one chunk past the margin is not");
    }

    #[test]
    fn a_chunk_is_reachable_if_any_player_is_near_it() {
        let live = reachable_chunks(&[player_at(0.5, 0.5), player_at(1600.5, 0.5)], 10);

        assert!(live.contains(&(0, 0)));
        assert!(live.contains(&(100, 0)), "the second player's own chunk");
        assert!(!live.contains(&(50, 0)), "the gap between them is not");
    }

    #[test]
    fn a_player_west_of_the_origin_reaches_their_own_chunk() {
        let live = reachable_chunks(&[player_at(-1.0, -1.0)], 0);

        assert!(live.contains(&(-1, -1)));
        assert_eq!(live.len(), 5 * 5);
    }
}
