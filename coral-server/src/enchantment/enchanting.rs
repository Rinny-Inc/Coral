use coral_types::ids::items;

use crate::enchantment::{self, Category, Enchantment};

pub const MAX_SHELVES: i32 = 15;

pub fn enchantability(item_id: i16) -> u8 {
    match item_id {
        items::LEATHER_HELMET
        | items::LEATHER_CHESTPLATE
        | items::LEATHER_LEGGINGS
        | items::LEATHER_BOOTS => 15,
        items::CHAINMAIL_HELMET
        | items::CHAINMAIL_CHESTPLATE
        | items::CHAINMAIL_LEGGINGS
        | items::CHAINMAIL_BOOTS => 12,
        items::IRON_HELMET | items::IRON_CHESTPLATE | items::IRON_LEGGINGS | items::IRON_BOOTS => 9,
        items::GOLDEN_HELMET
        | items::GOLDEN_CHESTPLATE
        | items::GOLDEN_LEGGINGS
        | items::GOLDEN_BOOTS => 25,
        items::DIAMOND_HELMET
        | items::DIAMOND_CHESTPLATE
        | items::DIAMOND_LEGGINGS
        | items::DIAMOND_BOOTS => 10,

        items::WOODEN_SWORD
        | items::WOODEN_PICKAXE
        | items::WOODEN_AXE
        | items::WOODEN_SHOVEL
        | items::WOODEN_HOE => 15,
        items::STONE_SWORD
        | items::STONE_PICKAXE
        | items::STONE_AXE
        | items::STONE_SHOVEL
        | items::STONE_HOE => 5,
        items::IRON_SWORD
        | items::IRON_PICKAXE
        | items::IRON_AXE
        | items::IRON_SHOVEL
        | items::IRON_HOE => 14,
        items::GOLDEN_SWORD
        | items::GOLDEN_PICKAXE
        | items::GOLDEN_AXE
        | items::GOLDEN_SHOVEL
        | items::GOLDEN_HOE => 22,
        items::DIAMOND_SWORD
        | items::DIAMOND_PICKAXE
        | items::DIAMOND_AXE
        | items::DIAMOND_SHOVEL
        | items::DIAMOND_HOE => 10,

        items::BOW | items::FISHING_ROD | items::BOOK => 1,
        _ => 0,
    }
}

pub fn categories_for(item_id: i16) -> &'static [Category] {
    use Category::*;
    match item_id {
        items::LEATHER_HELMET
        | items::CHAINMAIL_HELMET
        | items::IRON_HELMET
        | items::GOLDEN_HELMET
        | items::DIAMOND_HELMET => &[Armor, Helmet, Breakable],
        items::LEATHER_CHESTPLATE
        | items::CHAINMAIL_CHESTPLATE
        | items::IRON_CHESTPLATE
        | items::GOLDEN_CHESTPLATE
        | items::DIAMOND_CHESTPLATE => &[Armor, Chestplate, Breakable],
        items::LEATHER_LEGGINGS
        | items::CHAINMAIL_LEGGINGS
        | items::IRON_LEGGINGS
        | items::GOLDEN_LEGGINGS
        | items::DIAMOND_LEGGINGS => &[Armor, Leggings, Breakable],
        items::LEATHER_BOOTS
        | items::CHAINMAIL_BOOTS
        | items::IRON_BOOTS
        | items::GOLDEN_BOOTS
        | items::DIAMOND_BOOTS => &[Armor, Boots, Breakable],

        items::WOODEN_SWORD
        | items::STONE_SWORD
        | items::IRON_SWORD
        | items::GOLDEN_SWORD
        | items::DIAMOND_SWORD => &[Weapon, Breakable],

        items::WOODEN_PICKAXE
        | items::STONE_PICKAXE
        | items::IRON_PICKAXE
        | items::GOLDEN_PICKAXE
        | items::DIAMOND_PICKAXE
        | items::WOODEN_AXE
        | items::STONE_AXE
        | items::IRON_AXE
        | items::GOLDEN_AXE
        | items::DIAMOND_AXE
        | items::WOODEN_SHOVEL
        | items::STONE_SHOVEL
        | items::IRON_SHOVEL
        | items::GOLDEN_SHOVEL
        | items::DIAMOND_SHOVEL => &[Tool, Breakable],

        items::BOW => &[Bow, Breakable],
        items::FISHING_ROD => &[FishingRod, Breakable],
        items::BOOK => &[
            Armor, Helmet, Chestplate, Leggings, Boots, Weapon, Tool, Breakable, Bow, FishingRod,
        ],
        _ => &[],
    }
}

pub fn offer_levels(shelves: i32, eight_roll: i32, shelf_roll: i32) -> [i32; 3] {
    let shelves = shelves.clamp(0, MAX_SHELVES);
    let base = eight_roll + 1 + (shelves >> 1) + shelf_roll;
    [(base / 3).max(1), base * 2 / 3 + 1, base.max(shelves * 2)]
}

pub fn modified_level(offer: i32, quarter_rolls: (i32, i32), bonus_floats: (f32, f32)) -> i32 {
    let span = 1 + quarter_rolls.0 + quarter_rolls.1;
    let raw = offer + span;
    let bonus = 1.0 + (bonus_floats.0 + bonus_floats.1 - 1.0) * 0.15;
    let level = (raw as f32 * bonus).round() as i32;
    level.max(1)
}

pub fn quarter_bound(enchantability: u8) -> i32 {
    enchantability as i32 / 4 + 1
}

pub fn candidates(item_id: i16, modified_level: i32) -> Vec<(&'static Enchantment, u8)> {
    let categories = categories_for(item_id);
    let mut out = Vec::new();
    for ench in enchantment::ALL {
        if !categories.contains(&ench.category) {
            continue;
        }
        for level in (1..=ench.max_level).rev() {
            if modified_level >= ench.min_cost(level) && modified_level <= ench.max_cost(level) {
                out.push((ench, level));
                break;
            }
        }
    }
    out
}

pub fn weighted_pick<'a>(
    candidates: &[(&'a Enchantment, u8)],
    roll: i32,
) -> Option<(&'a Enchantment, u8)> {
    let total: i32 = candidates.iter().map(|(e, _)| e.weight as i32).sum();
    if total <= 0 {
        return None;
    }
    let mut remaining = roll.rem_euclid(total);
    for (ench, level) in candidates {
        remaining -= ench.weight as i32;
        if remaining < 0 {
            return Some((*ench, *level));
        }
    }
    candidates.last().copied()
}

pub fn total_weight(candidates: &[(&'static Enchantment, u8)]) -> i32 {
    candidates.iter().map(|(e, _)| e.weight as i32).sum()
}

pub fn rolls_another(modified_level: i32, roll: f32) -> bool {
    roll < (modified_level + 1) as f32 / 50.0
}

pub fn halve(modified_level: i32) -> i32 {
    modified_level / 2
}

pub fn drop_conflicts(
    candidates: &mut Vec<(&'static Enchantment, u8)>,
    chosen: &[(&'static Enchantment, u8)],
) {
    candidates.retain(|(ench, _)| {
        !chosen
            .iter()
            .any(|(taken, _)| taken.id == ench.id || taken.conflicts_with(ench.id))
    });
}

pub fn option_cost(slot: usize) -> i32 {
    slot as i32 + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enchantability_follows_the_material_not_the_tier() {
        assert_eq!(enchantability(items::GOLDEN_SWORD), 22);
        assert_eq!(enchantability(items::DIAMOND_SWORD), 10);
        assert_eq!(enchantability(items::GOLDEN_HELMET), 25);
        assert_eq!(enchantability(items::DIAMOND_HELMET), 10);
        assert_eq!(enchantability(items::STONE_PICKAXE), 5);
        assert_eq!(enchantability(items::LEATHER_BOOTS), 15);
        assert_eq!(enchantability(items::IRON_CHESTPLATE), 9);
        assert_eq!(enchantability(items::CHAINMAIL_LEGGINGS), 12);
    }

    #[test]
    fn things_that_cannot_be_enchanted_report_zero() {
        assert_eq!(enchantability(items::COBBLESTONE), 0);
        assert_eq!(enchantability(items::APPLE), 0);
    }

    #[test]
    fn fifteen_shelves_offer_thirty_on_the_bottom_slot() {
        for eight in 0..8 {
            for shelf in 0..=15 {
                let [_, _, bottom] = offer_levels(15, eight, shelf);
                assert!(bottom >= 30, "{eight}/{shelf} gave {bottom}");
            }
        }
    }

    #[test]
    fn no_shelves_still_offers_something() {
        for eight in 0..8 {
            let [top, mid, bottom] = offer_levels(0, eight, 0);
            assert!(top >= 1, "top {top}");
            assert!(mid >= 1, "mid {mid}");
            assert!(bottom >= 1, "bottom {bottom}");
            assert!(top <= mid && mid <= bottom, "{top} {mid} {bottom}");
        }
    }

    #[test]
    fn shelves_past_fifteen_change_nothing() {
        assert_eq!(offer_levels(15, 3, 7), offer_levels(40, 3, 7));
    }

    #[test]
    fn the_offer_formula_matches_a_hand_worked_case() {
        assert_eq!(offer_levels(15, 3, 5), [5, 11, 30]);
    }

    #[test]
    fn the_level_modifier_divides_enchantability_by_four() {
        assert_eq!(quarter_bound(10), 3);
        assert_eq!(quarter_bound(22), 6);
        assert_eq!(quarter_bound(5), 2);
    }

    #[test]
    fn a_neutral_bonus_leaves_the_level_as_offer_plus_span() {
        assert_eq!(modified_level(30, (2, 2), (0.5, 0.5)), 35);
        assert_eq!(modified_level(30, (0, 0), (0.5, 0.5)), 31);
    }

    #[test]
    fn the_bonus_spans_eighty_five_to_a_hundred_and_fifteen_percent() {
        let low = modified_level(30, (0, 0), (0.0, 0.0));
        let high = modified_level(30, (0, 0), (1.0, 1.0));
        assert_eq!(low, (31.0f32 * 0.85).round() as i32);
        assert_eq!(high, (31.0f32 * 1.15).round() as i32);
        assert!(low < high);
    }

    #[test]
    fn the_modified_level_never_falls_below_one() {
        assert_eq!(modified_level(1, (0, 0), (0.0, 0.0)), 2);
        assert!(modified_level(1, (0, 0), (0.0, 0.0)) >= 1);
    }

    #[test]
    fn the_table_offers_what_the_cost_window_allows_and_no_more() {
        let level_of = |modified| {
            candidates(items::DIAMOND_SWORD, modified)
                .iter()
                .find(|(e, _)| e.id == enchantment::SHARPNESS)
                .map(|(_, l)| *l)
        };

        assert_eq!(level_of(30), Some(3), "30 reaches Sharpness III");
        assert_eq!(level_of(34), Some(4), "34 reaches IV");
        assert_eq!(level_of(45), Some(5), "V needs 45, past any table");

        assert_eq!(quarter_bound(enchantability(items::DIAMOND_SWORD)), 3);
        let best = modified_level(30, (2, 2), (1.0, 1.0));
        assert!(
            best < 45,
            "a table should never reach Sharpness V, got {best}"
        );
    }

    #[test]
    fn a_low_level_offers_only_the_bottom_tier() {
        let found = candidates(items::DIAMOND_SWORD, 1);
        for (ench, level) in &found {
            assert_eq!(*level, 1, "{} at {level}", ench.name);
        }
    }

    #[test]
    fn an_item_is_only_offered_its_own_enchantments() {
        let sword = candidates(items::DIAMOND_SWORD, 30);
        assert!(
            sword
                .iter()
                .all(|(e, _)| e.category == Category::Weapon || e.category == Category::Breakable)
        );
        assert!(!sword.iter().any(|(e, _)| e.id == enchantment::POWER));

        let bow = candidates(items::BOW, 30);
        assert!(bow.iter().any(|(e, _)| e.id == enchantment::POWER));
        assert!(!bow.iter().any(|(e, _)| e.id == enchantment::SHARPNESS));
    }

    #[test]
    fn a_book_is_offered_everything() {
        let book = candidates(items::BOOK, 30);
        for id in [
            enchantment::SHARPNESS,
            enchantment::POWER,
            enchantment::PROTECTION,
            enchantment::EFFICIENCY,
            enchantment::LURE,
        ] {
            assert!(book.iter().any(|(e, _)| e.id == id), "book missing {id}");
        }
    }

    #[test]
    fn nothing_is_offered_for_an_unenchantable_item() {
        assert!(candidates(items::COBBLESTONE, 30).is_empty());
    }

    #[test]
    fn a_weighted_pick_lands_in_proportion_to_weight() {
        let found = candidates(items::DIAMOND_SWORD, 30);
        let total = total_weight(&found);
        assert!(total > 0);

        let mut hits = std::collections::HashMap::new();
        for roll in 0..total {
            let (ench, _) = weighted_pick(&found, roll).expect("a pick for every roll");
            *hits.entry(ench.id).or_insert(0) += 1;
        }
        for (ench, _) in &found {
            assert_eq!(
                hits.get(&ench.id).copied().unwrap_or(0),
                ench.weight as i32,
                "{} landed on the wrong share",
                ench.name
            );
        }
    }

    #[test]
    fn a_pick_from_nothing_is_nothing() {
        assert!(weighted_pick(&[], 0).is_none());
    }

    #[test]
    fn conflicts_drop_the_rival_protections_and_keep_feather_falling() {
        let mut found = candidates(items::DIAMOND_BOOTS, 25);
        let protection = *found
            .iter()
            .find(|(e, _)| e.id == enchantment::PROTECTION)
            .expect("protection is offered");

        drop_conflicts(&mut found, &[protection]);

        assert!(!found.iter().any(|(e, _)| e.id == enchantment::PROTECTION));
        assert!(
            !found
                .iter()
                .any(|(e, _)| e.id == enchantment::BLAST_PROTECTION)
        );
        assert!(
            found
                .iter()
                .any(|(e, _)| e.id == enchantment::FEATHER_FALLING),
            "feather falling stacks with protection"
        );
    }

    #[test]
    fn the_extra_enchantment_chance_rises_with_the_level() {
        assert!(rolls_another(30, 0.61));
        assert!(!rolls_another(30, 0.63));
        assert!(!rolls_another(1, 0.05));
        assert!(rolls_another(1, 0.03));
    }

    #[test]
    fn the_level_halves_between_extra_enchantments() {
        assert_eq!(halve(30), 15);
        assert_eq!(halve(15), 7);
        assert_eq!(halve(1), 0);
    }

    #[test]
    fn an_option_costs_its_own_slot_number() {
        assert_eq!(option_cost(0), 1);
        assert_eq!(option_cost(1), 2);
        assert_eq!(option_cost(2), 3);
    }
}
