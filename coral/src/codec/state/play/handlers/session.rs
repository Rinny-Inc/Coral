use std::sync::Arc;

use coral_protocol::packets::play::{
    ClientSettings, PlayerAbilities, PluginMessage, ResourcePackResult, ResourcePackStatus,
    block::HeldItemChange,
    chat::builder::ChatBuilder,
    entity::{MetadataValue, TileEntity, UpdateSign},
    inventory::{Inventory, WindowType},
    keepalive::KeepAlive,
};
use coral_server::{beacon, effects::EffectKind, items::ItemRegistry};
use coral_types::ids::EMPTY_SLOT;
use tokio::net::TcpStream;
use tokio_util::codec::Framed;

use crate::codec::{
    Codec, PlayerState, kick, send_packet,
    state::play::{
        drop_item_in_world,
        handlers::{Flow, PlayCtx},
        open_slots,
        windows::{anvil, close_tile_entity_window, send_beacon_slot},
    },
};

pub(in crate::codec::state::play) async fn keep_alive(
    ka: KeepAlive,
    state: &mut PlayerState,
    ctx: &PlayCtx<'_>,
) -> Flow {
    if let Some((sent_id, sent_time)) = state.last_sent_keep_alive
        && ka.id == sent_id
    {
        state.last_sent_keep_alive = None;
        let previous = state.latency_ms.0;
        let measured = sent_time.elapsed().as_millis() as i32;
        state.latency_ms = (measured, previous);
        ctx.player_registry
            .update_latency(&state.uuid, measured)
            .await;
        if ping_to_bar(measured) == ping_to_bar(previous) {
            return Flow::Continue;
        }
        ctx.channels.ping_tx.send((state.uuid, measured)).ok();
    }
    Flow::Continue
}

// ;) nPaper
fn ping_to_bar(ping: i32) -> u8 {
    if ping <= 0 {
        return 5;
    }
    if ping < 150 {
        return 0;
    }
    if ping < 300 {
        return 1;
    }
    if ping < 600 {
        return 2;
    }
    if ping < 1000 {
        return 3;
    }
    4
}

pub(in crate::codec::state::play) async fn held_item_change(
    held: HeldItemChange,
    state: &mut PlayerState,
    ctx: &PlayCtx<'_>,
) -> Flow {
    let slot = held.slot.clamp(0, 8) as u8;
    state.held_slot = slot;

    let internal_idx = Inventory::packet_to_internal(36 + slot as i16).unwrap_or(slot as usize);

    state.held_item = ctx.item_registry.resolve(
        state.inventory.slots[internal_idx]
            .as_ref()
            .map(|s| s.item_id)
            .unwrap_or(EMPTY_SLOT),
    );

    ctx.player_registry
        .update_held_slot(&state.uuid, slot)
        .await;
    ctx.player_registry
        .update_held_item(&state.uuid, state.held_item.id())
        .await;

    state.send_held_equip(&ctx.channels.equip_tx);

    state.eating = None;
    state.bow_charging = None;
    state
        .try_retract_fishing_hook(ctx.projectiles, &ctx.channels.despawn_tx)
        .await;
    Flow::Continue
}

pub(in crate::codec::state::play) async fn close_window(
    state: &mut PlayerState,
    ctx: &PlayCtx<'_>,
) -> Flow {
    if let Some(cursor) = state.cursor_item.take()
        && let Some(dropped) = state.inventory.insert_itemstack(cursor)
    {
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
    }
    for stack in open_slots::reclaim_open_slots(state) {
        drop_item_in_world(
            stack,
            state.entity_id,
            ctx.player_registry,
            ctx.channels,
            ctx.item_spawn_times,
            ctx.entity_tracker,
            ctx.item_positions,
            ctx.config.tracking.item,
        )
        .await;
    }
    close_tile_entity_window(
        state,
        ctx.tile_entities,
        &ctx.channels.block_action_tx,
        &ctx.channels.sound_tx,
    )
    .await;
    Flow::Continue
}

pub(in crate::codec::state::play) async fn resource_pack_status(
    status: ResourcePackStatus,
    framed: &mut Framed<TcpStream, Codec>,
    ctx: &PlayCtx<'_>,
) -> Flow {
    match status.result {
        ResourcePackResult::Loaded | ResourcePackResult::Accepted => {}
        ResourcePackResult::Decline => {
            if !ctx.config.resource_pack.forced {
                return Flow::Continue;
            }
            kick(framed, "You must accept the ressource pack to play!").await;
            return Flow::Disconnect;
        }
        ResourcePackResult::Failed => {
            if !ctx.config.resource_pack.forced {
                return Flow::Continue;
            }
            kick(framed, "Resource pack download failed!").await;
            return Flow::Disconnect;
        }
    }
    Flow::Continue
}

pub(in crate::codec::state::play) fn player_abilities(
    abilities: PlayerAbilities,
    state: &mut PlayerState,
) -> Flow {
    let is_flying = (abilities.flags & 0x02) != 0;
    state.is_flying = is_flying;
    Flow::Continue
}

pub(in crate::codec::state::play) async fn update_sign(
    sign: UpdateSign,
    state: &mut PlayerState,
    ctx: &PlayCtx<'_>,
) -> Flow {
    let pos = (sign.x, sign.y, sign.z);

    if state.editing_sign != Some(pos) {
        return Flow::Continue;
    }
    state.editing_sign = None;

    let sanitize = |s: &str| -> String {
        ChatBuilder::plain_text(s)
            .chars()
            .filter(|c| *c != '\u{00a7}')
            .take(16)
            .collect()
    };

    let lines = [
        sanitize(&sign.lines[0]),
        sanitize(&sign.lines[1]),
        sanitize(&sign.lines[2]),
        sanitize(&sign.lines[3]),
    ];

    let json_lines = [
        ChatBuilder::plain_json(&lines[0]),
        ChatBuilder::plain_json(&lines[1]),
        ChatBuilder::plain_json(&lines[2]),
        ChatBuilder::plain_json(&lines[3]),
    ];

    ctx.tile_entities
        .write()
        .await
        .insert(pos, TileEntity::Sign { lines });
    ctx.channels
        .sign_update_tx
        .send((sign.x, sign.y, sign.z, json_lines))
        .ok();
    Flow::Continue
}

pub(in crate::codec::state::play) async fn client_settings(
    settings: ClientSettings,
    state: &mut PlayerState,
    ctx: &PlayCtx<'_>,
) -> Flow {
    state.skin_parts = settings.skin_parts;
    ctx.player_registry
        .update_skin_parts(&state.uuid, settings.skin_parts)
        .await;
    state
        .watcher
        .set(10, MetadataValue::Byte(settings.skin_parts));
    Flow::Continue
}

pub(in crate::codec::state::play) async fn plugin_message(
    plugin: PluginMessage,
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    item_registry: &Arc<ItemRegistry>,
    ctx: &PlayCtx<'_>,
) -> Flow {
    if plugin.channel == "MC|Brand" {
        if let Ok(brand) = String::from_utf8(plugin.data) {
            let brand = brand.trim_matches('\0').to_string();
            state.client_brand = Some(brand);
        }
        send_packet(framed, PluginMessage::brand("Coral")).await;
        return Flow::Continue;
    }
    if plugin.channel == "MC|ItemName" {
        // FIXME: it leaves a weird char at the start of the item name
        let name = String::from_utf8_lossy(&plugin.data)
            .trim_matches('\0')
            .to_string();
        anvil::set_name(framed, state, item_registry, &name).await;
        return Flow::Continue;
    }
    if plugin.channel == "MC|Beacon" {
        set_beacon_effects(&plugin.data, framed, state, ctx).await;
    }
    Flow::Continue
}

async fn set_beacon_effects(
    data: &[u8],
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    ctx: &PlayCtx<'_>,
) {
    if data.len() < 8 {
        return;
    }
    let chosen_primary = i32::from_be_bytes([data[0], data[1], data[2], data[3]]);
    let chosen_secondary = i32::from_be_bytes([data[4], data[5], data[6], data[7]]);

    let Some(WindowType::Beacon { pos, .. }) = state.open_window else {
        return;
    };

    let (primary, secondary) = (
        EffectKind::from_id(chosen_primary as u8),
        EffectKind::from_id(chosen_secondary as u8),
    );
    let Some(primary) = primary else {
        return;
    };
    let mut store = ctx.tile_entities.write().await;
    let Some(TileEntity::Beacon {
        levels,
        primary: stored_primary,
        secondary: stored_secondary,
        payment,
        ..
    }) = store.get_mut(&pos)
    else {
        return;
    };

    if !beacon::allows_primary(*levels, primary) {
        return;
    }
    let secondary = secondary.filter(|s| beacon::allows_secondary(*levels, primary, *s));
    if payment.is_none() {
        return;
    }
    *payment = None;
    *stored_primary = primary.id();
    *stored_secondary = secondary.map(|s| s.id()).unwrap_or(0);
    drop(store);

    send_beacon_slot(framed, state).await;
}
