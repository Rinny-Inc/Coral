use std::sync::Arc;

use coral_protocol::packets::play::{
    chat::builder::ChatBuilder,
    game::SetExperience,
    inventory::{
        ClickWindow, ItemStack, OpenWindow, SetSlot, Slot, WindowItems, WindowProperty, WindowType,
    },
};
use coral_server::{
    anvil::{Repair, repair_output},
    experience,
    items::ItemRegistry,
};
use coral_types::GameMode;
use tokio::net::TcpStream;
use tokio_util::codec::Framed;

use super::slots;
use crate::codec::{
    Codec, send_packet,
    state::{PlayerState, play::open_slots::OpenSlots},
};

pub const SLOT_LEFT: i16 = 0;
pub const SLOT_RIGHT: i16 = 1;
pub const SLOT_OUTPUT: i16 = 2;
pub const SLOT_COUNT: u8 = 3;

/// What is on the anvil and what it would make
#[derive(Default, Clone)]
pub struct Anvil {
    pub left: Option<ItemStack>,
    pub right: Option<ItemStack>,
    /// The name typed into the GUI which arrives separately on the `MC|ItemName` channel rather than as a click
    pub name: Option<String>,
}

pub fn remap_inventory_click(state: &PlayerState, click: ClickWindow) -> ClickWindow {
    let Some(WindowType::Anvil { window_id }) = state.open_window else {
        return click;
    };
    if click.window_id != window_id {
        return click;
    }
    slots::remap_inventory_click(SLOT_COUNT as i16, click)
}

fn outcome(state: &PlayerState, items: &Arc<ItemRegistry>, creative: bool) -> Option<Repair> {
    let anvil = state.open_slots.anvil()?;
    let left = anvil.left.as_ref()?;
    let registry = items.clone();
    repair_output(
        left,
        anvil.right.as_ref(),
        anvil.name.as_deref(),
        creative,
        &move |id| registry.max_durability(id),
    )
}

pub async fn open_anvil_window(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    items: &Arc<ItemRegistry>,
) -> bool {
    state.window_id_counter = state.window_id_counter.wrapping_add(1);
    if state.window_id_counter == 0 {
        state.window_id_counter = 1;
    }
    let window_id = state.window_id_counter;

    send_packet(
        framed,
        OpenWindow {
            window_id,
            window_type: WindowType::Anvil { window_id },
            title: ChatBuilder::new("Repair & Name"),
            slot_count: SLOT_COUNT,
        },
    )
    .await;

    state.open_window = Some(WindowType::Anvil { window_id });
    state.open_slots = OpenSlots::Anvil(Anvil::default());
    refresh(framed, state, items).await;
    true
}

pub async fn refresh(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    items: &Arc<ItemRegistry>,
) {
    let Some(WindowType::Anvil { window_id }) = state.open_window else {
        return;
    };
    let creative = state.gamemode == GameMode::Creative;
    let repair = outcome(state, items, creative);

    slots::send_slot(
        framed,
        window_id,
        SLOT_OUTPUT,
        repair.as_ref().map(|r| r.result.clone()),
    )
    .await;
    send_packet(
        framed,
        WindowProperty {
            window_id,
            property: 0,
            value: repair.as_ref().map(|r| r.cost).unwrap_or(0) as i16,
        },
    )
    .await;
}

pub async fn set_name(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    items: &Arc<ItemRegistry>,
    name: &str,
) {
    let Some(anvil) = state.open_slots.anvil_mut() else {
        return;
    };
    anvil.name = (!name.is_empty()).then(|| name.to_string());
    refresh(framed, state, items).await;
}

pub async fn handle_click(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    items: &Arc<ItemRegistry>,
    click: &ClickWindow,
) -> bool {
    let Some(WindowType::Anvil { window_id }) = state.open_window else {
        return false;
    };
    if click.window_id != window_id {
        return false;
    }
    match click.slot {
        SLOT_LEFT | SLOT_RIGHT => {
            let held = state.cursor_item.clone();
            let Some(anvil) = state.open_slots.anvil_mut() else {
                return false;
            };
            let on_anvil = if click.slot == SLOT_LEFT {
                anvil.left.take()
            } else {
                anvil.right.take()
            };
            let (placed, cursor) = match (held, on_anvil) {
                (Some(held), there) => (Some(held), there),
                (None, there) => (None, there),
            };
            if click.slot == SLOT_LEFT {
                anvil.left = placed.clone();
            } else {
                anvil.right = placed.clone();
            };
            state.cursor_item = cursor;

            slots::send_slot(framed, window_id, click.slot, placed).await;
            refresh(framed, state, items).await;
            true
        }
        SLOT_OUTPUT => {
            take_output(framed, state, items).await;
            true
        }
        _ => false,
    }
}

async fn take_output(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    items: &Arc<ItemRegistry>,
) {
    let Some(WindowType::Anvil { window_id }) = state.open_window else {
        return;
    };
    let creative = state.gamemode == GameMode::Creative;
    let Some(repair) = outcome(state, items, creative) else {
        return;
    };
    if state.cursor_item.is_some() {
        return;
    }
    if !creative && state.xp_level < repair.cost {
        return;
    }

    let material_cost = repair.material_cost;
    if let Some(anvil) = state.open_slots.anvil_mut() {
        anvil.left = None;

        match anvil.right.as_mut() {
            Some(right) if material_cost > 0 && right.count > material_cost => {
                right.count -= material_cost;
            }
            _ => anvil.right = None,
        }
        anvil.name = None;
    }
    if !creative {
        let (total, level, progress) = experience::spend_levels(state.xp_total, repair.cost);
        state.xp_total = total;
        state.xp_level = level;
        state.xp_progress = progress;
        send_packet(
            framed,
            SetExperience {
                experience_bar: progress,
                level,
                total_experience: total,
            },
        )
        .await;
    }
    state.cursor_item = Some(repair.result);

    slots::send_slot(framed, window_id, SLOT_LEFT, None).await;
    let right = state.open_slots.anvil().and_then(|a| a.right.clone());
    slots::send_slot(framed, window_id, SLOT_RIGHT, right).await;
    slots::send_slot(framed, window_id, SLOT_OUTPUT, None).await;
    send_cursor(framed, state).await;
    refresh(framed, state, items).await;
}

pub async fn send_cursor(framed: &mut Framed<TcpStream, Codec>, state: &PlayerState) {
    let item = state.cursor_item.clone();
    let (item_id, count, metadata, nbt) = item
        .map(|s| (s.item_id, s.count, s.metadata, s.nbt))
        .unwrap_or((-1, 0, 0, None));
    send_packet(
        framed,
        SetSlot {
            window_id: -1,
            slot: -1,
            item_id,
            count,
            metadata,
            nbt,
        },
    )
    .await;
}

pub async fn send_window_items(framed: &mut Framed<TcpStream, Codec>, state: &PlayerState) {
    let Some(WindowType::Anvil { window_id }) = state.open_window else {
        return;
    };
    let anvil = state.open_slots.anvil();

    let mut slots = vec![
        anvil
            .and_then(|a| a.left.as_ref())
            .map(Slot::from)
            .unwrap_or(Slot::EMPTY),
        anvil
            .and_then(|a| a.right.as_ref())
            .map(Slot::from)
            .unwrap_or(Slot::EMPTY),
        Slot::EMPTY,
    ];
    slots.extend(slots::inventory_slots(&state.inventory, SLOT_COUNT as i16));

    send_packet(framed, WindowItems { window_id, slots }).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lower_half_maps_onto_window_zero_six_slots_later() {
        assert_eq!(
            slots::player_slot(SLOT_COUNT as i16, 3),
            Some(9),
            "first main-row slot"
        );
        assert_eq!(
            slots::player_slot(SLOT_COUNT as i16, 29),
            Some(35),
            "last main-row slot"
        );
        assert_eq!(
            slots::player_slot(SLOT_COUNT as i16, 30),
            Some(36),
            "first hotbar slot"
        );
        assert_eq!(
            slots::player_slot(SLOT_COUNT as i16, 38),
            Some(44),
            "last hotbar slot"
        );
    }

    #[test]
    fn the_anvils_own_slots_are_not_inventory_slots() {
        assert_eq!(slots::player_slot(SLOT_COUNT as i16, SLOT_LEFT), None);
        assert_eq!(slots::player_slot(SLOT_COUNT as i16, SLOT_RIGHT), None);
        assert_eq!(slots::player_slot(SLOT_COUNT as i16, SLOT_OUTPUT), None);
        assert_eq!(
            slots::player_slot(SLOT_COUNT as i16, 39),
            None,
            "past the window"
        );
    }
}
