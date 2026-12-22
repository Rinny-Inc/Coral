use coral_protocol::packets::play::inventory::ItemStack;
use coral_server::crafting::CraftingGrid;

use crate::codec::state::{
    PlayerState,
    play::windows::{anvil::Anvil, enchanting::EnchantingTable},
};

/// The slots the open window own
pub enum OpenSlots {
    Crafting(CraftingGrid),
    Enchanting(EnchantingTable),
    Anvil(Anvil),
}
impl Default for OpenSlots {
    fn default() -> Self {
        OpenSlots::Crafting(CraftingGrid::player())
    }
}
impl OpenSlots {
    pub fn take_stacks(&mut self) -> Vec<ItemStack> {
        let taken = match self {
            OpenSlots::Crafting(grid) => grid.drain_cells(),
            OpenSlots::Enchanting(table) => [table.item.take(), table.lapis.take()]
                .into_iter()
                .flatten()
                .collect(),
            OpenSlots::Anvil(anvil) => [anvil.left.take(), anvil.right.take()]
                .into_iter()
                .flatten()
                .collect(),
        };
        *self = OpenSlots::default();
        taken
    }

    pub fn crafting(&self) -> Option<&CraftingGrid> {
        match self {
            OpenSlots::Crafting(grid) => Some(grid),
            _ => None,
        }
    }
    pub fn crafting_mut(&mut self) -> Option<&mut CraftingGrid> {
        match self {
            OpenSlots::Crafting(grid) => Some(grid),
            _ => None,
        }
    }

    pub fn enchanting(&self) -> Option<&EnchantingTable> {
        match self {
            OpenSlots::Enchanting(table) => Some(table),
            _ => None,
        }
    }
    pub fn enchanting_mut(&mut self) -> Option<&mut EnchantingTable> {
        match self {
            OpenSlots::Enchanting(table) => Some(table),
            _ => None,
        }
    }

    pub fn anvil(&self) -> Option<&Anvil> {
        match self {
            OpenSlots::Anvil(anvil) => Some(anvil),
            _ => None,
        }
    }
    pub fn anvil_mut(&mut self) -> Option<&mut Anvil> {
        match self {
            OpenSlots::Anvil(anvil) => Some(anvil),
            _ => None,
        }
    }
}

pub fn reclaim_open_slots(state: &mut PlayerState) -> Vec<ItemStack> {
    let held = state.open_slots.take_stacks();

    held.into_iter()
        .filter_map(|stack| state.inventory.insert_itemstack(stack))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state() -> PlayerState {
        PlayerState::new(
            uuid::Uuid::nil(),
            "tester".to_string(),
            &coral_server::items::ItemRegistry::new(),
        )
    }

    fn stack(item_id: i16, count: u8) -> ItemStack {
        ItemStack {
            item_id,
            count,
            metadata: 0,
            nbt: None,
            durability: 0,
        }
    }

    #[test]
    fn a_fresh_player_holds_their_own_two_by_two() {
        let slots = OpenSlots::default();
        assert_eq!(slots.crafting().expect("a grid").len(), 4);
        assert!(slots.enchanting().is_none());
    }

    #[test]
    fn a_bench_hands_back_every_cell_and_shrinks_again() {
        let mut slots = OpenSlots::Crafting(CraftingGrid::bench());
        let grid = slots.crafting_mut().expect("a grid");
        grid.set(0, Some(stack(1, 1)));
        grid.set(4, Some(stack(2, 3)));
        grid.set(8, Some(stack(3, 1)));

        let taken = slots.take_stacks();

        assert_eq!(taken.len(), 3, "every filled cell comes back");
        assert_eq!(
            slots.crafting().expect("a grid").len(),
            4,
            "a bench's 3x3 must not outlive its window"
        );
    }

    #[test]
    fn a_table_hands_back_both_of_its_slots_and_is_gone() {
        let mut slots = OpenSlots::Enchanting(EnchantingTable {
            item: Some(stack(276, 1)),
            lapis: Some(stack(351, 3)),
            ..Default::default()
        });

        let taken = slots.take_stacks();

        assert_eq!(taken.len(), 2);
        assert!(
            slots.enchanting().is_none(),
            "closing a table leaves the player's own grid, not an emptied table"
        );
        assert!(slots.crafting().is_some());
    }

    #[test]
    fn only_the_open_window_is_reachable() {
        let table = OpenSlots::Enchanting(EnchantingTable::default());
        assert!(table.crafting().is_none());
        assert!(table.enchanting().is_some());

        let grid = OpenSlots::Crafting(CraftingGrid::bench());
        assert!(grid.enchanting().is_none());
        assert!(grid.crafting().is_some());
    }

    #[test]
    fn contents_go_back_to_the_inventory_before_anything_is_dropped() {
        let mut state = test_state();
        state.open_slots = OpenSlots::Enchanting(EnchantingTable {
            item: Some(stack(276, 1)),
            lapis: Some(stack(351, 3)),
            ..Default::default()
        });

        let overflow = reclaim_open_slots(&mut state);

        assert!(
            overflow.is_empty(),
            "an empty inventory has room for all of it, so nothing is dropped"
        );
        let held: Vec<i16> = state
            .inventory
            .slots
            .iter()
            .flatten()
            .map(|s| s.item_id)
            .collect();
        for expected in [276, 351] {
            assert!(
                held.contains(&expected),
                "{expected} should be in the inventory"
            );
        }
        assert!(state.open_slots.enchanting().is_none());
    }

    #[test]
    fn only_what_cannot_fit_is_handed_back() {
        let mut state = test_state();
        for slot in 0..36 {
            state.inventory.slots[slot] = Some(stack(99, 64));
        }
        state.open_slots = OpenSlots::Enchanting(EnchantingTable {
            item: Some(stack(276, 1)),
            ..Default::default()
        });

        let overflow = reclaim_open_slots(&mut state);

        assert_eq!(overflow.len(), 1, "a full inventory has to drop it");
        assert_eq!(overflow[0].item_id, 276);
    }

    #[test]
    fn closing_with_nothing_held_produces_nothing() {
        let mut state = test_state();
        assert!(reclaim_open_slots(&mut state).is_empty());
    }
}
