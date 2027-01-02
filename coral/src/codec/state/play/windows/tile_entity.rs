use coral_protocol::packets::play::{
    entity::TileEntity,
    inventory::{ClickWindow, ItemStack, Slot, WindowType},
};
use coral_server::{beacon, brewing::is_ingredient, smelting::fuel_burn_ticks};
use coral_types::ids::items;

use crate::codec::{
    PlayerState,
    state::{
        ENDER_CHEST_SLOTS,
        play::{
            drag::{DragPhase, drag_paint, plan_drag},
            windows::slots,
        },
    },
};

const MAX_DRAG_STACK: u8 = 64;

pub struct WindowOpenData {
    pub window_type_ctor: fn(u8, (i32, i32, i32)) -> WindowType,
    pub slot_count: u8,
    pub title: &'static str,
    pub container_slots: Vec<Slot>,
}

pub trait TileEntityWindow {
    fn has_window(&self) -> bool;

    async fn open(&mut self, state: &PlayerState) -> Option<WindowOpenData>;

    async fn click(&mut self, state: &mut PlayerState, click: &ClickWindow) -> Option<Vec<Slot>>;

    async fn close(&mut self) -> u8;
}

impl TileEntityWindow for TileEntity {
    fn has_window(&self) -> bool {
        matches!(
            self,
            TileEntity::Chest { .. }
                | TileEntity::EnderChest { .. }
                | TileEntity::Furnace { .. }
                | TileEntity::Brewing { .. }
                | TileEntity::Beacon { .. }
        )
    }

    async fn open(&mut self, state: &PlayerState) -> Option<WindowOpenData> {
        match self {
            TileEntity::Chest { items, viewers } => {
                *viewers += 1;
                let container_slots = items
                    .iter()
                    .take(27)
                    .map(|item| match item {
                        Some(s) => Slot::from(s),
                        None => Slot::EMPTY,
                    })
                    .collect();

                Some(WindowOpenData {
                    window_type_ctor: |window_id, pos| WindowType::Chest { window_id, pos },
                    slot_count: 27,
                    title: "Chest",
                    container_slots,
                })
            }
            TileEntity::EnderChest { viewers } => {
                *viewers += 1;
                Some(WindowOpenData {
                    window_type_ctor: |window_id, pos| WindowType::Chest { window_id, pos },
                    slot_count: ENDER_CHEST_SLOTS as u8,
                    title: "Ender Chest",
                    container_slots: state
                        .ender_items
                        .iter()
                        .map(|item| Slot::from(item.as_ref()))
                        .collect(),
                })
            }
            TileEntity::Brewing {
                bottles,
                ingredient,
                viewers,
                ..
            } => {
                *viewers += 1;
                let container_slots = bottles
                    .iter()
                    .chain(std::iter::once(&*ingredient))
                    .map(|item| Slot::from(item.as_ref()))
                    .collect();

                Some(WindowOpenData {
                    window_type_ctor: |window_id, pos| WindowType::Brewing { window_id, pos },
                    slot_count: 4,
                    title: "Brewing Stand",
                    container_slots,
                })
            }
            TileEntity::Beacon {
                payment, viewers, ..
            } => {
                *viewers += 1;
                Some(WindowOpenData {
                    window_type_ctor: |window_id, pos| WindowType::Beacon { window_id, pos },
                    slot_count: 1,
                    title: "Beacon",
                    container_slots: vec![Slot::from(payment.as_ref())],
                })
            }
            TileEntity::Furnace {
                input,
                fuel,
                output,
                viewers,
                ..
            } => {
                *viewers += 1;
                let container_slots = vec![
                    Slot::from(input.as_ref()),
                    Slot::from(fuel.as_ref()),
                    Slot::from(output.as_ref()),
                ];
                Some(WindowOpenData {
                    window_type_ctor: |window_id, pos| WindowType::Furnace { window_id, pos },
                    slot_count: 3,
                    title: "Furnace",
                    container_slots,
                })
            }
            _ => None,
        }
    }

    async fn click(&mut self, state: &mut PlayerState, click: &ClickWindow) -> Option<Vec<Slot>> {
        match self {
            super::TileEntity::Chest { items, .. } => {
                container_click(items, chest_slot, state, click).await
            }
            TileEntity::EnderChest { .. } => {
                let mut items = std::mem::take(&mut state.ender_items);
                let slots = container_click(&mut items, chest_slot, state, click).await;
                state.ender_items = items;
                slots
            }
            TileEntity::Beacon { payment, .. } => beacon_click(payment, state, click).await,
            TileEntity::Brewing {
                bottles,
                ingredient,
                ..
            } => {
                let (region, idx) = brewing_slot(click.slot)?;
                let view = |bottles: &[Option<ItemStack>; 3], ingredient: &Option<ItemStack>| {
                    bottles
                        .iter()
                        .chain(std::iter::once(ingredient))
                        .map(|item| Slot::from(item.as_ref()))
                        .collect::<Vec<Slot>>()
                };

                if click.mode == 0 {
                    let taken = if region == 0 {
                        match idx {
                            0..=2 => bottles[idx].take(),
                            _ => ingredient.take(),
                        }
                    } else {
                        state.inventory.slots[idx].take()
                    };
                    let cursor = state.cursor_item.take();
                    if region == 0 {
                        match idx {
                            0..=2 if cursor.as_ref().is_none_or(|c| is_bottle(c.item_id)) => {
                                bottles[idx] = cursor
                            }
                            3 => *ingredient = cursor,
                            _ => {
                                state.cursor_item = cursor;
                                if idx < 3 {
                                    bottles[idx] = taken;
                                } else {
                                    *ingredient = taken;
                                }
                                return Some(view(bottles, ingredient));
                            }
                        }
                    } else {
                        state.inventory.slots[idx] = cursor;
                    }
                    state.cursor_item = taken;
                } else if click.mode == 1 {
                    let moving = if region == 0 {
                        match idx {
                            0..=2 => bottles[idx].take(),
                            _ => ingredient.take(),
                        }
                    } else {
                        state.inventory.slots[idx].take()
                    };
                    if let Some(stack) = moving {
                        if region == 0 {
                            let leftover = insert_into_inventory(&mut state.inventory, stack);
                            if idx < 3 {
                                bottles[idx] = leftover;
                            } else {
                                *ingredient = leftover;
                            }
                        } else if is_bottle(stack.item_id)
                            && let Some(free) = bottles.iter().position(Option::is_none)
                        {
                            bottles[free] = Some(stack);
                        } else if is_ingredient(stack.item_id, stack.metadata)
                            && ingredient.is_none()
                        {
                            *ingredient = Some(stack);
                        } else {
                            state.inventory.slots[idx] = Some(stack);
                        }
                    }
                }
                Some(view(bottles, ingredient))
            }
            TileEntity::Furnace {
                input,
                fuel,
                output,
                ..
            } => {
                let resolve = furnace_slot;

                if click.mode == 5 {
                    match drag_paint(
                        click.slot,
                        click.button,
                        &state.cursor_item,
                        &mut state.drag,
                        |slot| !matches!(resolve(slot), None | Some((0, 2))),
                    ) {
                        DragPhase::Rejected | DragPhase::Painting => {}
                        DragPhase::Finished(active) => {
                            let held = state.cursor_item.clone()?;
                            let read = |slot: i16| match resolve(slot) {
                                Some((0, 0)) => Some(input.clone()),
                                Some((0, 1)) => Some(fuel.clone()),
                                Some((1, idx)) => Some(state.inventory.slots[idx].clone()),
                                _ => None,
                            };
                            let painted: Vec<(i16, Option<ItemStack>)> = active
                                .painted
                                .iter()
                                .filter_map(|slot| read(*slot).map(|c| (*slot, c)))
                                .collect();
                            let plan = plan_drag(active.kind, &painted, &held, MAX_DRAG_STACK);
                            for (slot, count) in plan.placements {
                                let stack = ItemStack {
                                    count,
                                    ..held.clone()
                                };
                                match resolve(slot) {
                                    Some((0, 0)) => *input = Some(stack),
                                    Some((0, 1)) => *fuel = Some(stack),
                                    Some((1, idx)) => state.inventory.slots[idx] = Some(stack),
                                    _ => {}
                                }
                            }
                            state.cursor_item = plan.cursor_left;
                        }
                    }
                    return Some(vec![
                        input.as_ref().map(Slot::from).unwrap_or(Slot::EMPTY),
                        fuel.as_ref().map(Slot::from).unwrap_or(Slot::EMPTY),
                        output.as_ref().map(Slot::from).unwrap_or(Slot::EMPTY),
                    ]);
                }

                let (region, idx) = resolve(click.slot)?;

                if click.mode == 0 {
                    let slot_item = if region == 0 {
                        match idx {
                            0 => input.take(),
                            1 => fuel.take(),
                            2 => output.take(),
                            _ => None,
                        }
                    } else {
                        state.inventory.slots[idx].take()
                    };
                    let cursor = state.cursor_item.take();
                    if region == 0 {
                        match idx {
                            0 => *input = cursor,
                            1 => *fuel = cursor,
                            2 => {
                                let (new_cursor, new_output) = take_from_output(cursor, slot_item);
                                state.cursor_item = new_cursor;
                                *output = new_output;
                                return Some(vec![
                                    Slot::from(input.as_ref()),
                                    Slot::from(fuel.as_ref()),
                                    Slot::from(output.as_ref()),
                                ]);
                            }
                            _ => {}
                        }
                    } else {
                        state.inventory.slots[idx] = cursor;
                    }
                    state.cursor_item = slot_item;
                } else if click.mode == 1 {
                    // shift
                    let moving = if region == 0 {
                        match idx {
                            0 => input.take(),
                            1 => fuel.take(),
                            2 => output.take(),
                            _ => None,
                        }
                    } else {
                        state.inventory.slots[idx].take()
                    };
                    if let Some(stack) = moving {
                        if region == 0 {
                            let leftover = insert_into_inventory(&mut state.inventory, stack);
                            match idx {
                                0 => *input = leftover,
                                1 => *fuel = leftover,
                                2 => *output = leftover,
                                _ => {}
                            }
                        } else {
                            if fuel_burn_ticks(stack.item_id).is_some() && fuel.is_none() {
                                *fuel = Some(stack);
                            } else if input.is_none() {
                                *input = Some(stack);
                            } else {
                                state.inventory.slots[idx] = Some(stack);
                            }
                        }
                    }
                }

                Some(vec![
                    Slot::from(input.as_ref()),
                    Slot::from(fuel.as_ref()),
                    Slot::from(output.as_ref()),
                ])
            }
            _ => None,
        }
    }

    async fn close(&mut self) -> u8 {
        match self {
            TileEntity::Chest { viewers, .. }
            | TileEntity::EnderChest { viewers }
            | TileEntity::Brewing { viewers, .. }
            | TileEntity::Furnace { viewers, .. }
            | TileEntity::Beacon { viewers, .. } => {
                *viewers = viewers.saturating_sub(1);
                *viewers
            }
            _ => 0,
        }
    }
}

async fn beacon_click(
    payment: &mut Option<ItemStack>,
    state: &mut PlayerState,
    click: &ClickWindow,
) -> Option<Vec<Slot>> {
    if click.slot == 0
        && let Some(cursor) = &state.cursor_item
        && !beacon::is_payment(cursor.item_id)
    {
        return None;
    }
    let mut one = [payment.take()];
    let slots = container_click(&mut one, |slot| container_slot(1, slot), state, click).await;
    let [back] = one;
    *payment = back;
    slots
}

async fn container_click(
    items: &mut [Option<ItemStack>],
    resolve: impl Fn(i16) -> Option<(bool, usize)> + Copy,
    state: &mut PlayerState,
    click: &ClickWindow,
) -> Option<Vec<Slot>> {
    match click.mode {
        5 => {
            match drag_paint(
                click.slot,
                click.button,
                &state.cursor_item,
                &mut state.drag,
                |slot| resolve(slot).is_some(),
            ) {
                DragPhase::Rejected | DragPhase::Painting => {}
                DragPhase::Finished(active) => {
                    let held = state.cursor_item.clone()?;
                    let read = |slot: i16| {
                        resolve(slot).map(|(is_chest, idx)| {
                            if is_chest {
                                items[idx].clone()
                            } else {
                                state.inventory.slots[idx].clone()
                            }
                        })
                    };
                    let painted: Vec<(i16, Option<ItemStack>)> = active
                        .painted
                        .iter()
                        .filter_map(|slot| read(*slot).map(|c| (*slot, c)))
                        .collect();
                    let plan = plan_drag(active.kind, &painted, &held, MAX_DRAG_STACK);
                    for (slot, count) in plan.placements {
                        let Some((is_chest, idx)) = resolve(slot) else {
                            continue;
                        };
                        let stack = ItemStack {
                            count,
                            ..held.clone()
                        };
                        if is_chest {
                            items[idx] = Some(stack);
                        } else {
                            state.inventory.slots[idx] = Some(stack);
                        }
                    }
                    state.cursor_item = plan.cursor_left;
                }
            }
        }
        0 => {
            let (is_chest, idx) = resolve(click.slot)?;
            let slot_item = if is_chest {
                items[idx].take()
            } else {
                state.inventory.slots[idx].take()
            };
            let cursor = state.cursor_item.take();
            if is_chest {
                items[idx] = cursor;
            } else {
                state.inventory.slots[idx] = cursor;
            }
            state.cursor_item = slot_item;
        }
        1 => {
            let (is_chest, idx) = resolve(click.slot)?;
            let moving = if is_chest {
                items[idx].take()
            } else {
                state.inventory.slots[idx].take()
            };
            if let Some(stack) = moving {
                if is_chest {
                    let leftover = insert_into_inventory(&mut state.inventory, stack);
                    items[idx] = leftover;
                } else {
                    let leftover = insert_into_chest(items, stack);
                    state.inventory.slots[idx] = leftover;
                }
            }
        }
        _ => {}
    }

    Some(
        items
            .iter()
            .take(27)
            .map(|item| match item {
                Some(s) => Slot::from(s),
                None => Slot::EMPTY,
            })
            .collect(),
    )
}

fn insert_into_inventory(
    inv: &mut coral_protocol::packets::play::inventory::Inventory,
    mut stack: ItemStack,
) -> Option<ItemStack> {
    for slot in inv.slots.iter_mut().take(36).flatten() {
        if slot.item_id == stack.item_id && slot.metadata == stack.metadata && slot.count < 64 {
            let space = 64 - slot.count;
            let move_n = space.min(stack.count);
            slot.count += move_n;
            stack.count -= move_n;
            if stack.count == 0 {
                return None;
            }
        }
    }
    for slot in inv.slots.iter_mut().take(36) {
        if slot.is_none() {
            *slot = Some(stack);
            return None;
        }
    }
    Some(stack)
}

fn insert_into_chest(chest: &mut [Option<ItemStack>], mut stack: ItemStack) -> Option<ItemStack> {
    for existing in chest.iter_mut().flatten() {
        if existing.item_id == stack.item_id
            && existing.metadata == stack.metadata
            && existing.count < 64
        {
            let space = 64 - existing.count;
            let move_n = space.min(stack.count);
            existing.count += move_n;
            stack.count -= move_n;
            if stack.count == 0 {
                return None;
            }
        }
    }
    for existing in chest.iter_mut() {
        if existing.is_none() {
            *existing = Some(stack);
            return None;
        }
    }
    Some(stack)
}

fn take_from_output(
    cursor: Option<ItemStack>,
    output: Option<ItemStack>,
) -> (Option<ItemStack>, Option<ItemStack>) {
    match (cursor, output) {
        // empty hand: take whatever is there
        (None, taken) => (taken, None),
        // same item: merge what fits, leave the rest in the slot
        (Some(mut held), Some(taken))
            if held.item_id == taken.item_id
                && held.metadata == taken.metadata
                && held.count < 64 =>
        {
            let moved = (64 - held.count).min(taken.count);
            held.count += moved;
            let left = taken.count - moved;
            (
                Some(held),
                (left > 0).then_some(ItemStack {
                    count: left,
                    ..taken
                }),
            )
        }
        (Some(held), taken) => (Some(held), taken),
    }
}

fn container_slot(container: i16, slot: i16) -> Option<(bool, usize)> {
    if (0..container).contains(&slot) {
        return Some((true, slot as usize));
    }
    let hotbar = container + 27;
    if (container..hotbar).contains(&slot) {
        return Some((false, (slot - container + 9) as usize));
    }
    if (hotbar..hotbar + 9).contains(&slot) {
        return Some((false, (slot - hotbar) as usize));
    }
    None
}

fn chest_slot(slot: i16) -> Option<(bool, usize)> {
    container_slot(27, slot)
}

fn is_bottle(item_id: i16) -> bool {
    item_id == items::POTION || item_id == items::GLASS_BOTTLE
}

fn container_or_bag(container_slots: i16, slot: i16) -> Option<(u8, usize)> {
    if slots::is_container_slot(container_slots, slot) {
        return Some((0, slot as usize));
    }
    slots::inventory_index(container_slots, slot).map(|index| (1, index))
}

fn brewing_slot(slot: i16) -> Option<(u8, usize)> {
    container_or_bag(4, slot)
}

fn furnace_slot(slot: i16) -> Option<(u8, usize)> {
    container_or_bag(3, slot)
}

#[cfg(test)]
mod take_from_output_tests {
    use super::{ItemStack, take_from_output};

    fn stack(item_id: i16, count: u8) -> ItemStack {
        ItemStack {
            item_id,
            count,
            metadata: 0,
            durability: 0,
            nbt: None,
        }
    }

    fn seen(s: &Option<ItemStack>) -> Option<(i16, u8, i16)> {
        s.as_ref().map(|s| (s.item_id, s.count, s.metadata))
    }

    #[test]
    fn an_empty_hand_takes_the_whole_output() {
        let (cursor, output) = take_from_output(None, Some(stack(265, 7)));
        assert_eq!(seen(&cursor), Some((265, 7, 0)));
        assert_eq!(seen(&output), None);
    }

    #[test]
    fn an_empty_hand_on_an_empty_output_changes_nothing() {
        let (cursor, output) = take_from_output(None, None);
        assert_eq!(seen(&cursor), None);
        assert_eq!(seen(&output), None);
    }

    #[test]
    fn a_held_stack_survives_a_click_on_an_empty_output() {
        let (cursor, output) = take_from_output(Some(stack(276, 1)), None);
        assert_eq!(
            seen(&cursor),
            Some((276, 1, 0)),
            "the held stack was destroyed"
        );
        assert_eq!(seen(&output), None);
    }

    #[test]
    fn a_held_stack_survives_a_click_on_a_different_output() {
        let (cursor, output) = take_from_output(Some(stack(276, 1)), Some(stack(265, 7)));
        assert_eq!(
            seen(&cursor),
            Some((276, 1, 0)),
            "the held stack was destroyed"
        );
        assert_eq!(seen(&output), Some((265, 7, 0)), "the output vanished");
    }

    #[test]
    fn a_matching_held_stack_merges_the_output_into_itself() {
        let (cursor, output) = take_from_output(Some(stack(265, 10)), Some(stack(265, 7)));
        assert_eq!(seen(&cursor), Some((265, 17, 0)));
        assert_eq!(seen(&output), None);
    }

    #[test]
    fn a_merge_past_sixty_four_leaves_the_remainder_in_the_slot() {
        let (cursor, output) = take_from_output(Some(stack(265, 60)), Some(stack(265, 10)));
        assert_eq!(seen(&cursor), Some((265, 64, 0)));
        assert_eq!(seen(&output), Some((265, 6, 0)));
    }

    #[test]
    fn a_full_held_stack_leaves_the_output_alone() {
        let (cursor, output) = take_from_output(Some(stack(265, 64)), Some(stack(265, 10)));
        assert_eq!(seen(&cursor), Some((265, 64, 0)));
        assert_eq!(seen(&output), Some((265, 10, 0)));
    }

    #[test]
    fn metadata_has_to_match_for_a_merge() {
        let held = ItemStack {
            item_id: 351,
            count: 4,
            metadata: 4,
            durability: 0,
            nbt: None,
        };
        let out = ItemStack {
            item_id: 351,
            count: 4,
            metadata: 1,
            durability: 0,
            nbt: None,
        };
        let (cursor, output) = take_from_output(Some(held), Some(out));
        assert_eq!(seen(&cursor), Some((351, 4, 4)));
        assert_eq!(seen(&output), Some((351, 4, 1)));
    }
}
