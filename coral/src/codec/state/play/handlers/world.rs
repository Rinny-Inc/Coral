use std::time::Instant;

use coral_protocol::packets::play::{
    block::{DigStatus, HeldItemChange, PlayerBlockPlacement, PlayerDig},
    entity::TileEntity,
    inventory::{Inventory, ItemStack},
};
use coral_server::{
    bounding_box::EntityBounds,
    enchantment::{self, effect, level_of},
    entity_tracker::TrackedEntity,
    experience::{self, XpOrb},
    items::{
        drop_physics::break_drop_velocity,
        drops::{block_drop, fortune_applies, silk_touch_drop},
    },
    mining::{break_time_ticks, can_harvest},
    player::registry::next_entity_id,
    projectile::{Arrow, Projectile, ProjectileKind, power_damage_rating, throw_origin},
    reach,
};
use coral_types::ids::{EMPTY_SLOT, items};
use coral_types::{GameMode, ids::blocks};
use coral_world::blocks::{
    Block,
    from_item::{
        bed_facing, bed_halves, bed_head_offset, bed_partner_offset, block_for_item, door_facing,
        door_halves, door_hinge_right, is_bed_item, is_two_block_item,
    },
    hinge::door_partner_y,
    placement_metadata,
};
use rand::RngExt;
use tokio::net::TcpStream;
use tokio_util::codec::Framed;

use crate::{
    codec::{
        Codec, PlayerState, send_packet,
        state::play::{
            PlayCtx, block_break_sound, drop_item_in_world, handlers::Flow, interact,
            refuse_out_of_reach,
        },
    },
    fluid_sim::queue_fluid_update,
    tasks::spawn_world_drop,
};

async fn out_of_reach(
    framed: &mut Framed<TcpStream, Codec>,
    state: &PlayerState,
    ctx: &PlayCtx<'_>,
    bx: i32,
    by: i32,
    bz: i32,
) -> bool {
    if let Some(me) = ctx.player_registry.get(&state.uuid).await
        && !reach::can_reach_block(
            (me.x, me.y, me.z),
            state.is_sneaking,
            state.gamemode,
            bx,
            by,
            bz,
        )
    {
        refuse_out_of_reach(framed, ctx.world, &state.name, bx, by, bz).await;
        return true;
    }
    false
}

pub(in crate::codec::state::play) async fn player_dig(
    dig: PlayerDig,
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    ctx: &PlayCtx<'_>,
) -> Flow {
    if dig.status.needs_reach_check()
        && out_of_reach(framed, state, ctx, dig.x, dig.y as i32, dig.z).await
    {
        return Flow::Continue;
    }

    match dig.status {
        DigStatus::StartDig => start_dig(&dig, state, ctx).await,
        DigStatus::CancelDig => cancel_dig(state, ctx),
        DigStatus::FinishDig => finish_dig(framed, state, ctx).await,
        DigStatus::DropItem(is_itemstack) => drop_item(is_itemstack, framed, state, ctx).await,
        DigStatus::ShootOrFinishEating => shoot_or_finish_eating(state, ctx).await,
    }
}

async fn break_pair_partner(bx: i32, by: u8, bz: i32, block: Block, ctx: &PlayCtx<'_>) {
    let (px, py, pz) = if block.id == blocks::BED {
        let (dx, dz) = bed_partner_offset(block.metadata);
        (bx + dx, by, bz + dz)
    } else if let Some(partner_y) = door_partner_y(block.id, block.metadata, by) {
        (bx, partner_y, bz)
    } else {
        return;
    };
    if ctx.world.get(px, py, pz).await.id != block.id {
        return;
    }

    ctx.world.set(px, py, pz, Block::air()).await;
    queue_fluid_update(px, py as i32, pz, ctx.fluid_queue).await;
}

async fn place_door(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    ctx: &PlayCtx<'_>,
    block_id: u8,
    tx: i32,
    ty: i32,
    tz: i32,
) -> Flow {
    if ty + 1 > 255 || !ctx.world.get(tx, ty as u8, tz).await.is_air() {
        return Flow::Continue;
    }
    if !ctx.world.get(tx, (ty + 1) as u8, tz).await.is_air() {
        return Flow::Continue;
    }

    let yaw = ctx
        .player_registry
        .get(&state.uuid)
        .await
        .map(|p| p.yaw)
        .unwrap_or(0.0);
    let facing = door_facing(yaw);

    let (left, right) = door_sides(facing);
    let mut solid = [0u8; 2];
    let mut same_door = [false; 2];
    for (slot, (dx, dz)) in [left, right].into_iter().enumerate() {
        for dy in 0..2 {
            let neighbour = ctx.world.get(tx + dx, (ty + dy) as u8, tz + dz).await;
            if neighbour.id == block_id {
                same_door[slot] = true;
            } else if ctx.block_registry.is_solid(neighbour.id) {
                solid[slot] += 1;
            }
        }
    }

    let hinge_right = door_hinge_right(solid[0], solid[1], same_door[0], same_door[1]);
    let (lower, upper) = door_halves(facing, hinge_right);

    if state.gamemode == GameMode::Survival {
        state
            .consume_held_one(framed, ctx.player_registry, ctx.item_registry, ctx.channels)
            .await;
    }

    ctx.world
        .set(tx, ty as u8, tz, Block::new(block_id, lower))
        .await;
    ctx.world
        .set(tx, (ty + 1) as u8, tz, Block::new(block_id, upper))
        .await;
    queue_fluid_update(tx, ty, tz, ctx.fluid_queue).await;

    ctx.channels
        .sound_tx
        .send((
            "random.door_close",
            tx as f64,
            ty as f64,
            tz as f64,
            1.0,
            63,
        ))
        .ok();

    Flow::Continue
}
async fn place_bed(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    ctx: &PlayCtx<'_>,
    block_id: u8,
    tx: i32,
    ty: i32,
    tz: i32,
) -> Flow {
    let yaw = ctx
        .player_registry
        .get(&state.uuid)
        .await
        .map(|p| p.yaw)
        .unwrap_or(0.0);
    let facing = bed_facing(yaw);
    let (dx, dz) = bed_head_offset(facing);
    let (hx, hz) = (tx + dx, tz + dz);

    if ty < 1 {
        return Flow::Continue;
    }

    for (bx, bz) in [(tx, tz), (hx, hz)] {
        if !ctx.world.get(bx, ty as u8, bz).await.is_air() {
            return Flow::Continue;
        }
        let below = ctx.world.get(bx, (ty - 1) as u8, bz).await;
        if !ctx.block_registry.is_solid(below.id) {
            return Flow::Continue;
        }
    }

    let (foot, head) = bed_halves(facing);

    if state.gamemode == GameMode::Survival {
        state
            .consume_held_one(framed, ctx.player_registry, ctx.item_registry, ctx.channels)
            .await;
    }

    ctx.world
        .set(tx, ty as u8, tz, Block::new(block_id, foot))
        .await;
    ctx.world
        .set(hx, ty as u8, hz, Block::new(block_id, head))
        .await;
    queue_fluid_update(tx, ty, tz, ctx.fluid_queue).await;
    queue_fluid_update(hx, ty, hz, ctx.fluid_queue).await;

    Flow::Continue
}

fn door_sides(facing: u8) -> ((i32, i32), (i32, i32)) {
    match facing {
        0 => ((0, -1), (0, 1)), // facing east:  left north, right south
        1 => ((1, 0), (-1, 0)), // facing south: left east,  right west
        2 => ((0, 1), (0, -1)), // facing west:  left south, right north
        _ => ((-1, 0), (1, 0)), // facing north: left west,  right east
    }
}

fn held_efficiency(state: &PlayerState) -> u8 {
    state.inventory.slots[state.held_slot as usize]
        .as_ref()
        .map(|stack| enchantment::level_of(stack, enchantment::EFFICIENCY))
        .unwrap_or(0)
}

fn helmet_aqua_affinity(state: &PlayerState) -> bool {
    state.inventory.slots[Inventory::ARMOR_HELMET]
        .as_ref()
        .map(|stack| level_of(stack, enchantment::AQUA_AFFINITY))
        .unwrap_or(0)
        > 0
}

async fn remove_tile_entity_spilling_contents(bx: i32, by: i32, bz: i32, ctx: &PlayCtx<'_>) {
    let Some(tile) = ctx.tile_entities.write().await.remove(&(bx, by, bz)) else {
        return;
    };
    for stack in tile.contents() {
        spawn_world_drop(
            (bx as f64 + 0.5, by as f64 + 0.5, bz as f64 + 0.5),
            (stack.item_id, stack.count, stack.metadata, stack.nbt),
            ctx.entity_tracker,
            ctx.item_spawn_times,
            ctx.item_positions,
            ctx.config.tracking.item,
            ctx.channels,
        )
        .await;
    }
}

async fn start_dig(dig: &PlayerDig, state: &mut PlayerState, ctx: &PlayCtx<'_>) -> Flow {
    let block = ctx.world.get(dig.x, dig.y, dig.z).await;

    if state.gamemode == GameMode::Creative {
        ctx.world.set(dig.x, dig.y, dig.z, Block::air()).await;
        queue_fluid_update(dig.x, dig.y as i32, dig.z, ctx.fluid_queue).await;
        break_pair_partner(dig.x, dig.y, dig.z, block, ctx).await;
        ctx.channels
            .sound_tx
            .send((
                block_break_sound(block.id),
                dig.x as f64 + 0.5,
                dig.y as f64 + 0.5,
                dig.z as f64 + 0.5,
                1.0,
                63,
            ))
            .ok();

        remove_tile_entity_spilling_contents(dig.x, dig.y as i32, dig.z, ctx).await;
        return Flow::Continue;
    }
    let in_water = state.is_head_in_water(ctx.world).await;
    let required = break_time_ticks(
        ctx.item_registry,
        ctx.block_registry,
        state.held_item.id(),
        block.id,
        in_water,
        state.was_on_ground,
        held_efficiency(state),
        helmet_aqua_affinity(state),
    );

    state.breaking_block = Some((dig.x, dig.y as i32, dig.z));
    state.breaking_started_tick = state.tick_count;
    state.breaking_required_ticks = required;
    ctx.channels
        .break_tx
        .send((state.entity_id, dig.x, dig.y as i32, dig.z, 0))
        .ok();
    Flow::Continue
}

fn cancel_dig(state: &mut PlayerState, ctx: &PlayCtx<'_>) -> Flow {
    if let Some((bx, by, bz)) = state.breaking_block.take() {
        ctx.channels
            .break_tx
            .send((state.entity_id, bx, by, bz, 255))
            .ok();
    }
    Flow::Continue
}

async fn finish_dig(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    ctx: &PlayCtx<'_>,
) -> Flow {
    if state.gamemode != GameMode::Survival {
        return Flow::Continue;
    }
    if let Some((bx, by, bz)) = state.breaking_block.take() {
        let block = ctx.world.get(bx, by as u8, bz).await;

        let in_water = state.is_head_in_water(ctx.world).await;
        let required_ticks = break_time_ticks(
            ctx.item_registry,
            ctx.block_registry,
            state.held_item.id(),
            block.id,
            in_water,
            state.was_on_ground,
            held_efficiency(state),
            helmet_aqua_affinity(state),
        );
        let elapsed = (state.tick_count - state.breaking_started_tick).max(0) as u32;

        if elapsed < required_ticks {
            // Nothin was written:
            // this re-assert tbe block the client started breaking to put it back where it had vanished
            ctx.channels
                .block_tx
                .send((bx, by, bz, block.id as i32, block.metadata))
                .ok();
            state.breaking_block = Some((bx, by, bz));
            return Flow::Continue;
        }
        ctx.world.set(bx, by as u8, bz, Block::air()).await;
        queue_fluid_update(bx, by, bz, ctx.fluid_queue).await;
        break_pair_partner(bx, by as u8, bz, block, ctx).await;
        ctx.channels
            .break_tx
            .send((state.entity_id, bx, by, bz, 10))
            .ok();
        ctx.channels
            .particle_tx
            .send((
                state.entity_id,
                37,
                bx as f32 + 0.5,
                by as f32 + 0.5,
                bz as f32 + 0.5,
                0.3,
                0.3,
                0.3,
                block.id as f32,
                8,
                [block.id as i32 | ((block.metadata as i32) << 12), 0],
            ))
            .ok();
        ctx.channels
            .sound_tx
            .send((
                block_break_sound(block.id),
                bx as f64 + 0.5,
                by as f64 + 0.5,
                bz as f64 + 0.5,
                1.0,
                63,
            ))
            .ok();

        remove_tile_entity_spilling_contents(bx, by, bz, ctx).await;

        if !block.is_air() && block.id > 0 {
            let can_drop = can_harvest(
                ctx.item_registry,
                ctx.block_registry,
                state.held_item.id(),
                block.id,
            );

            let silk = state.inventory.slots[state.held_slot as usize]
                .as_ref()
                .map(|stack| level_of(stack, enchantment::SILK_TOUCH))
                .unwrap_or(0)
                > 0;
            let silked = silk
                .then(|| silk_touch_drop(block.id, block.metadata))
                .flatten();

            if can_drop
                && let Some((drop_id, drop_count, drop_metadata)) =
                    silked.or_else(|| block_drop(block.id, block.metadata))
            {
                let fortune = state.inventory.slots[state.held_slot as usize]
                    .as_ref()
                    .map(|stack| enchantment::level_of(stack, enchantment::FORTUNE))
                    .unwrap_or(0);
                let drop_count = if silked.is_none() && fortune > 0 && fortune_applies(block.id) {
                    let roll = rand::rng().random_range(0..fortune + 2);
                    drop_count.saturating_mul(effect::fortune_multiplier(fortune, roll))
                } else {
                    drop_count
                };

                let drop_eid = next_entity_id();
                let x = bx as f64 + 0.5;
                let y = by as f64 + 0.5;
                let z = bz as f64 + 0.5;
                let (vx, vy, vz) = break_drop_velocity();

                ctx.entity_tracker.write().await.track(TrackedEntity::item(
                    drop_eid,
                    x,
                    y,
                    z,
                    ctx.config.tracking.item,
                ));
                ctx.item_spawn_times
                    .write()
                    .await
                    .insert(drop_eid, Instant::now());
                ctx.item_positions.write().await.insert((
                    drop_eid,
                    x,
                    y,
                    z,
                    drop_id,
                    drop_count,
                    drop_metadata,
                    None,
                ));
                ctx.channels
                    .item_tx
                    .send((
                        drop_eid,
                        x,
                        y,
                        z,
                        drop_id,
                        drop_count,
                        drop_metadata,
                        vx,
                        vy,
                        vz,
                        None,
                    ))
                    .ok();
            }

            let xp = experience::xp_for_block(block.id);
            if xp > 0 {
                let orb_eid = next_entity_id();
                let ox = bx as f64 + 0.5;
                let oy = by as f64 + 0.5;
                let oz = bz as f64 + 0.5;

                ctx.entity_tracker
                    .write()
                    .await
                    .track(TrackedEntity::experience_orb(
                        orb_eid,
                        ox,
                        oy,
                        oz,
                        ctx.config.tracking.experience_orb,
                    ));

                ctx.xp_orbs.write().await.push(XpOrb {
                    entity_id: orb_eid,
                    x: ox,
                    y: oy,
                    z: oz,
                    vy: 0.2,
                    amount: xp,
                    ticks_alive: 0,
                });
                ctx.channels
                    .xp_orb_spawn_tx
                    .send((orb_eid, ox, oy, oz, xp))
                    .ok();
            }
        }
    }
    let broke = state.damage_item(1, ctx.item_registry);
    state
        .sync_held_slot_after_damage(
            framed,
            ctx.player_registry,
            ctx.item_registry,
            ctx.channels,
            broke,
        )
        .await;
    Flow::Continue
}

async fn drop_item(
    is_itemstack: bool,
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    ctx: &PlayCtx<'_>,
) -> Flow {
    let hotbar_slot = state.held_slot as usize;

    if state.inventory.slots[hotbar_slot].is_none() {
        return Flow::Continue;
    }

    let item = if is_itemstack {
        state.inventory.slots[hotbar_slot].take()
    } else if let Some(slot) = state.inventory.slots[hotbar_slot].as_mut() {
        slot.count -= 1;
        let dropped = ItemStack {
            item_id: slot.item_id,
            count: 1,
            metadata: slot.metadata,
            durability: 0,
            nbt: None,
        };
        if slot.count == 0 {
            state.inventory.slots[hotbar_slot] = None;
        }
        Some(dropped)
    } else {
        None
    };

    if let Some(dropped) = item {
        state
            .sync_hotbar_slot(framed, ctx.player_registry, ctx.item_registry, ctx.channels)
            .await;

        drop_item_in_world(
            dropped,
            state.entity_id,
            ctx.player_registry,
            ctx.channels,
            ctx.item_spawn_times,
            ctx.entity_tracker,
            ctx.item_positions,
            ctx.config.tracking.item,
        )
        .await;

        send_packet(
            framed,
            HeldItemChange {
                slot: state.held_slot as i16,
            },
        )
        .await;
    }
    Flow::Continue
}

async fn shoot_or_finish_eating(state: &mut PlayerState, ctx: &PlayCtx<'_>) -> Flow {
    if let Some(charge_start) = state.bow_charging.take()
        && state.held_item.id() == items::BOW
    {
        let charge_secs = charge_start.elapsed().as_secs_f32().min(1.0);

        if charge_secs < 0.1 {
            return Flow::Continue;
        }

        let power = ((charge_secs * charge_secs + charge_secs * 2.0) / 3.0).clamp(0.0, 1.0);

        if let Some(p) = ctx.player_registry.get(&state.uuid).await {
            let (dx, dy, dz) = p.get_head_direction();
            let speed = power as f64 * 3.0;
            let arrow_eid = next_entity_id();

            let arrow_origin = throw_origin(
                p.x,
                p.y + EntityBounds::player_eye_height(p.is_sneaking, p.is_sleeping),
                p.z,
                p.yaw,
            );

            let bow = state.inventory.slots[state.held_slot as usize].clone();
            let power_level = bow
                .as_ref()
                .map(|stack| enchantment::level_of(stack, enchantment::POWER))
                .unwrap_or(0);
            let punch = bow
                .as_ref()
                .map(|stack| enchantment::level_of(stack, enchantment::PUNCH))
                .unwrap_or(0);
            let flaming = bow
                .as_ref()
                .map(|stack| enchantment::level_of(stack, enchantment::FLAME) > 0)
                .unwrap_or(false);
            let infinite = bow
                .as_ref()
                .map(|stack| enchantment::level_of(stack, enchantment::INFINITY) > 0)
                .unwrap_or(false);

            let free_shot = state.gamemode == GameMode::Creative || infinite;

            let proj = Projectile {
                entity_id: arrow_eid,
                owner_entity_id: state.entity_id,
                kind: ProjectileKind::Arrow(Arrow {
                    critical: power >= 1.0,
                    free_shot,
                    damage_rating: power_damage_rating(power_level),
                    knockback_strength: punch,
                    burn_ticks: if flaming {
                        effect::FLAME_TARGET_BURN_TICKS
                    } else {
                        0
                    },
                    ticks_in_ground: None,
                }),
                x: arrow_origin.0,
                y: arrow_origin.1,
                z: arrow_origin.2,
                vx: dx * speed + state.velocity.0,
                vy: dy * speed + state.velocity.1.max(0.0),
                vz: dz * speed + state.velocity.2,
                ticks_alive: 0,
            };

            ctx.projectiles.write().await.push(proj.clone());
            ctx.channels
                .projectile_spawn_tx
                .send((
                    arrow_eid,
                    state.entity_id,
                    proj.kind.clone(),
                    proj.x,
                    proj.y,
                    proj.z,
                    proj.vx,
                    proj.vy,
                    proj.vz,
                ))
                .ok();

            ctx.channels
                .sound_tx
                .send(("random.bow", p.x, p.y, p.z, 1.0, 63))
                .ok();

            if state.gamemode == GameMode::Survival && !infinite {
                state.consume_arrow_from_inventory();
            }
        }
        return Flow::Continue;
    }
    Flow::Continue
}

pub(in crate::codec::state::play) async fn player_block_placement(
    place: PlayerBlockPlacement,
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    ctx: &PlayCtx<'_>,
) -> Flow {
    let Some(face) = place.face else {
        if interact::try_with_item(
            framed,
            state,
            ctx.item_registry,
            ctx.player_registry,
            ctx.projectiles,
            ctx.channels,
        )
        .await
        {
            return Flow::Continue;
        }
        if interact::try_with_item_on_block(
            framed,
            &place,
            state,
            ctx.player_registry,
            ctx.item_registry,
            ctx.world,
            ctx.tile_entities,
            ctx.fluid_queue,
            ctx.projectiles,
            ctx.channels,
            None,
        )
        .await
        {
            return Flow::Continue;
        }
        return Flow::Continue;
    };

    if out_of_reach(framed, state, ctx, place.x, place.y as i32, place.z).await {
        return Flow::Continue;
    }

    if interact::try_with_block(
        framed,
        &place,
        state,
        ctx.player_registry,
        ctx.item_registry,
        ctx.world,
        ctx.tile_entities,
        ctx.fluid_queue,
        ctx.projectiles,
        ctx.channels,
        ctx.recipes,
    )
    .await
        || place.held_item_id == EMPTY_SLOT
        || state.gamemode >= GameMode::Adventure
    {
        return Flow::Continue;
    }
    let (tx, ty, tz) = face.to_placement(place.x, place.y as i32, place.z);

    if !(0..=255).contains(&ty) {
        return Flow::Continue;
    }

    let Some(block_id) = block_for_item(place.held_item_id) else {
        return Flow::Continue;
    };

    if is_two_block_item(place.held_item_id) {
        return place_door(framed, state, ctx, block_id, tx, ty, tz).await;
    }

    if is_bed_item(place.held_item_id) {
        return place_bed(framed, state, ctx, block_id, tx, ty, tz).await;
    }

    let block_meta = {
        let item_meta = state.inventory.slots[state.held_slot as usize]
            .as_ref()
            .map(|s| s.metadata as u8)
            .unwrap_or(0);

        let yaw = ctx
            .player_registry
            .get(&state.uuid)
            .await
            .map(|p| p.yaw)
            .unwrap_or(0.0);

        let cursor_y = place.cursor_y as f32 / 16.0; // 0-15 -> 0.0-1.0

        placement_metadata(block_id, item_meta, face, yaw, cursor_y)
    };

    if state.gamemode == GameMode::Survival {
        state
            .consume_held_one(framed, ctx.player_registry, ctx.item_registry, ctx.channels)
            .await;
    }

    ctx.world
        .blocks
        .set(tx, ty as u8, tz, Block::new(block_id, block_meta))
        .await;

    if block_id == blocks::BEACON {
        ctx.tile_entities.write().await.get_or_insert(
            (tx, ty, tz),
            TileEntity::Beacon {
                levels: 0,
                primary: 0,
                secondary: 0,
                payment: None,
                viewers: 0,
            },
        );
    }

    queue_fluid_update(tx, ty, tz, ctx.fluid_queue).await;
    ctx.channels
        .sound_tx
        .send((
            block_break_sound(block_id),
            tx as f64 + 0.5,
            ty as f64 + 0.5,
            tz as f64 + 0.5,
            1.0,
            63,
        ))
        .ok();
    Flow::Continue
}
