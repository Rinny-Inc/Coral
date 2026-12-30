use std::sync::Arc;

use coral::Channels;
use coral_protocol::packets::play::{
    block::PlayerBlockPlacement,
    entity::{TileEntity, block_entity_action},
    inventory::{Inventory, SetSlot},
};
use coral_server::{
    decorations::{
        INSTRUMENTS, RECORD_EFFECT, instrument_below, is_record, next_note, note_pitch_byte,
        potted_plant,
    },
    tile_entities::TileEntityStore,
};
use coral_types::{
    GameMode,
    ids::{blocks, particles},
};
use coral_world::{blocks::Block, world::World};
use tokio::{net::TcpStream, sync::RwLock};
use tokio_util::codec::Framed;

use crate::codec::{Codec, send_packet, state::PlayerState};

/// Show the player what a slot holds now
async fn resend_slot(framed: &mut Framed<TcpStream, Codec>, state: &PlayerState, internal: usize) {
    let packet_slot = Inventory::internal_to_packet(internal);
    let item = state.inventory.slots.get(internal).and_then(|s| s.as_ref());
    send_packet(
        framed,
        SetSlot {
            window_id: 0,
            slot: packet_slot,
            item_id: item.map(|s| s.item_id).unwrap_or(-1),
            count: item.map(|s| s.count).unwrap_or(0),
            metadata: item.map(|s| s.metadata).unwrap_or(0),
            nbt: item.and_then(|s| s.nbt.clone()),
        },
    )
    .await;
}

async fn spend_held(framed: &mut Framed<TcpStream, Codec>, state: &mut PlayerState) {
    if state.gamemode == GameMode::Creative {
        return;
    }
    let held = state.held_slot as usize;
    if let Some(slot) = state.inventory.slots[held].as_mut() {
        slot.count -= 1;
        if slot.count == 0 {
            state.inventory.slots[held] = None;
        }
    }
    resend_slot(framed, state, held).await;
}

/// Puts a plant in an empty pot or takes out the one standing in it
pub async fn use_flower_pot(
    framed: &mut Framed<TcpStream, Codec>,
    place: &PlayerBlockPlacement,
    state: &mut PlayerState,
    tile_entities: &Arc<RwLock<TileEntityStore>>,
    channels: &Channels,
) -> bool {
    let pos = (place.x, place.y as i32, place.z);
    let held = state.inventory.slots[state.held_slot as usize].clone();

    let (standing, shown) = {
        let mut store = tile_entities.write().await;
        let tile = store.get_or_insert(
            pos,
            TileEntity::FlowerPot {
                item_id: 0,
                metadata: 0,
            },
        );
        let TileEntity::FlowerPot { item_id, metadata } = tile else {
            return false;
        };

        let taken = if *item_id > 0 {
            let taken = (*item_id, *metadata);
            *item_id = 0;
            *metadata = 0;
            Some(taken)
        } else {
            let Some(stack) = held else {
                return false;
            };
            let Some((planted, data)) = potted_plant(stack.item_id, stack.metadata) else {
                return false;
            };
            *item_id = planted;
            *metadata = data;
            None
        };
        (taken, tile.clone())
    };
    channels
        .block_entity_tx
        .send((
            place.x,
            place.y as i32,
            place.z,
            block_entity_action::FLOWER_POT,
            shown,
        ))
        .ok();

    match standing {
        Some((item_id, metadata)) => {
            let outcome = state.inventory.add_stack(item_id, 1, metadata, None);
            for (_, internal) in &outcome.touched {
                resend_slot(framed, state, *internal).await;
            }
        }
        None => spend_held(framed, state).await,
    }
    true
}

/// Tunes a note block a semitone higher and sounds it
pub async fn use_note_block(
    place: &PlayerBlockPlacement,
    world: &Arc<World>,
    tile_entities: &Arc<RwLock<TileEntityStore>>,
    channels: &Channels,
) -> bool {
    let pos = (place.x, place.y as i32, place.z);

    let note = {
        let mut store = tile_entities.write().await;
        let tile = store.get_or_insert(pos, TileEntity::NoteBlock { note: 0 });
        let TileEntity::NoteBlock { note } = tile else {
            return false;
        };
        *note = next_note(*note);
        *note
    };

    play_note(place.x, place.y as i32, place.z, note, world, channels).await;
    true
}

/// Soundsa note block as it stands
pub async fn play_note(x: i32, y: i32, z: i32, note: u8, world: &Arc<World>, channels: &Channels) {
    let below = if y > 0 {
        world.get(x, (y - 1) as u8, z).await.id
    } else {
        blocks::AIR
    };
    let instrument = instrument_below(below);
    channels
        .block_action_tx
        .send((x, y, z, instrument, note, blocks::NOTEBLOCK as i32))
        .ok();
    channels
        .sound_tx
        .send((
            INSTRUMENTS[instrument as usize],
            x as f64 + 0.5,
            y as f64 + 0.5,
            z as f64 + 0.5,
            3.0,
            note_pitch_byte(note),
        ))
        .ok();
    // The note that floats above cloured by the pitch
    channels
        .particle_tx
        .send((
            0,
            particles::NOTE,
            x as f32 + 0.5,
            y as f32 + 1.2,
            z as f32 + 0.5,
            note as f32 / 24.0,
            0.0,
            0.0,
            1.0,
            0,
            [0, 0],
        ))
        .ok();
}

/// Puts a record on or ejects the one that is playing
pub async fn use_jukebox(
    framed: &mut Framed<TcpStream, Codec>,
    place: &PlayerBlockPlacement,
    state: &mut PlayerState,
    world: &Arc<World>,
    tile_entities: &Arc<RwLock<TileEntityStore>>,
    channels: &Channels,
) -> bool {
    let pos = (place.x, place.y as i32, place.z);
    let held = state.inventory.slots[state.held_slot as usize].clone();

    let ejected = {
        let mut store = tile_entities.write().await;
        let tile = store.get_or_insert(pos, TileEntity::Jukebox { record_id: 0 });
        let TileEntity::Jukebox { record_id } = tile else {
            return false;
        };
        if *record_id > 0 {
            let out = *record_id;
            *record_id = 0;
            Some(out)
        } else {
            let Some(stack) = held.filter(|s| is_record(s.item_id)) else {
                return false;
            };
            *record_id = stack.item_id;
            None
        }
    };
    match ejected {
        Some(record) => {
            // A record of zero is what stops the music on every client in earshot
            channels
                .world_effect_tx
                .send((RECORD_EFFECT, place.x, place.y, place.z, 0))
                .ok();
            world
                .set(place.x, place.y, place.z, Block::new(blocks::JUKEBOX, 0))
                .await;
            let outcome = state.inventory.add_stack(record, 1, 0, None);
            for (_, internal) in &outcome.touched {
                resend_slot(framed, state, *internal).await;
            }
        }
        None => {
            let record = state.inventory.slots[state.held_slot as usize]
                .as_ref()
                .map(|s| s.item_id)
                .unwrap_or(0);
            channels
                .world_effect_tx
                .send((RECORD_EFFECT, place.x, place.y, place.z, record as i32))
                .ok();
            // A jukebox with something in it reads as metadata 1
            world
                .set(place.x, place.y, place.z, Block::new(blocks::JUKEBOX, 1))
                .await;
            spend_held(framed, state).await;
        }
    }
    true
}
