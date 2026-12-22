use coral_protocol::packets::play::inventory::ItemStack;
use coral_types::{ids::items, nbt::NbtTag};

use crate::enchantment::{self, Enchantment, enchanting::categories_for, enchantments_of};

const REPAIR_COST_KEY: &str = "RepairCost";
pub const TOO_EXPENSIVE: i32 = 40;

const DISPLAY_KEY: &str = "display";
const NAME_KEY: &str = "Name";

pub fn repair_cost_of(stack: &ItemStack) -> i32 {
    stack
        .nbt
        .as_ref()
        .and_then(|tags| tags.get(REPAIR_COST_KEY))
        .and_then(|tag| match tag {
            NbtTag::Int(value) => Some(*value),
            other => other.as_i16_val().map(i32::from),
        })
        .unwrap_or(0)
}

pub fn set_repair_cost(stack: &mut ItemStack, cost: i32) {
    let mut tags = match stack.nbt.take() {
        Some(tags @ NbtTag::Compound(_)) => tags,
        _ => NbtTag::Compound(Vec::new()),
    };
    tags.set(REPAIR_COST_KEY, NbtTag::Int(cost));
    stack.nbt = Some(tags)
}

/// The prior work an item carries after being worked on
pub fn next_repair_cost(left: i32, right: i32) -> i32 {
    left.max(right) * 2 + 1
}

/// What a level of one enchantment adds to the bill
pub fn enchantment_cost_per_level(weight: u8, from_book: bool) -> i32 {
    let per = match weight {
        1 => 8,
        2 => 4,
        5 => 2,
        10 => 1,
        _ => 0,
    };
    if from_book { (per / 2).max(1) } else { per }
}

/// Materials that repair a given item and nothing else
pub fn repairs_with(item_id: i16) -> Option<i16> {
    Some(match item_id {
        items::WOODEN_SWORD
        | items::WOODEN_PICKAXE
        | items::WOODEN_AXE
        | items::WOODEN_SHOVEL
        | items::WOODEN_HOE => items::PLANKS,

        items::STONE_SWORD
        | items::STONE_PICKAXE
        | items::STONE_AXE
        | items::STONE_SHOVEL
        | items::STONE_HOE => items::COBBLESTONE,

        items::IRON_SWORD
        | items::IRON_PICKAXE
        | items::IRON_AXE
        | items::IRON_SHOVEL
        | items::IRON_HOE
        | items::IRON_HELMET
        | items::IRON_CHESTPLATE
        | items::IRON_LEGGINGS
        | items::IRON_BOOTS
        | items::CHAINMAIL_HELMET
        | items::CHAINMAIL_CHESTPLATE
        | items::CHAINMAIL_LEGGINGS
        | items::CHAINMAIL_BOOTS => items::IRON_INGOT,

        items::GOLDEN_SWORD
        | items::GOLDEN_PICKAXE
        | items::GOLDEN_AXE
        | items::GOLDEN_SHOVEL
        | items::GOLDEN_HOE
        | items::GOLDEN_HELMET
        | items::GOLDEN_CHESTPLATE
        | items::GOLDEN_LEGGINGS
        | items::GOLDEN_BOOTS => items::GOLD_INGOT,

        items::DIAMOND_SWORD
        | items::DIAMOND_PICKAXE
        | items::DIAMOND_AXE
        | items::DIAMOND_SHOVEL
        | items::DIAMOND_HOE
        | items::DIAMOND_HELMET
        | items::DIAMOND_CHESTPLATE
        | items::DIAMOND_LEGGINGS
        | items::DIAMOND_BOOTS => items::DIAMOND,

        items::LEATHER_HELMET
        | items::LEATHER_CHESTPLATE
        | items::LEATHER_LEGGINGS
        | items::LEATHER_BOOTS => items::LEATHER,

        _ => return None,
    })
}

/// What the anvil would land back
#[derive(Debug, Clone)]
pub struct Repair {
    pub result: ItemStack,
    /// Levels the player is charged
    pub cost: i32,
    /// Units of the right-hand stack consumed, for a material repair
    pub material_cost: u8,
}

/// Works out the output slot's contents
pub fn repair_output(
    left: &ItemStack,
    right: Option<&ItemStack>,
    rename: Option<&str>,
    creative: bool,
    max_durability: &dyn Fn(i16) -> Option<i16>,
) -> Option<Repair> {
    let mut result = left.clone();
    let mut work = 0i32;
    let mut material_cost = 0u8;
    let base = repair_cost_of(left) + right.map(repair_cost_of).unwrap_or(0);

    let left_max = max_durability(left.item_id);
    let mut enchantments = enchantments_of(left);

    if let Some(right) = right {
        let from_book = right.item_id == items::BOOK && !enchantments_of(right).is_empty();
        let repairs_by_material =
            left_max.is_some() && repairs_with(left.item_id) == Some(right.item_id);

        if repairs_by_material {
            let max = left_max? as i32;
            let mut per_unit = result.metadata.min((max / 4) as i16) as i32;

            if per_unit <= 0 {
                return None;
            }
            let mut used = 0u8;
            while per_unit > 0 && used < right.count {
                result.metadata -= per_unit as i16;
                used += 1;
                work += 1;
                per_unit = result.metadata.min((max / 4) as i16) as i32;
            }
            material_cost = used;
        } else {
            if !from_book {
                if left.item_id != right.item_id || left_max.is_none() {
                    return None;
                }
                if let Some(max) = left_max {
                    let left_left = (max - left.metadata) as i32;
                    let right_left = (max - right.metadata) as i32;
                    let gained = right_left + (max as i32) * 12 / 100;
                    let repaired = ((max as i32) - (left_left + gained)).max(0);
                    if (repaired as i16) < result.metadata {
                        result.metadata = repaired as i16;
                        work += 2;
                    }
                }
            }
            for (id, right_level) in enchantments_of(right) {
                let Some(entry) = enchantment::by_id(id) else {
                    continue;
                };
                let have = enchantments
                    .iter()
                    .find(|(have_id, _)| *have_id == id)
                    .map(|(_, level)| *level)
                    .unwrap_or(0);

                let mut level = if have == right_level {
                    right_level + 1
                } else {
                    right_level.max(have)
                };

                let mut applies =
                    creative || left.item_id == items::BOOK || can_take(entry, left.item_id);

                for (other, _) in &enchantments {
                    if *other != id && entry.conflicts_with(*other) {
                        applies = false;
                        work += 1;
                    }
                }

                if !applies {
                    continue;
                }
                level = level.min(entry.max_level);
                match enchantments.iter_mut().find(|(have_id, _)| *have_id == id) {
                    Some(existing) => existing.1 = level,
                    None => enchantments.push((id, level)),
                }
                work += enchantment_cost_per_level(entry.weight, from_book) * level as i32;
            }
        }
    }

    let rename_work = match rename {
        Some(name) if !name.trim().is_empty() => {
            let changed = display_name_of(left).as_deref() != Some(name);
            if changed {
                set_display_name(&mut result, name);
                1
            } else {
                0
            }
        }
        _ => {
            if display_name_of(left).is_some() {
                clear_display_name(&mut result);
                1
            } else {
                0
            }
        }
    };
    work += rename_work;

    let mut cost = base + work;
    if work <= 0 {
        return None;
    }
    if rename_work == work && rename_work > 0 && cost >= TOO_EXPENSIVE {
        cost = TOO_EXPENSIVE - 1;
    }
    if cost > TOO_EXPENSIVE && !creative {
        return None;
    }

    set_repair_cost(
        &mut result,
        next_repair_cost(repair_cost_of(left), right.map(repair_cost_of).unwrap_or(0)),
    );
    enchantment::set_enchantments(&mut result, &enchantments);

    Some(Repair {
        result,
        cost,
        material_cost,
    })
}

fn can_take(entry: &Enchantment, item_id: i16) -> bool {
    categories_for(item_id).contains(&entry.category)
}

pub fn display_name_of(stack: &ItemStack) -> Option<String> {
    match stack.nbt.as_ref()?.get(DISPLAY_KEY)?.get(NAME_KEY)? {
        NbtTag::String(name) => Some(name.clone()),
        _ => None,
    }
}

pub fn set_display_name(stack: &mut ItemStack, name: &str) {
    let mut tags = match stack.nbt.take() {
        Some(tags @ NbtTag::Compound(_)) => tags,
        _ => NbtTag::Compound(Vec::new()),
    };
    let mut display = match tags.get(DISPLAY_KEY) {
        Some(found @ NbtTag::Compound(_)) => found.clone(),
        _ => NbtTag::Compound(Vec::new()),
    };
    display.set(NAME_KEY, NbtTag::String(name.to_string()));
    tags.set(DISPLAY_KEY, display);
    stack.nbt = Some(tags);
}

pub fn clear_display_name(stack: &mut ItemStack) {
    let Some(tags) = stack.nbt.as_mut() else {
        return;
    };
    let Some(display) = tags.get(DISPLAY_KEY).cloned() else {
        return;
    };
    let mut display = display;
    display.remove(NAME_KEY);
    if display.is_empty_compound() {
        tags.remove(DISPLAY_KEY);
    } else {
        tags.set(DISPLAY_KEY, display);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(item_id: i16, count: u8, damage: i16) -> ItemStack {
        ItemStack {
            item_id,
            count,
            metadata: damage,
            nbt: None,
            durability: 0,
        }
    }

    fn durability(item_id: i16) -> Option<i16> {
        match item_id {
            items::DIAMOND_SWORD => Some(1561),
            items::IRON_SWORD => Some(250),
            items::DIAMOND_CHESTPLATE => Some(528),
            _ => None,
        }
    }

    fn enchanted(item_id: i16, pairs: &[(i16, u8)]) -> ItemStack {
        let mut s = stack(item_id, 1, 0);
        enchantment::set_enchantments(&mut s, pairs);
        s
    }

    fn repair(left: &ItemStack, right: Option<&ItemStack>, rename: Option<&str>) -> Option<Repair> {
        repair_output(left, right, rename, false, &durability)
    }

    #[test]
    fn nothing_to_do_gives_no_output() {
        let whole = stack(items::DIAMOND_SWORD, 1, 0);
        assert!(repair(&whole, None, None).is_none(), "an item on its own");
        assert!(
            repair(&whole, Some(&stack(items::DIAMOND, 1, 0)), None).is_none(),
            "a whole item cannot be repaired further"
        );
    }

    #[test]
    fn material_repair_mends_a_quarter_per_unit() {
        let worn = stack(items::DIAMOND_SWORD, 1, 1400);
        let diamonds = stack(items::DIAMOND, 3, 0);

        let got = repair(&worn, Some(&diamonds), None).expect("repairable");

        assert_eq!(got.result.metadata, 1400 - 390 * 3);
        assert_eq!(got.material_cost, 3, "three diamonds consumed");
        assert_eq!(got.cost, 3, "a level each");

        let nearly = stack(items::DIAMOND_SWORD, 1, 1000);
        let got = repair(&nearly, Some(&diamonds), None).expect("repairable");
        assert_eq!(got.result.metadata, 0, "390, 390, then the last 220");
        assert_eq!(got.material_cost, 3);
    }

    #[test]
    fn material_repair_stops_once_the_item_is_whole() {
        let barely = stack(items::DIAMOND_SWORD, 1, 100);
        let plenty = stack(items::DIAMOND, 64, 0);

        let got = repair(&barely, Some(&plenty), None).expect("repairable");

        assert_eq!(got.result.metadata, 0, "fully mended");
        assert_eq!(got.material_cost, 1, "one diamond was enough");
    }

    #[test]
    fn the_wrong_material_is_refused() {
        let worn = stack(items::DIAMOND_SWORD, 1, 500);
        assert!(repair(&worn, Some(&stack(items::IRON_INGOT, 1, 0)), None).is_none());
    }

    #[test]
    fn combining_two_of_a_kind_adds_a_twelve_percent_bonus() {
        let a = stack(items::DIAMOND_SWORD, 1, 1000);
        let b = stack(items::DIAMOND_SWORD, 1, 1000);

        let got = repair(&a, Some(&b), None).expect("combinable");

        let expected = 1561 - (561 + 561 + 187);
        assert_eq!(got.result.metadata, expected.max(0) as i16);
        assert_eq!(got.cost, 2, "combining costs two");
    }

    #[test]
    fn two_different_items_are_refused() {
        let sword = stack(items::DIAMOND_SWORD, 1, 100);
        let chest = stack(items::DIAMOND_CHESTPLATE, 1, 100);
        assert!(repair(&sword, Some(&chest), None).is_none());
    }

    #[test]
    fn enchantment_cost_follows_weight() {
        assert_eq!(enchantment_cost_per_level(10, false), 1);
        assert_eq!(enchantment_cost_per_level(5, false), 2);
        assert_eq!(enchantment_cost_per_level(2, false), 4);
        assert_eq!(enchantment_cost_per_level(1, false), 8);
    }

    #[test]
    fn a_book_is_half_price_but_never_free() {
        assert_eq!(enchantment_cost_per_level(1, true), 4);
        assert_eq!(enchantment_cost_per_level(2, true), 2);
        assert_eq!(enchantment_cost_per_level(5, true), 1);
        assert_eq!(enchantment_cost_per_level(10, true), 1, "floored at one");
        assert_eq!(enchantment_cost_per_level(0, true), 1, "even weightless");
    }

    #[test]
    fn matching_levels_combine_upward() {
        let a = enchanted(items::DIAMOND_SWORD, &[(enchantment::SHARPNESS, 2)]);
        let b = enchanted(items::DIAMOND_SWORD, &[(enchantment::SHARPNESS, 2)]);

        let got = repair(&a, Some(&b), None).expect("combinable");

        assert_eq!(
            enchantment::level_of(&got.result, enchantment::SHARPNESS),
            3,
            "two IIs make a III"
        );
    }

    #[test]
    fn mismatched_levels_take_the_better_one() {
        let a = enchanted(items::DIAMOND_SWORD, &[(enchantment::SHARPNESS, 1)]);
        let b = enchanted(items::DIAMOND_SWORD, &[(enchantment::SHARPNESS, 4)]);

        let got = repair(&a, Some(&b), None).expect("combinable");

        assert_eq!(
            enchantment::level_of(&got.result, enchantment::SHARPNESS),
            4
        );
    }

    #[test]
    fn a_level_never_passes_the_enchantments_maximum() {
        let a = enchanted(items::DIAMOND_SWORD, &[(enchantment::SHARPNESS, 5)]);
        let b = enchanted(items::DIAMOND_SWORD, &[(enchantment::SHARPNESS, 5)]);

        let got = repair(&a, Some(&b), None).expect("combinable");

        assert_eq!(
            enchantment::level_of(&got.result, enchantment::SHARPNESS),
            5,
            "Sharpness stops at V"
        );
    }

    #[test]
    fn a_conflicting_enchantment_costs_a_level_and_grants_nothing() {
        let sharp = enchanted(items::DIAMOND_SWORD, &[(enchantment::SHARPNESS, 1)]);
        let smite = enchanted(items::DIAMOND_SWORD, &[(enchantment::SMITE, 1)]);

        let got = repair(&sharp, Some(&smite), None).expect("the anvil still works");

        assert_eq!(enchantment::level_of(&got.result, enchantment::SMITE), 0);
        assert_eq!(
            enchantment::level_of(&got.result, enchantment::SHARPNESS),
            1
        );
        assert_eq!(got.cost, 1, "charged for the conflict alone");
    }

    #[test]
    fn prior_work_is_the_sum_of_both_inputs() {
        let mut a = enchanted(items::DIAMOND_SWORD, &[(enchantment::SHARPNESS, 1)]);
        let mut b = enchanted(items::DIAMOND_SWORD, &[(enchantment::SHARPNESS, 1)]);
        set_repair_cost(&mut a, 3);
        set_repair_cost(&mut b, 7);

        let got = repair(&a, Some(&b), None).expect("combinable");

        assert_eq!(got.cost, 3 + 7 + 2);
    }

    #[test]
    fn working_an_item_doubles_its_prior_work_and_adds_one() {
        assert_eq!(next_repair_cost(0, 0), 1);
        assert_eq!(next_repair_cost(1, 0), 3);
        assert_eq!(
            next_repair_cost(3, 7),
            15,
            "the larger of the two is doubled"
        );
    }

    #[test]
    fn a_rename_costs_exactly_one_level() {
        let sword = stack(items::DIAMOND_SWORD, 1, 0);

        let got = repair(&sword, None, Some("Gramr")).expect("renamable");

        assert_eq!(got.cost, 1, "a rename is one level, flat");
        assert_eq!(display_name_of(&got.result).as_deref(), Some("Gramr"));
    }

    #[test]
    fn renaming_to_the_same_name_is_no_work_at_all() {
        let mut named = stack(items::DIAMOND_SWORD, 1, 0);
        set_display_name(&mut named, "Gramr");

        assert!(repair(&named, None, Some("Gramr")).is_none());
    }

    #[test]
    fn clearing_a_name_costs_one_and_removes_it() {
        let mut named = stack(items::DIAMOND_SWORD, 1, 0);
        set_display_name(&mut named, "Gramr");

        let got = repair(&named, None, Some("  ")).expect("clearable");

        assert_eq!(got.cost, 1);
        assert_eq!(display_name_of(&got.result), None);
    }

    #[test]
    fn forty_levels_is_refused_but_a_rename_is_capped_instead() {
        let mut costly = stack(items::DIAMOND_SWORD, 1, 0);
        set_repair_cost(&mut costly, 50);

        let renamed = repair(&costly, None, Some("Still Fine")).expect("a rename gets through");
        assert_eq!(renamed.cost, 39, "capped just under the wall");

        let mut a = enchanted(items::DIAMOND_SWORD, &[(enchantment::SHARPNESS, 1)]);
        let b = enchanted(items::DIAMOND_SWORD, &[(enchantment::SHARPNESS, 1)]);
        set_repair_cost(&mut a, 50);
        assert!(repair(&a, Some(&b), None).is_none(), "real work is refused");
    }

    #[test]
    fn creative_is_not_stopped_by_the_wall() {
        let mut a = enchanted(items::DIAMOND_SWORD, &[(enchantment::SHARPNESS, 1)]);
        let b = enchanted(items::DIAMOND_SWORD, &[(enchantment::SHARPNESS, 1)]);
        set_repair_cost(&mut a, 50);

        assert!(
            repair_output(&a, Some(&b), None, true, &durability).is_some(),
            "creative pays no mind to the cap"
        );
    }

    #[test]
    fn a_book_applies_its_enchantments_to_a_matching_item() {
        let sword = stack(items::DIAMOND_SWORD, 1, 0);
        let book = enchanted(items::BOOK, &[(enchantment::SHARPNESS, 3)]);

        let got = repair(&sword, Some(&book), None).expect("a book applies");

        assert_eq!(
            enchantment::level_of(&got.result, enchantment::SHARPNESS),
            3
        );
        assert_eq!(got.cost, 3);
    }

    #[test]
    fn a_book_cannot_put_a_bow_enchantment_on_a_sword() {
        let sword = stack(items::DIAMOND_SWORD, 1, 0);
        let book = enchanted(items::BOOK, &[(enchantment::POWER, 1)]);

        assert!(
            repair(&sword, Some(&book), None).is_none(),
            "no work was done, so there is nothing to hand back"
        );
    }
}
