use coral_protocol::packets::play::inventory::{ClickWindow, Inventory, ItemStack, SetSlot, Slot};
use tokio::net::TcpStream;
use tokio_util::codec::Framed;

use crate::codec::{Codec, send_packet};

pub const PLAYER_PREFIX: i16 = 9;
pub const MAIN_ROWS: i16 = 27;
pub const HOTBAR: i16 = 9;

pub const CURSOR_WINDOW: i8 = -1;
pub const CURSOR_SLOT: i16 = -1;

pub fn player_slot(container_slots: i16, slot: i16) -> Option<i16> {
    let last = container_slots + MAIN_ROWS + HOTBAR - 1;
    (container_slots..=last)
        .contains(&slot)
        .then(|| slot + PLAYER_PREFIX - container_slots)
}

pub fn inventory_index(container_slots: i16, slot: i16) -> Option<usize> {
    Inventory::packet_to_internal(player_slot(container_slots, slot)?)
}

pub fn is_container_slot(container_slots: i16, slot: i16) -> bool {
    (0..container_slots).contains(&slot)
}

pub fn remap_inventory_click(container_slots: i16, click: ClickWindow) -> ClickWindow {
    match player_slot(container_slots, click.slot) {
        Some(slot) => ClickWindow { slot, ..click },
        None => click,
    }
}

pub async fn send_slot(
    framed: &mut Framed<TcpStream, Codec>,
    window_id: u8,
    slot: i16,
    item: Option<ItemStack>,
) {
    send_slot_ref(framed, window_id as i8, slot, item.as_ref()).await;
}

pub async fn send_slot_ref(
    framed: &mut Framed<TcpStream, Codec>,
    window_id: i8,
    slot: i16,
    item: Option<&ItemStack>,
) {
    let Slot {
        item_id,
        count,
        metadata,
        nbt,
    } = Slot::from(item);
    send_packet(
        framed,
        SetSlot {
            window_id,
            slot,
            item_id,
            count,
            metadata,
            nbt,
        },
    )
    .await;
}

pub async fn send_cursor(framed: &mut Framed<TcpStream, Codec>, item: Option<&ItemStack>) {
    send_slot_ref(framed, CURSOR_WINDOW, CURSOR_SLOT, item).await;
}

pub fn inventory_slots(inventory: &Inventory, container_slots: i16) -> Vec<Slot> {
    let last = container_slots + MAIN_ROWS + HOTBAR;
    (container_slots..last)
        .map(|slot| {
            inventory_index(container_slots, slot)
                .and_then(|internal| inventory.slots.get(internal))
                .and_then(|held| held.as_ref())
                .map(Slot::from)
                .unwrap_or(Slot::EMPTY)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOWS: &[(&str, i16)] = &[
        ("enchanting table", 2),
        ("anvil", 3),
        ("furnace", 3),
        ("brewing stand", 4),
        ("bench", 10),
        ("chest", 27),
    ];

    #[test]
    fn every_window_starts_its_bag_at_the_same_inventory_slot() {
        for (name, container) in WINDOWS {
            assert_eq!(
                player_slot(*container, *container),
                Some(PLAYER_PREFIX),
                "{name}: the first bag slot is window 0's first bag slot"
            );
        }
    }

    #[test]
    fn every_window_covers_the_whole_bag_exactly_once() {
        for (name, container) in WINDOWS {
            let mut seen = std::collections::HashSet::new();
            for slot in *container..(*container + 36) {
                let index = inventory_index(*container, slot)
                    .unwrap_or_else(|| panic!("{name}: slot {slot} maps nowhere"));
                assert!(
                    index < 36,
                    "{name}: slot {slot} reached {index}, past the bag"
                );
                assert!(
                    seen.insert(index),
                    "{name}: slot {slot} collided on {index}"
                );
            }
            assert_eq!(seen.len(), 36, "{name}");
        }
    }

    #[test]
    fn the_hotbar_lands_on_the_first_nine_inventory_slots() {
        for (name, container) in WINDOWS {
            let first_hotbar = *container + MAIN_ROWS;
            assert_eq!(inventory_index(*container, first_hotbar), Some(0), "{name}");
            assert_eq!(
                inventory_index(*container, first_hotbar + 8),
                Some(8),
                "{name}"
            );
        }
    }

    #[test]
    fn a_windows_own_slots_are_not_bag_slots() {
        for (name, container) in WINDOWS {
            for slot in 0..*container {
                assert_eq!(player_slot(*container, slot), None, "{name}: slot {slot}");
                assert!(is_container_slot(*container, slot), "{name}: slot {slot}");
            }
            assert!(!is_container_slot(*container, *container));
        }
    }

    #[test]
    fn nothing_outside_the_window_maps_into_the_bag() {
        for (name, container) in WINDOWS {
            let past = *container + 36;
            assert_eq!(player_slot(*container, past), None, "{name}: past the end");
            assert_eq!(
                player_slot(*container, -999),
                None,
                "{name}: dropped outside"
            );
            assert_eq!(player_slot(*container, -1), None, "{name}: the cursor");
        }
    }

    #[test]
    fn the_offsets_match_what_was_written_out_by_hand() {
        assert_eq!(player_slot(2, 2), Some(9));
        assert_eq!(player_slot(2, 37), Some(44));
        assert_eq!(player_slot(3, 3), Some(9));
        assert_eq!(player_slot(3, 38), Some(44));
        assert_eq!(player_slot(27, 27), Some(9));
        assert_eq!(player_slot(27, 62), Some(44));
    }

    #[test]
    fn the_bag_is_sent_as_thirty_six_slots() {
        let inventory = Inventory::default();
        for (name, container) in WINDOWS {
            assert_eq!(inventory_slots(&inventory, *container).len(), 36, "{name}");
        }
    }
}
