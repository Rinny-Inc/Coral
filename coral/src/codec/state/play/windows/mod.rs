use std::sync::Arc;

use coral_protocol::packets::play::{
    chat::builder::ChatBuilder,
    entity::TileEntity,
    inventory::{ClickWindow, OpenWindow, SetSlot, Slot, WindowItems, WindowProperty, WindowType},
};
use coral_server::{beacon, tile_entities::TileEntityStore};
use coral_types::{BlockActionEvent, ids::blocks};
use tokio::{
    net::TcpStream,
    sync::{RwLock, broadcast::Sender},
};
use tokio_util::codec::Framed;

use crate::codec::{
    Codec, PlayerState, send_packet, state::play::windows::tile_entity::TileEntityWindow,
};

pub mod anvil;
pub mod crafting;
pub mod enchanting;
pub mod slots;
pub mod tile_entity;

fn blank_tile_entity(block_id: u8) -> Option<TileEntity> {
    match block_id {
        blocks::CHEST | blocks::TRAPPED_CHEST => Some(TileEntity::Chest {
            items: vec![None; 27],
            viewers: 0,
        }),
        blocks::ENDER_CHEST => Some(TileEntity::EnderChest { viewers: 0 }),
        blocks::BEACON => Some(TileEntity::Beacon {
            levels: 0,
            primary: 0,
            secondary: 0,
            payment: None,
            viewers: 0,
        }),
        blocks::FURNACE | blocks::LIT_FURNACE => Some(TileEntity::Furnace {
            input: None,
            fuel: None,
            output: None,
            burn_ticks: 0,
            burn_ticks_total: 0,
            cook_ticks: 0,
            viewers: 0,
        }),
        blocks::BREWING_STAND => Some(TileEntity::Brewing {
            bottles: [None, None, None],
            ingredient: None,
            brew_ticks: 0,
            viewers: 0,
        }),
        _ => None,
    }
}

pub async fn open_tile_entity_window(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    pos: (i32, i32, i32),
    block_id: u8,
    tile_entities: &Arc<RwLock<TileEntityStore>>,
    block_action_tx: &Arc<Sender<BlockActionEvent>>,
    sound_tx: &Arc<Sender<crate::SoundEffect>>,
) -> bool {
    state.window_id_counter = state.window_id_counter.wrapping_add(1);
    if state.window_id_counter == 0 {
        state.window_id_counter = 1;
    }
    let window_id = state.window_id_counter;

    let Some(blank) = blank_tile_entity(block_id) else {
        return false;
    };

    state.open_window_block = block_id;
    let open_data = {
        let mut storage = tile_entities.write().await;
        let tile = storage.get_or_insert(pos, blank);

        if !tile.has_window() {
            return false;
        }
        tile.open(state).await
    };

    let Some(data) = open_data else { return false };

    let window_type = (data.window_type_ctor)(window_id, pos);

    send_packet(
        framed,
        OpenWindow {
            window_id,
            window_type: window_type.clone(),
            title: ChatBuilder::new(data.title),
            slot_count: data.slot_count,
        },
    )
    .await;

    let mut slots = data.container_slots;
    for internal in state.inventory.slots.iter().take(36).skip(9) {
        match internal {
            Some(s) => slots.push(Slot::from(s)),
            None => slots.push(Slot::EMPTY),
        }
    }
    for internal in state.inventory.slots.iter().take(9) {
        match internal {
            Some(s) => slots.push(Slot::from(s)),
            None => slots.push(Slot::EMPTY),
        }
    }

    send_packet(framed, WindowItems { window_id, slots }).await;
    state.open_window = Some(window_type);

    if let Some(TileEntity::Beacon {
        levels,
        primary,
        secondary,
        ..
    }) = tile_entities.read().await.get(&pos)
    {
        for (property, value) in [
            (beacon::PROPERTY_LEVELS, *levels as i16),
            (beacon::PROPERTY_PRIMARY, *primary as i16),
            (beacon::PROPERTY_SECONDARY, *secondary as i16),
        ] {
            send_packet(
                framed,
                WindowProperty {
                    window_id,
                    property,
                    value,
                },
            )
            .await;
        }
    }

    let viewers = match tile_entities.read().await.get(&pos) {
        Some(TileEntity::Chest { viewers, .. } | TileEntity::EnderChest { viewers }) => {
            Some(*viewers)
        }
        _ => None,
    };

    if let Some(viewers) = viewers {
        block_action_tx
            .send((pos.0, pos.1, pos.2, 1, viewers, block_id as i32))
            .ok();
        sound_tx
            .send((
                "random.chestopen",
                pos.0 as f64 + 0.5,
                pos.1 as f64 + 0.5,
                pos.2 as f64 + 0.5,
                0.5,
                63,
            ))
            .ok();
    }

    true
}

pub async fn handle_tile_entity_click(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    click: &ClickWindow,
    tile_entities: &Arc<RwLock<TileEntityStore>>,
) -> bool {
    let Some(open) = state.open_window.clone() else {
        return false;
    };
    if click.window_id != open.window_id() {
        return false;
    }

    let pos = match &open {
        WindowType::Chest { pos, .. }
        | WindowType::Furnace { pos, .. }
        | WindowType::Beacon { pos, .. }
        | WindowType::Brewing { pos, .. } => *pos,
        _ => return false,
    };

    let updated_slots = {
        let mut storage = tile_entities.write().await;
        let Some(tile) = storage.get_mut(&pos) else {
            return false;
        };
        tile.click(state, click).await
    };

    let Some(container_slots) = updated_slots else {
        return false;
    };

    // resend the full window
    let mut slots = container_slots;
    for internal in state.inventory.slots.iter().take(36).skip(9) {
        match internal {
            Some(s) => slots.push(Slot::from(s)),
            None => slots.push(Slot::EMPTY),
        }
    }
    for internal in state.inventory.slots.iter().take(9) {
        match internal {
            Some(s) => slots.push(Slot::from(s)),
            None => slots.push(Slot::EMPTY),
        }
    }
    send_packet(
        framed,
        WindowItems {
            window_id: open.window_id(),
            slots,
        },
    )
    .await;

    slots::send_cursor(framed, state.cursor_item.as_ref()).await;
    true
}

pub async fn close_tile_entity_window(
    state: &mut PlayerState,
    tile_entities: &Arc<RwLock<TileEntityStore>>,
    block_action_tx: &Arc<Sender<BlockActionEvent>>,
    sound_tx: &Arc<Sender<crate::SoundEffect>>,
) {
    let Some(open) = state.open_window.take() else {
        return;
    };

    let pos = match &open {
        WindowType::Chest { pos, .. }
        | WindowType::Furnace { pos, .. }
        | WindowType::Beacon { pos, .. } => *pos,
        _ => return,
    };

    let (viewers, lid) = {
        let mut storage = tile_entities.write().await;
        let Some(tile) = storage.get_mut(&pos) else {
            return;
        };
        let lid = match tile {
            TileEntity::EnderChest { .. } => Some(blocks::ENDER_CHEST),
            TileEntity::Chest { .. } => Some(blocks::CHEST),
            _ => None,
        };
        (tile.close().await, lid)
    };
    let Some(block_id) = lid else {
        return;
    };

    block_action_tx
        .send((pos.0, pos.1, pos.2, 1, viewers, block_id as i32))
        .ok();

    if viewers == 0 {
        sound_tx
            .send((
                "random.chestclosed",
                pos.0 as f64 + 0.5,
                pos.1 as f64 + 0.5,
                pos.2 as f64 + 0.5,
                0.5,
                63,
            ))
            .ok();
    }
}

pub async fn send_beacon_slot(framed: &mut Framed<TcpStream, Codec>, state: &PlayerState) {
    let Some(window_id) = state.open_window.as_ref().map(|w| w.window_id()) else {
        return;
    };
    send_packet(
        framed,
        SetSlot {
            window_id: window_id as i8,
            slot: 0,
            item_id: -1,
            count: 0,
            metadata: 0,
            nbt: None,
        },
    )
    .await;
}

#[cfg(test)]
mod blank_tile_entity_tests {
    use super::{TileEntity, blank_tile_entity};

    #[test]
    fn a_furnace_gets_a_furnace() {
        for id in [61, 62] {
            assert!(
                matches!(blank_tile_entity(id), Some(TileEntity::Furnace { .. })),
                "block {id} did not get a furnace"
            );
        }
    }

    #[test]
    fn a_chest_gets_a_chest_with_twenty_seven_slots() {
        for id in [54, 146] {
            match blank_tile_entity(id) {
                Some(TileEntity::Chest { items, viewers }) => {
                    assert_eq!(items.len(), 27, "block {id}");
                    assert_eq!(viewers, 0);
                }
                other => panic!("block {id} got {other:?}"),
            }
        }
    }

    #[test]
    fn a_new_furnace_is_cold_and_empty() {
        let Some(TileEntity::Furnace {
            input,
            fuel,
            output,
            burn_ticks,
            burn_ticks_total,
            cook_ticks,
            viewers,
        }) = blank_tile_entity(61)
        else {
            panic!("not a furnace");
        };
        assert!(input.is_none() && fuel.is_none() && output.is_none());
        assert_eq!((burn_ticks, burn_ticks_total, cook_ticks), (0, 0, 0));
        assert_eq!(viewers, 0);
    }

    #[test]
    fn an_ender_chest_gets_a_block_that_holds_nothing() {
        match blank_tile_entity(130) {
            Some(TileEntity::EnderChest { viewers }) => assert_eq!(viewers, 0),
            other => panic!("ender chest got {other:?}"),
        }
    }

    #[test]
    fn a_block_with_no_window_gets_nothing() {
        for id in [0, 1, 2, 3, 63, 68, 26, 255] {
            assert!(
                blank_tile_entity(id).is_none(),
                "block {id} was given a tile entity"
            );
        }
    }

    #[test]
    fn everything_it_makes_actually_has_a_window() {
        use crate::codec::state::play::windows::tile_entity::TileEntityWindow;
        for id in 0..=255u8 {
            if let Some(tile) = blank_tile_entity(id) {
                assert!(tile.has_window(), "block {id} made a windowless tile");
            }
        }
    }
}
