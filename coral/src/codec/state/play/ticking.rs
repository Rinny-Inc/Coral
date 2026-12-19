use std::{collections::HashMap, sync::Arc, time::Instant};

use coral_config::Config;
use coral_protocol::packets::play::{
    chat::builder::ChatBuilder,
    entity::MetadataValue,
    game::UpdateHealth,
    inventory::{Inventory, SetSlot},
};
use coral_server::{
    bounding_box::EntityBounds,
    effects::EffectKind,
    enchantment::{self, effect::respiration_spend_air, level_of},
    entity_tracker::EntityTracker,
    items::{ItemRegistry, drops::DroppedItems},
    player::{Player, registry::PlayerRegistry},
    projectile::{
        ARROW_COUNT_INDEX, ArrowCollect, Projectile, ProjectileKind, arrow_collect,
        arrow_stuck_timer,
    },
};
use coral_types::{GameMode, ext::TicksExt, ids::items};
use coral_world::{playerdata::MAX_AIR_TICKS, world::World};
use rand::RngExt;
use tokio::{
    net::TcpStream,
    sync::{RwLock, broadcast::Sender},
};
use tokio_util::codec::Framed;

use crate::{
    BreakAnimation, Channels, EquipmentUpdate, ItemInfo, ItemPickup, SoundEffect,
    codec::{
        Codec, PlayerState, send_packet,
        state::play::{apply_potion_effect, remove_effect},
    },
};

#[allow(clippy::too_many_arguments)]
pub async fn handle_tick(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    player_registry: &Arc<PlayerRegistry>,
    item_registry: &Arc<ItemRegistry>,
    config: &Config,
    item_spawn_times: &Arc<RwLock<HashMap<i32, Instant>>>,
    item_positions: &Arc<RwLock<DroppedItems>>,
    entity_tracker: &Arc<RwLock<EntityTracker>>,
    world: &Arc<World>,
    projectiles: &Arc<RwLock<Vec<Projectile>>>,
    channels: &Channels,
) {
    tick_effects(framed, state, player_registry, &channels.chat_tx).await;
    tick_block_breaking_progress(state, &channels.break_tx).await;
    tick_food_and_regen(framed, state, config, player_registry, &channels.chat_tx).await;
    tick_arrows_stuck(state);
    if let Some(update) = state.watcher.take_dirty(state.entity_id) {
        channels.meta_tx.send(update).ok();
    }
    let Some(player) = player_registry.get(&state.uuid).await else {
        return;
    };

    tick_eating(
        framed,
        state,
        &player,
        player_registry,
        item_registry,
        channels,
    )
    .await;
    tick_item_pickup(
        framed,
        state,
        &player,
        player_registry,
        item_registry,
        item_positions,
        item_spawn_times,
        entity_tracker,
        &channels.pickup_tx,
        &channels.equip_tx,
        &channels.sound_tx,
    )
    .await;
    tick_arrow_pickup(
        framed,
        state,
        &player,
        projectiles,
        entity_tracker,
        &channels.pickup_tx,
        &channels.sound_tx,
    )
    .await;
    tick_drowning(
        framed,
        state,
        &player,
        player_registry,
        world,
        &channels.sound_tx,
        &channels.chat_tx,
    )
    .await;
    tick_void_damage(framed, state, &player, player_registry, &channels.chat_tx).await;
    state
        .check_fire_lava_damage(
            framed,
            &player,
            world,
            player_registry,
            &channels.chat_tx,
            &channels.sound_tx,
        )
        .await;
}

fn tick_arrows_stuck(state: &mut PlayerState) {
    if state.arrows_stuck == 0 {
        return;
    }
    if state.arrow_hit_timer <= 0 {
        state.arrow_hit_timer = arrow_stuck_timer(state.arrows_stuck);
    }
    state.arrow_hit_timer -= 1;
    if state.arrow_hit_timer <= 0 {
        state.arrows_stuck -= 1;
        state
            .watcher
            .set(ARROW_COUNT_INDEX, MetadataValue::Byte(state.arrows_stuck));
    }
}

async fn tick_block_breaking_progress(
    state: &mut PlayerState,
    break_tx: &Arc<Sender<BreakAnimation>>,
) {
    if let Some((bx, by, bz)) = state.breaking_block
        && state.breaking_required_ticks > 0
    {
        let elapsed = (state.tick_count - state.breaking_started_tick).max(0) as u32;
        let progress = elapsed as f32 / state.breaking_required_ticks as f32;
        let stage = (progress * 10.0).floor() as u8;
        let stage = stage.min(9);
        break_tx.send((state.entity_id, bx, by, bz, stage)).ok();
    }
}
async fn tick_void_damage(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    player: &Player,
    player_registry: &Arc<PlayerRegistry>,
    chat_tx: &Arc<Sender<String>>,
) {
    if state.tick_count % 10 == 0 && player.y < -64.0 {
        let died = state.damage_player(framed, 4.0, player_registry).await;
        if died {
            chat_tx
                .send(ChatBuilder::plain_json(&format!(
                    "{} fell out of the world",
                    state.name
                )))
                .ok();
        }
    }
}

const PICKUP_REACH: f64 = 2.0;

#[allow(clippy::too_many_arguments)]
async fn tick_item_pickup(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    player: &Player,
    player_registry: &Arc<PlayerRegistry>,
    item_registry: &Arc<ItemRegistry>,
    item_positions: &Arc<RwLock<DroppedItems>>,
    item_spawn_times: &Arc<RwLock<HashMap<i32, Instant>>>,
    entity_tracker: &Arc<RwLock<EntityTracker>>,
    pickup_tx: &Arc<Sender<ItemPickup>>,
    equip_tx: &Arc<Sender<EquipmentUpdate>>,
    sound_tx: &Arc<Sender<SoundEffect>>,
) {
    let player_bb = EntityBounds::player(state.is_sneaking);
    let item_bb = EntityBounds::item();

    let mut picked_up: Vec<i32> = vec![];
    let mut to_send: Vec<(i16, i16, u8, i16)> = vec![];
    let mut held_item_changed: Option<i16> = None;

    {
        let spawn_times = item_spawn_times.read().await;
        let mut items = item_positions.write().await;

        let nearby: Vec<ItemInfo> = items
            .candidates_near(player.x, player.z, PICKUP_REACH)
            .copied()
            .collect();

        for (eid, ix, iy, iz, item_id, count, metadata) in nearby {
            if !player_bb.intersects(player.x, player.y, player.z, &item_bb, ix, iy, iz) {
                continue;
            }
            let age = spawn_times
                .get(&eid)
                .map(|t| t.elapsed().as_ticks())
                .unwrap_or(0);

            if age < 5 {
                continue;
            }

            let outcome = state.inventory.add_item(item_id, count, metadata);
            if outcome.touched.is_empty() {
                continue;
            }

            if outcome.leftover == 0 {
                items.remove(eid);
                picked_up.push(eid);
            } else {
                items.set_count(eid, outcome.leftover);
            }
            for (packet_slot, internal_idx) in &outcome.touched {
                let actual_count = state.inventory.slots[*internal_idx]
                    .as_ref()
                    .map(|s| s.count)
                    .unwrap_or(0);

                to_send.push((*packet_slot, item_id, actual_count, metadata));

                if *internal_idx == state.held_slot as usize {
                    held_item_changed = Some(item_id);
                }
            }
        }
    }
    if !picked_up.is_empty() {
        {
            let mut spawn_times = item_spawn_times.write().await;
            for eid in &picked_up {
                spawn_times.remove(eid);
            }
        }
        entity_tracker.write().await.untrack_many(&picked_up);
    }
    if to_send.is_empty() {
        return;
    }

    for (slot, item_id, count, metadata) in to_send {
        send_packet(
            framed,
            SetSlot {
                window_id: 0,
                slot,
                item_id,
                count,
                metadata,
                nbt: None,
            },
        )
        .await;
    }
    if let Some(item_id) = held_item_changed {
        state.held_item = item_registry.resolve(item_id);
        player_registry.update_held_item(&state.uuid, item_id).await;
        state.send_held_equip(equip_tx);
    }
    for eid in picked_up {
        pickup_tx.send((state.entity_id, state.uuid, eid)).ok();
        let pitch = (63i16 + rand::rng().random_range(-12i16..=12)).clamp(0, 255) as u8;
        sound_tx
            .send(("random.pop", player.x, player.y, player.z, 0.2, pitch))
            .ok();
    }
}
async fn tick_arrow_pickup(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    player: &Player,
    projectiles: &Arc<RwLock<Vec<Projectile>>>,
    entity_tracker: &Arc<RwLock<EntityTracker>>,
    pickup_tx: &Arc<Sender<ItemPickup>>,
    sound_tx: &Arc<Sender<SoundEffect>>,
) {
    let player_bb = EntityBounds::player(state.is_sneaking);
    let arrow_bb = EntityBounds::projectile();
    let in_creative = state.gamemode == GameMode::Creative;

    let mut taken: Vec<(i32, f64, f64, f64)> = vec![];
    let mut to_send: Vec<(i16, i16, u8, i16)> = vec![];

    {
        let mut list = projectiles.write().await;
        list.retain(|proj| {
            if !matches!(proj.kind, ProjectileKind::Arrow { .. }) {
                return true;
            }
            match arrow_collect(proj.ticks_in_ground, proj.free_shot, in_creative) {
                ArrowCollect::Leave => return true,
                ArrowCollect::Vanish => {
                    if !player_bb.intersects(
                        player.x, player.y, player.z, &arrow_bb, proj.x, proj.y, proj.z,
                    ) {
                        return true;
                    }
                    taken.push((proj.entity_id, proj.x, proj.y, proj.z));
                    return false;
                }
                ArrowCollect::Give => {}
            }
            if !player_bb.intersects(
                player.x, player.y, player.z, &arrow_bb, proj.x, proj.y, proj.z,
            ) {
                return true;
            }

            let outcome = state.inventory.add_item(items::ARROW, 1, 0);
            // No room, the arrow is left standing
            if outcome.touched.is_empty() || outcome.leftover > 0 {
                return true;
            }
            for (packet_slot, internal_idx) in &outcome.touched {
                let count = state.inventory.slots[*internal_idx]
                    .as_ref()
                    .map(|s| s.count)
                    .unwrap_or(0);
                to_send.push((*packet_slot, items::ARROW, count, 0));
            }
            taken.push((proj.entity_id, proj.x, proj.y, proj.z));
            false
        });
    }
    if taken.is_empty() {
        return;
    }

    for (slot, item_id, count, metadata) in to_send {
        send_packet(
            framed,
            SetSlot {
                window_id: 0,
                slot,
                item_id,
                count,
                metadata,
                nbt: None,
            },
        )
        .await;
    }

    let ids: Vec<i32> = taken.iter().map(|(eid, ..)| *eid).collect();
    entity_tracker.write().await.untrack_many(&ids);

    for (eid, x, y, z) in taken {
        pickup_tx.send((state.entity_id, state.uuid, eid)).ok();
        let mut rng = rand::rng();
        let pitch = ((rng.random::<f32>() - rng.random::<f32>()) * 0.7 + 1.0) * 2.0;
        sound_tx
            .send(("random.pop", x, y, z, 0.2, (pitch * 63.0).min(255.0) as u8))
            .ok();
    }
}
async fn tick_eating(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    player: &Player,
    player_registry: &Arc<PlayerRegistry>,
    item_registry: &Arc<ItemRegistry>,
    channels: &Channels,
) {
    if let Some(started) = state.eating
        && started.elapsed().as_millis() >= 1600
    {
        state.eating = None;

        if state.held_item.id() == items::POTION {
            let meta = state.inventory.slots[state.held_slot as usize]
                .as_ref()
                .map(|s| s.metadata)
                .unwrap_or(0);
            let effects = coral_server::items::potions::potion_effects(meta);
            for pe in effects {
                apply_potion_effect(framed, state, player_registry, pe).await;
            }
            state
                .consume_held_one(framed, player_registry, item_registry, channels)
                .await;
        } else if let Some((hunger, saturation)) = item_registry.food_value(state.held_item.id()) {
            state.food = (state.food + hunger).min(20);
            state.food_saturation = (state.food_saturation + saturation).min(state.food as f32);

            state
                .consume_held_one(framed, player_registry, item_registry, channels)
                .await;
            player_registry
                .update_health(&state.uuid, state.health, state.food, state.food_saturation)
                .await;
            send_packet(
                framed,
                UpdateHealth {
                    health: state.health,
                    food: state.food,
                    food_saturation: state.food_saturation,
                },
            )
            .await;

            channels
                .sound_tx
                .send(("random.burp", player.x, player.y, player.z, 0.5, 63))
                .ok();
        }
    }
}
async fn tick_drowning(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    player: &Player,
    player_registry: &Arc<PlayerRegistry>,
    world: &Arc<World>,
    sound_tx: &Arc<Sender<SoundEffect>>,
    chat_tx: &Arc<Sender<String>>,
) {
    let submerged = player.is_head_submerged(world).await;
    let can_drown = state.gamemode == GameMode::Survival && !state.is_flying;
    if submerged && can_drown {
        if state.air_ticks > 0 {
            let respiration = Inventory::ARMOR_SLOTS
                .filter_map(|idx| state.inventory.slots[idx].as_ref())
                .map(|stack| level_of(stack, enchantment::RESPIRATION))
                .max()
                .unwrap_or(0);
            let roll = rand::rng().random_range(0..=respiration);
            if respiration_spend_air(respiration, roll) {
                state.air_ticks -= 1;
            }
        } else {
            // out of air -> take damage every 20 ticks
            if state.tick_count % 20 == 0 {
                let died = state.damage_player(framed, 2.0, player_registry).await;
                sound_tx
                    .send(("damage.drown", player.x, player.y, player.z, 1.0, 63))
                    .ok();
                if died {
                    chat_tx
                        .send(ChatBuilder::plain_json(&format!("{} drowned", state.name)))
                        .ok();
                }
            }
        }
    } else if state.air_ticks < MAX_AIR_TICKS {
        state.air_ticks = (state.air_ticks + 4).min(MAX_AIR_TICKS);
    }
    if state.air_ticks != state.last_sent_air_tick {
        state.last_sent_air_tick = state.air_ticks;
        state.watcher.set(1, MetadataValue::Short(state.air_ticks));
        player_registry
            .update_air_tick(&state.uuid, state.air_ticks)
            .await;
    }
}
async fn tick_food_and_regen(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    config: &Config,
    player_registry: &Arc<PlayerRegistry>,
    chat_tx: &Arc<Sender<String>>,
) {
    if state.gamemode != GameMode::Survival {
        return;
    }
    if config.world.difficulty == 0 {
        if state.health < 20.0 {
            state.regen_timer += 1;
            if state.regen_timer >= 80 {
                state.regen_timer = 0;
                state.health = (state.health + 1.0).min(20.0);
                player_registry
                    .update_health(&state.uuid, state.health, state.food, state.food_saturation)
                    .await;
                send_packet(
                    framed,
                    UpdateHealth {
                        health: state.health,
                        food: state.food,
                        food_saturation: state.food_saturation,
                    },
                )
                .await;
            }
        } else {
            state.regen_timer = 0;
        }
        return;
    }
    if state.food_exhaustion >= 4.0 {
        state.food_exhaustion -= 4.0;

        if state.food_saturation > 0.0 {
            state.food_saturation = (state.food_saturation - 1.0).max(0.0);
        } else if state.food > 0 {
            state.food -= 1;
            state.food_saturation = 0.0;

            player_registry
                .update_health(&state.uuid, state.health, state.food, state.food_saturation)
                .await;

            send_packet(
                framed,
                UpdateHealth {
                    health: state.health,
                    food: state.food,
                    food_saturation: state.food_saturation,
                },
            )
            .await;
        }
    }
    if state.food >= 18 && state.health < 20.0 {
        state.regen_timer += 1;

        if state.regen_timer >= 80 {
            state.regen_timer = 0;
            state.health = (state.health + 1.0).min(20.0);
            state.food_exhaustion += 3.0;

            player_registry
                .update_health(&state.uuid, state.health, state.food, state.food_saturation)
                .await;
            send_packet(
                framed,
                UpdateHealth {
                    health: state.health,
                    food: state.food,
                    food_saturation: state.food_saturation,
                },
            )
            .await;
        }
    } else {
        state.regen_timer = 0;
    }

    if state.food == 0 && state.tick_count % 80 == 0 {
        let min_health = match config.world.difficulty {
            1 => 10.0,
            2 => 1.0,
            3 => 0.0,
            _ => 1.0,
        };

        if state.health > min_health {
            state.health = (state.health - 1.0).max(min_health);
            let just_died = state.health <= 0.0 && !state.is_dead;
            state.is_dead = state.health <= 0.0;

            if just_died {
                chat_tx
                    .send(ChatBuilder::plain_json(&format!(
                        "{} starved to death",
                        state.name
                    )))
                    .ok();
            }

            player_registry
                .update_health(&state.uuid, state.health, state.food, state.food_saturation)
                .await;

            send_packet(
                framed,
                UpdateHealth {
                    health: state.health,
                    food: state.food,
                    food_saturation: state.food_saturation,
                },
            )
            .await;
        }
    }
}
async fn tick_effects(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    player_registry: &Arc<PlayerRegistry>,
    chat_tx: &Arc<Sender<String>>,
) {
    let mut expired: Vec<EffectKind> = vec![];
    let mut regen_from_effect = false;
    let mut poison_tick = false;
    let mut wither_tick = false;

    for effect in state.active_effects.iter_mut() {
        effect.remaining_ticks -= 1;
        if effect.remaining_ticks <= 0 {
            expired.push(effect.kind);
            continue;
        }

        match &effect.kind {
            EffectKind::Regeneration => {
                let interval = (50 / (1 + effect.amplifier as i32)).max(1);
                if state.tick_count % interval as i64 == 0 {
                    regen_from_effect = true;
                }
            }
            EffectKind::Poison => {
                let interval = (25 / (1 + effect.amplifier as i32)).max(1);
                if state.tick_count % interval as i64 == 0 {
                    poison_tick = true;
                }
            }
            EffectKind::Wither => {
                let interval = (40 / (1 + effect.amplifier as i32)).max(1);
                if state.tick_count % interval as i64 == 0 {
                    wither_tick = true;
                }
            }
            _ => {}
        }
    }

    if regen_from_effect && state.health < 20.0 + state.absorption_hp {
        state.health = (state.health + 1.0).min(20.0 + state.absorption_hp);
        player_registry
            .update_health(&state.uuid, state.health, state.food, state.food_saturation)
            .await;
        send_packet(
            framed,
            UpdateHealth {
                health: state.health,
                food: state.food,
                food_saturation: state.food_saturation,
            },
        )
        .await;
    }
    if poison_tick && state.health > 1.0 {
        state.health = (state.health - 1.0).max(1.0);
        player_registry
            .update_health(&state.uuid, state.health, state.food, state.food_saturation)
            .await;
        send_packet(
            framed,
            UpdateHealth {
                health: state.health,
                food: state.food,
                food_saturation: state.food_saturation,
            },
        )
        .await;
    }
    if wither_tick {
        let died = state.damage_player(framed, 1.0, player_registry).await;
        if died {
            chat_tx
                .send(ChatBuilder::plain_json(&format!(
                    "{} withered away",
                    state.name
                )))
                .ok();
        }
    }

    for kind in expired {
        remove_effect(framed, state, kind, player_registry).await;
        if kind == EffectKind::Absorption {
            state.absorption_hp = 0.0;
        }
    }
}
