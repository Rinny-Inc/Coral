use std::sync::Arc;

use coral_protocol::packets::play::{
    chat::builder::ChatBuilder,
    inventory::{
        ClickWindow, ItemStack, OpenWindow, Slot, WindowItems, WindowProperty, WindowType,
    },
};
use coral_server::enchantment::{
    Enchantment, add_enchantment,
    enchanting::{
        MAX_SHELVES, candidates, drop_conflicts, enchantability, halve, modified_level,
        offer_levels, option_cost, quarter_bound, rolls_another, total_weight, weighted_pick,
    },
    is_enchanted,
};
use coral_types::{
    GameMode,
    ids::{blocks, items},
};
use coral_world::world::World;
use rand::RngExt;
use tokio::net::TcpStream;
use tokio_util::codec::Framed;

use super::slots;

use crate::codec::{Codec, PlayerState, send_packet, state::play::open_slots::OpenSlots};

pub const SLOT_ITEM: i16 = 0;
pub const SLOT_LAPIS: i16 = 1;
pub const SLOT_COUNT: u8 = 2;

/// What the player has put on the table and what it is offering
#[derive(Default, Clone)]
pub struct EnchantingTable {
    pub pos: (i32, i32, i32),
    pub item: Option<ItemStack>,
    pub lapis: Option<ItemStack>,
    pub offers: [i32; 3],
    pub rolled: [Vec<(i16, u8)>; 3],
    pub seed: i32,
}

pub async fn count_shelves(world: &Arc<World>, pos: (i32, i32, i32)) -> i32 {
    let (x, y, z) = pos;
    let block_at = async |bx: i32, by: i32, bz: i32| {
        world
            .blocks
            .get(bx, by.clamp(0, 255) as u8, bz, world.generator.as_ref())
            .await
            .id
    };
    let is_air = async |bx, by, bz| block_at(bx, by, bz).await == blocks::AIR;
    let is_shelf = async |bx, by, bz| block_at(bx, by, bz).await == blocks::BOOKSHELF;

    let mut power = 0;
    for dz in -1..=1i32 {
        for dx in -1..=1i32 {
            if dx == 0 && dz == 0 {
                continue;
            }
            if !is_air(x + dx, y, z + dz).await || !is_air(x + dx, y + 1, z + dz).await {
                continue;
            }
            if is_shelf(x + dx * 2, y, z + dz * 2).await {
                power += 1;
            }
            if is_shelf(x + dx * 2, y + 1, z + dz * 2).await {
                power += 1;
            }

            if dx != 0 && dz != 0 {
                if is_shelf(x + dx * 2, y, z + dz).await {
                    power += 1;
                }
                if is_shelf(x + dx * 2, y + 1, z + dz).await {
                    power += 1;
                }
                if is_shelf(x + dx, y, z + dz * 2).await {
                    power += 1;
                }
                if is_shelf(x + dx, y + 1, z + dz * 2).await {
                    power += 1;
                }
            }
        }
    }
    power.min(MAX_SHELVES)
}

pub fn roll_offers(
    item: Option<&ItemStack>,
    shelves: i32,
    seed: i32,
) -> ([i32; 3], [Vec<(i16, u8)>; 3]) {
    let empty = ([0; 3], [Vec::new(), Vec::new(), Vec::new()]);
    let Some(stack) = item else {
        return empty;
    };
    if stack.count != 1 {
        return empty;
    }
    let enchantability = enchantability(stack.item_id);
    if enchantability == 0 || is_enchanted(stack) {
        return empty;
    }
    let mut rng = TableRng::new(seed);

    let mut offers = [0; 3];
    let mut rolled = [Vec::new(), Vec::new(), Vec::new()];
    let levels = offer_levels(shelves, rng.range(8), rng.range(shelves + 1));

    for slot in 0..3 {
        let offer = levels[slot];
        if offer < option_cost(slot) {
            continue;
        }
        offers[slot] = offer;
        rolled[slot] = pick_for(&mut rng, stack.item_id, offer, enchantability);
        if rolled[slot].is_empty() {
            offers[slot] = 0;
        }
    }
    (offers, rolled)
}

struct TableRng(u64);

impl TableRng {
    fn new(seed: i32) -> Self {
        TableRng(seed as u32 as u64 ^ 0x9E37_79B9_7F4A_7C15)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn range(&mut self, bound: i32) -> i32 {
        if bound <= 0 {
            return 0;
        }
        (self.next() % bound as u64) as i32
    }

    fn float(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn pick_for(rng: &mut TableRng, item_id: i16, offer: i32, enchantability: u8) -> Vec<(i16, u8)> {
    let bound = quarter_bound(enchantability);
    let mut level = modified_level(
        offer,
        (rng.range(bound), rng.range(bound)),
        (rng.float(), rng.float()),
    );

    let mut candidates = candidates(item_id, level);
    let mut chosen: Vec<(&'static Enchantment, u8)> = Vec::new();

    let total = total_weight(&candidates);
    if total <= 0 {
        return Vec::new();
    }
    if let Some(first) = weighted_pick(&candidates, rng.range(total)) {
        chosen.push(first);
    }

    while rolls_another(level, rng.float()) {
        drop_conflicts(&mut candidates, &chosen);
        let total = total_weight(&candidates);
        if total <= 0 {
            break;
        }
        if let Some(next) = weighted_pick(&candidates, rng.range(total)) {
            chosen.push(next);
        }
        level = halve(level);
    }
    chosen.into_iter().map(|(e, l)| (e.id, l)).collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Charge {
    pub levels: i32,
    pub lapis: i32,
}
impl Charge {
    pub fn for_option(
        option: usize,
        requirement: i32,
        player_level: i32,
        lapis_held: i32,
        creative: bool,
    ) -> Option<Charge> {
        if option > 2 || requirement <= 0 {
            return None;
        }
        let cost = option_cost(option);
        if creative {
            return Some(Charge {
                levels: 0,
                lapis: 0,
            });
        }
        if player_level < requirement || lapis_held < cost {
            return None;
        }
        Some(Charge {
            levels: cost,
            lapis: cost,
        })
    }
}

pub async fn open_enchanting_window(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    world: &Arc<World>,
    pos: (i32, i32, i32),
) -> bool {
    if state.window_id_counter == 0 {
        state.window_id_counter = 1;
    }
    let window_id = state.window_id_counter;

    send_packet(
        framed,
        OpenWindow {
            window_id,
            window_type: WindowType::Enchanting { window_id, pos },
            title: ChatBuilder::new("Enchant"),
            slot_count: SLOT_COUNT,
        },
    )
    .await;

    state.open_window = Some(WindowType::Enchanting { window_id, pos });
    state.open_slots = OpenSlots::Enchanting(EnchantingTable {
        pos,
        seed: rand::rng().random(),
        ..Default::default()
    });

    refresh(framed, state, world, window_id).await;
    true
}

pub async fn refresh(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    world: &Arc<World>,
    window_id: u8,
) {
    let Some(table) = state.open_slots.enchanting() else {
        return;
    };
    let shelves = count_shelves(world, table.pos).await;
    let seed = table.seed;

    let (offers, rolled) = roll_offers(table.item.as_ref(), shelves, seed);

    if let Some(table) = state.open_slots.enchanting_mut() {
        table.offers = offers;
        table.rolled = rolled.clone();
    }

    let mut props = vec![(3i16, (seed & -16) as i16)];
    for slot in 0..3 {
        props.push((slot as i16, offers[slot] as i16));
        let hint = rolled[slot]
            .first()
            .map(|(id, level)| (*id & 0xFF) | ((*level as i16) << 8))
            .unwrap_or(-1);
        props.push((4 + slot as i16, hint));
    }

    for (property, value) in props {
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

pub fn slot_of(state: &PlayerState, click: &ClickWindow) -> Option<i16> {
    let Some(WindowType::Enchanting { window_id, .. }) = state.open_window else {
        return None;
    };
    (click.window_id == window_id).then_some(click.slot)
}

pub async fn enchant(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    world: &Arc<World>,
    option: u8,
    window_id: u8,
) -> bool {
    let option = option as usize;
    if option > 2 {
        return false;
    }
    let Some(table) = state.open_slots.enchanting() else {
        return false;
    };
    let requirement = table.offers[option];
    let granted = table.rolled[option].clone();

    if requirement <= 0 || granted.is_empty() {
        return false;
    }
    let lapis_held = table.lapis.as_ref().map(|s| s.count as i32).unwrap_or(0);
    let creative = state.gamemode == GameMode::Creative;

    let Some(charge) =
        Charge::for_option(option, requirement, state.xp_level, lapis_held, creative)
    else {
        return false;
    };
    let Some(mut item) = table.item.clone() else {
        return false;
    };
    for (id, level) in &granted {
        add_enchantment(&mut item, *id, *level);
    }

    if let Some(table) = state.open_slots.enchanting_mut() {
        table.item = Some(item.clone());
        match table.lapis.as_mut() {
            Some(lapis) if lapis.count as i32 > charge.lapis => lapis.count -= charge.lapis as u8,
            _ if charge.lapis > 0 => table.lapis = None,
            _ => {}
        }
        table.seed = rand::rng().random();
    }
    state.xp_level -= charge.levels;

    slots::send_slot(
        framed,
        window_id,
        SLOT_ITEM,
        state.open_slots.enchanting().and_then(|t| t.item.clone()),
    )
    .await;
    slots::send_slot(
        framed,
        window_id,
        SLOT_LAPIS,
        state.open_slots.enchanting().and_then(|t| t.lapis.clone()),
    )
    .await;
    refresh(framed, state, world, window_id).await;
    true
}

pub fn lapis_is_valid(stack: &ItemStack) -> bool {
    stack.item_id == items::DYE && stack.metadata == 4
}

pub fn can_hold(slot: i16, stack: &ItemStack) -> bool {
    match slot {
        SLOT_LAPIS => lapis_is_valid(stack),
        SLOT_ITEM => enchantability(stack.item_id) > 0,
        _ => false,
    }
}

pub async fn handle_click(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    world: &Arc<World>,
    click: &ClickWindow,
) -> bool {
    let Some(slot) = slot_of(state, click) else {
        return false;
    };
    if !(slot == SLOT_ITEM || slot == SLOT_LAPIS) {
        return false;
    }
    let Some(WindowType::Enchanting { window_id, .. }) = state.open_window else {
        return false;
    };
    let held = state.cursor_item.clone();
    let on_table = match slot {
        SLOT_ITEM => state.open_slots.enchanting().and_then(|t| t.item.clone()),
        _ => state.open_slots.enchanting().and_then(|t| t.lapis.clone()),
    };

    let (new_table, new_cursor) = match (held, on_table) {
        // Putting something down if the slot will take it
        (Some(held), None) if can_hold(slot, &held) => (Some(held), None),
        (Some(_), None) => return true,
        // Picking it up
        (None, Some(there)) => (None, Some(there)),
        // Swapping one for another
        (Some(held), Some(there)) if can_hold(slot, &held) => (Some(held), Some(there)),
        (Some(_), Some(_)) => return true,
        (None, None) => return true,
    };

    if let Some(table) = state.open_slots.enchanting_mut() {
        match slot {
            SLOT_ITEM => table.item = new_table.clone(),
            _ => table.lapis = new_table.clone(),
        }
        if slot == SLOT_ITEM {
            table.seed = rand::rng().random();
        }
    }
    state.cursor_item = new_cursor;

    slots::send_slot(framed, window_id, slot, new_table).await;
    refresh(framed, state, world, window_id).await;
    true
}

pub async fn send_window_items(framed: &mut Framed<TcpStream, Codec>, state: &PlayerState) {
    let Some(WindowType::Enchanting { window_id, .. }) = state.open_window else {
        return;
    };
    let table = state.open_slots.enchanting();

    let mut slots = vec![
        slot_of_item(table.and_then(|t| t.item.as_ref())),
        slot_of_item(table.and_then(|t| t.lapis.as_ref())),
    ];
    slots.extend(slots::inventory_slots(&state.inventory, SLOT_COUNT as i16));
    send_packet(framed, WindowItems { window_id, slots }).await;
}

fn slot_of_item(item: Option<&ItemStack>) -> Slot {
    item.map(Slot::from).unwrap_or(Slot::EMPTY)
}

pub fn remap_inventory_click(state: &PlayerState, click: ClickWindow) -> ClickWindow {
    let Some(WindowType::Enchanting { window_id, .. }) = state.open_window else {
        return click;
    };
    if click.window_id != window_id {
        return click;
    }
    slots::remap_inventory_click(SLOT_COUNT as i16, click)
}

#[cfg(test)]
mod tests {
    use super::*;
    use coral_server::enchantment;
    use coral_types::ids::items;

    fn stack(item_id: i16) -> ItemStack {
        ItemStack {
            item_id,
            count: 1,
            metadata: 0,
            nbt: None,
            durability: 0,
        }
    }

    #[test]
    fn an_empty_table_offers_nothing() {
        let (offers, rolled) = roll_offers(None, 15, 1);
        assert_eq!(offers, [0, 0, 0]);
        assert!(rolled.iter().all(|r| r.is_empty()));
    }

    #[test]
    fn an_unenchantable_item_offers_nothing() {
        let (offers, _) = roll_offers(Some(&stack(items::COBBLESTONE)), 15, 1);
        assert_eq!(offers, [0, 0, 0]);
    }

    #[test]
    fn a_stack_of_more_than_one_offers_nothing() {
        let mut many = stack(items::DIAMOND_SWORD);
        many.count = 2;
        let (offers, _) = roll_offers(Some(&many), 15, 1);
        assert_eq!(offers, [0, 0, 0]);
    }

    #[test]
    fn an_enchanted_item_offers_nothing() {
        let mut enchanted = stack(items::DIAMOND_SWORD);
        enchantment::add_enchantment(&mut enchanted, enchantment::SHARPNESS, 1);
        let (offers, _) = roll_offers(Some(&enchanted), 15, 1);
        assert_eq!(offers, [0, 0, 0]);
    }

    #[test]
    fn a_full_shelf_setup_offers_thirty_at_the_bottom() {
        let (offers, rolled) = roll_offers(Some(&stack(items::DIAMOND_SWORD)), 15, 7);
        assert!(offers[2] >= 30, "bottom offer was {}", offers[2]);
        assert!(offers[0] <= offers[1] && offers[1] <= offers[2]);
        assert!(
            !rolled[2].is_empty(),
            "an offer with a level must grant something"
        );
    }

    #[test]
    fn the_same_seed_gives_the_same_offers() {
        let item = stack(items::DIAMOND_SWORD);
        let first = roll_offers(Some(&item), 15, 42);
        let second = roll_offers(Some(&item), 15, 42);
        assert_eq!(first.0, second.0);
        assert_eq!(first.1, second.1);
    }

    #[test]
    fn a_different_seed_gives_different_offers() {
        let item = stack(items::DIAMOND_SWORD);
        let seeds: Vec<[i32; 3]> = (0..8).map(|s| roll_offers(Some(&item), 15, s).0).collect();
        assert!(
            seeds.iter().any(|o| *o != seeds[0]),
            "every seed gave the same offers: {seeds:?}"
        );
    }

    #[test]
    fn an_offer_is_never_cheaper_than_its_own_cost() {
        let item = stack(items::DIAMOND_SWORD);
        for seed in 0..64 {
            for shelves in 0..=15 {
                let (offers, _) = roll_offers(Some(&item), shelves, seed);
                for (slot, offer) in offers.iter().enumerate() {
                    assert!(
                        *offer == 0 || *offer >= option_cost(slot),
                        "slot {slot} offered {offer} at {shelves} shelves, seed {seed}"
                    );
                }
            }
        }
    }

    #[test]
    fn what_is_granted_always_fits_the_item() {
        for (item_id, forbidden) in [
            (items::DIAMOND_SWORD, enchantment::POWER),
            (items::BOW, enchantment::SHARPNESS),
            (items::DIAMOND_HELMET, enchantment::SHARPNESS),
        ] {
            let item = stack(item_id);
            for seed in 0..64 {
                let (_, rolled) = roll_offers(Some(&item), 15, seed);
                for option in &rolled {
                    for (id, level) in option {
                        assert_ne!(*id, forbidden, "item {item_id} was granted {id}");
                        let ench = enchantment::by_id(*id).expect("a known enchantment");
                        assert!(
                            *level >= 1 && *level <= ench.max_level,
                            "{} at {level}",
                            ench.name
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn nothing_granted_conflicts_with_anything_else_granted() {
        let item = stack(items::DIAMOND_HELMET);
        for seed in 0..128 {
            let (_, rolled) = roll_offers(Some(&item), 15, seed);
            for option in &rolled {
                for (a, _) in option {
                    for (b, _) in option {
                        if a == b {
                            continue;
                        }
                        let ench = enchantment::by_id(*a).expect("known");
                        assert!(
                            !ench.conflicts_with(*b),
                            "{a} and {b} were granted together"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn lapis_is_dye_with_a_damage_of_four() {
        let mut lapis = stack(items::DYE);
        lapis.metadata = 4;
        assert!(lapis_is_valid(&lapis));

        let mut cocoa = stack(items::DYE);
        cocoa.metadata = 3;
        assert!(!lapis_is_valid(&cocoa), "cocoa beans are not lapis");
    }

    #[test]
    fn each_slot_takes_only_what_belongs_in_it() {
        let mut lapis = stack(items::DYE);
        lapis.metadata = 4;

        assert!(can_hold(SLOT_LAPIS, &lapis));
        assert!(!can_hold(SLOT_LAPIS, &stack(items::DIAMOND_SWORD)));
        assert!(can_hold(SLOT_ITEM, &stack(items::DIAMOND_SWORD)));
        assert!(!can_hold(SLOT_ITEM, &stack(items::COBBLESTONE)));
        assert!(!can_hold(SLOT_ITEM, &lapis), "lapis is not enchantable");
    }

    #[test]
    fn an_option_charges_its_slot_number_not_the_level_shown() {
        let bottom = Charge::for_option(2, 30, 30, 3, false).expect("affordable at level 30");
        assert_eq!(
            bottom,
            Charge {
                levels: 3,
                lapis: 3
            },
            "thirty shown, three taken"
        );

        let top = Charge::for_option(0, 7, 7, 1, false).expect("affordable");
        assert_eq!(
            top,
            Charge {
                levels: 1,
                lapis: 1
            }
        );

        let middle = Charge::for_option(1, 16, 16, 2, false).expect("affordable");
        assert_eq!(
            middle,
            Charge {
                levels: 2,
                lapis: 2
            }
        );
    }

    #[test]
    fn a_level_below_the_requirement_is_refused() {
        assert_eq!(
            Charge::for_option(2, 30, 29, 3, false),
            None,
            "one level short"
        );
        assert_eq!(Charge::for_option(0, 7, 6, 3, false), None);
        assert_eq!(
            Charge::for_option(0, 1, 0, 3, false),
            None,
            "no levels at all"
        );

        assert!(Charge::for_option(2, 30, 30, 3, false).is_some());
    }

    #[test]
    fn too_little_lapis_is_refused_however_many_levels_there_are() {
        assert_eq!(
            Charge::for_option(2, 30, 99, 2, false),
            None,
            "two lapis for the third option"
        );
        assert_eq!(Charge::for_option(1, 16, 99, 1, false), None);
        assert_eq!(
            Charge::for_option(0, 7, 99, 0, false),
            None,
            "no lapis at all"
        );

        assert!(Charge::for_option(2, 30, 99, 3, false).is_some());
        assert!(
            Charge::for_option(2, 30, 99, 64, false).is_some(),
            "a full stack is more than enough"
        );
    }

    #[test]
    fn creative_is_free_and_ungated() {
        let free = Charge::for_option(2, 30, 0, 0, true).expect("creative can always take it");
        assert_eq!(
            free,
            Charge {
                levels: 0,
                lapis: 0
            }
        );
    }

    #[test]
    fn an_empty_option_cannot_be_taken() {
        assert_eq!(Charge::for_option(0, 0, 99, 64, false), None);
        assert_eq!(
            Charge::for_option(0, 0, 99, 64, true),
            None,
            "not even in creative"
        );
    }

    #[test]
    fn there_is_no_fourth_option() {
        assert_eq!(Charge::for_option(3, 30, 99, 64, false), None);
        assert_eq!(Charge::for_option(255, 30, 99, 64, true), None);
    }

    #[test]
    fn every_option_has_the_same_shape_of_gate() {
        for option in 0..3usize {
            let cost = option_cost(option);
            let requirement = 30;

            assert!(
                Charge::for_option(option, requirement, requirement, cost, false).is_some(),
                "option {option} should be takeable at exactly its gate"
            );
            assert_eq!(
                Charge::for_option(option, requirement, requirement - 1, cost, false),
                None,
                "option {option} should refuse one level short"
            );
            assert_eq!(
                Charge::for_option(option, requirement, requirement, cost - 1, false),
                None,
                "option {option} should refuse one lapis short"
            );
            assert_eq!(
                Charge::for_option(option, requirement, requirement, cost, false),
                Some(Charge {
                    levels: cost,
                    lapis: cost
                }),
                "option {option} should charge its own number"
            );
        }
    }

    #[test]
    fn the_lower_half_maps_onto_window_zero_seven_slots_later() {
        assert_eq!(slots::player_slot(SLOT_COUNT as i16, 2), Some(9));
        assert_eq!(slots::player_slot(SLOT_COUNT as i16, 28), Some(35));
        assert_eq!(slots::player_slot(SLOT_COUNT as i16, 29), Some(36));
        assert_eq!(slots::player_slot(SLOT_COUNT as i16, 37), Some(44));
    }

    #[test]
    fn every_lower_half_slot_reaches_a_real_inventory_index() {
        use coral_protocol::packets::play::inventory::Inventory;

        let mut seen = std::collections::HashSet::new();
        for slot in 2..=37 {
            let packet =
                slots::player_slot(SLOT_COUNT as i16, slot).expect("every lower slot maps");
            let internal =
                Inventory::packet_to_internal(packet).expect("and reaches an inventory index");
            assert!(
                internal < 36,
                "slot {slot} reached {internal}, past the bag"
            );
            assert!(seen.insert(internal), "slot {slot} collided on {internal}");
        }
        assert_eq!(seen.len(), 36, "all 36 inventory slots, each once");
    }

    #[test]
    fn the_tables_own_slots_are_not_inventory_slots() {
        assert_eq!(slots::player_slot(SLOT_COUNT as i16, SLOT_ITEM), None);
        assert_eq!(slots::player_slot(SLOT_COUNT as i16, SLOT_LAPIS), None);
        assert_eq!(
            slots::player_slot(SLOT_COUNT as i16, 38),
            None,
            "past the window"
        );
        assert_eq!(
            slots::player_slot(SLOT_COUNT as i16, -999),
            None,
            "the drop-outside slot"
        );
    }

    #[test]
    fn a_hint_carries_both_the_enchantment_and_its_level() {
        let hint = (enchantment::SHARPNESS & 0xFF) | (3i16 << 8);
        let as_client_sees_it = hint as i32;

        assert_eq!(as_client_sees_it & 255, enchantment::SHARPNESS as i32);
        assert_eq!((as_client_sees_it & 65280) >> 8, 3, "the client's level");
        assert_ne!(
            (as_client_sees_it & 65280) >> 8,
            0,
            "a level of zero renders the key itself"
        );
    }

    #[test]
    fn every_offerable_hint_survives_the_packing() {
        for ench in enchantment::ALL {
            for level in 1..=ench.max_level {
                let hint = (ench.id & 0xFF) | ((level as i16) << 8);
                let seen = hint as i32;
                assert_eq!(seen & 255, ench.id as i32, "{} id", ench.name);
                assert_eq!((seen & 65280) >> 8, level as i32, "{} level", ench.name);
                assert!(
                    hint >= 0,
                    "{} at {level} packed to {hint}, which the client hides",
                    ench.name
                );
            }
        }
    }

    #[test]
    fn the_seed_is_sent_with_its_low_nibble_cleared() {
        for seed in [0i32, 1, 15, 16, 31, -1, 1234567] {
            assert_eq!((seed & -16) & 15, 0, "seed {seed} kept low bits");
        }
    }

    #[test]
    fn the_table_generator_spreads_across_its_range() {
        let mut rng = TableRng::new(99);
        let mut seen = [0u32; 8];
        for _ in 0..800 {
            seen[rng.range(8) as usize] += 1;
        }
        assert!(seen.iter().all(|c| *c > 40), "uneven spread: {seen:?}");

        let mut rng = TableRng::new(99);
        let floats: Vec<f32> = (0..200).map(|_| rng.float()).collect();
        assert!(floats.iter().all(|f| (0.0..1.0).contains(f)));
        assert!(floats.iter().any(|f| *f < 0.25));
        assert!(floats.iter().any(|f| *f > 0.75));
    }
}
