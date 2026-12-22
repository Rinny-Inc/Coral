use coral_protocol::packets::play::inventory::ItemStack;
use coral_types::{Fishable, ids::items};

pub const MIN_BITE_TICKS: i32 = 100;
pub const MAX_BITE_TICKS: i32 = 900;

pub const FISH: &[Fishable] = &[
    (items::FISH, 0, 60),
    (items::FISH, 1, 25),
    (items::FISH, 2, 2),
    (items::FISH, 3, 13),
];
pub const JUNK: &[Fishable] = &[
    (items::LEATHER_BOOTS, 0, 10),
    (items::LEATHER, 0, 10),
    (items::BONE, 0, 10),
    (items::POTION, 0, 10),
    (items::STRING, 0, 5),
    (items::FISHING_ROD, 0, 2),
    (items::BOWL, 0, 10),
    (items::STICK, 0, 5),
    (items::DYE, 0, 1),
    (items::TRIPWIRE_HOOK, 0, 10),
    (items::ROTTEN_FLESH, 0, 10),
];
pub const TREASURE: &[Fishable] = &[
    (items::WATERLILY, 0, 1),
    (items::NAME_TAG, 0, 1),
    (items::SADDLE, 0, 1),
    (items::BOW, 0, 1),
    (items::FISHING_ROD, 0, 1),
    (items::BOOK, 0, 1),
];

pub fn bite_delay(roll: i32, lure: u8) -> i32 {
    (roll - lure as i32 * 20 * 5).max(0)
}

pub fn catchable_ticks(roll: i32) -> i32 {
    roll.clamp(10, 30)
}

pub fn catch_experience(roll: i32) -> i32 {
    roll.rem_euclid(6) + 1
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Catch {
    Junk,
    Treasure,
    Fish,
}

pub fn catch_pool(roll: f32, luck: u8, lure: u8) -> Catch {
    let junk = (0.1 - luck as f32 * 0.025 - lure as f32 * 0.01).clamp(0.0, 1.0);
    let treasure = (0.05 + luck as f32 * 0.01 - lure as f32 * 0.01).clamp(0.0, 1.0);

    if roll < junk {
        Catch::Junk
    } else if roll - junk < treasure {
        Catch::Treasure
    } else {
        Catch::Fish
    }
}

pub fn pool_for(catch: Catch) -> &'static [Fishable] {
    match catch {
        Catch::Junk => JUNK,
        Catch::Treasure => TREASURE,
        Catch::Fish => FISH,
    }
}

pub fn total_weight(pool: &[Fishable]) -> u32 {
    pool.iter().map(|(_, _, weight)| weight).sum()
}

pub fn weighted_pick(pool: &[Fishable], roll: u32) -> Option<Fishable> {
    let total = total_weight(pool);
    if total == 0 {
        return None;
    }
    let mut remaining = roll % total;
    for entry in pool {
        remaining = match remaining.checked_sub(entry.2) {
            Some(left) => left,
            None => return Some(*entry),
        }
    }
    pool.last().copied()
}

pub fn catch_stack(item_id: i16, metadata: i16) -> ItemStack {
    ItemStack {
        item_id,
        count: if item_id == items::DYE { 10 } else { 1 },
        metadata,
        durability: 0,
        nbt: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lure_brings_a_bite_forward_by_five_seconds_a_level() {
        assert_eq!(bite_delay(500, 0), 500);
        assert_eq!(bite_delay(500, 1), 400);
        assert_eq!(bite_delay(500, 3), 200);
    }

    #[test]
    fn a_bite_never_lands_before_the_cast() {
        assert_eq!(bite_delay(100, 3), 0, "Lure III can beat the minimum wait");
        assert!(bite_delay(MIN_BITE_TICKS, 10) >= 0);
    }

    #[test]
    fn the_window_to_reel_in_is_half_a_second_to_a_second_and_a_half() {
        assert_eq!(catchable_ticks(10), 10);
        assert_eq!(catchable_ticks(30), 30);
        assert_eq!(catchable_ticks(5), 10, "clamped up");
        assert_eq!(catchable_ticks(99), 30, "clamped down");
    }

    #[test]
    fn a_catch_is_worth_one_to_six_experience() {
        let seen: Vec<i32> = (0..6).map(catch_experience).collect();
        assert_eq!(seen, vec![1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn an_unenchanted_rod_lands_on_the_vanilla_split() {
        assert_eq!(catch_pool(0.05, 0, 0), Catch::Junk);
        assert_eq!(catch_pool(0.12, 0, 0), Catch::Treasure);
        assert_eq!(catch_pool(0.5, 0, 0), Catch::Fish);
    }

    #[test]
    fn luck_of_the_sea_trades_junk_for_treasure() {
        assert_eq!(catch_pool(0.03, 3, 0), Catch::Treasure, "no longer junk");
        assert_eq!(catch_pool(0.02, 3, 0), Catch::Junk);
    }

    #[test]
    fn lure_makes_treasure_rarer_as_well_as_junk() {
        let plain_treasure = 0.05f32;
        let with_lure = 0.05 - 3.0 * 0.01;
        assert!(with_lure < plain_treasure);

        assert_eq!(catch_pool(0.12, 0, 0), Catch::Treasure);
        assert_eq!(catch_pool(0.12, 0, 3), Catch::Fish);
    }

    #[test]
    fn the_chances_never_leave_their_range() {
        for luck in 0..=5u8 {
            for lure in 0..=5u8 {
                for roll in [0.0, 0.001, 0.5, 0.999] {
                    catch_pool(roll, luck, lure);
                }
            }
        }
        assert_eq!(catch_pool(0.0, 0, 20), Catch::Fish);
    }

    #[test]
    fn the_fish_pool_keeps_its_vanilla_weights() {
        assert_eq!(total_weight(FISH), 100);
        let mut counts = std::collections::HashMap::new();
        for roll in 0..total_weight(FISH) {
            let (_, meta, _) = weighted_pick(FISH, roll).expect("a pick for every roll");
            *counts.entry(meta).or_insert(0u32) += 1;
        }
        assert_eq!(counts[&0], 60, "cod");
        assert_eq!(counts[&1], 25, "salmon");
        assert_eq!(counts[&2], 2, "clownfish");
        assert_eq!(counts[&3], 13, "pufferfish");
    }

    #[test]
    fn every_pool_covers_every_roll_in_proportion() {
        for pool in [JUNK, TREASURE, FISH] {
            let total = total_weight(pool);
            let mut counts = std::collections::HashMap::new();
            for roll in 0..total {
                let entry = weighted_pick(pool, roll).expect("a pick");
                *counts.entry((entry.0, entry.1)).or_insert(0u32) += 1;
            }
            for entry in pool {
                assert_eq!(
                    counts.get(&(entry.0, entry.1)).copied().unwrap_or(0),
                    entry.2,
                    "item {} landed on the wrong share",
                    entry.0
                );
            }
        }
    }

    #[test]
    fn treasure_is_evenly_weighted() {
        assert_eq!(total_weight(TREASURE), 6);
        assert!(TREASURE.iter().all(|(_, _, weight)| *weight == 1));
    }

    #[test]
    fn an_empty_pool_yields_nothing() {
        assert!(weighted_pick(&[], 0).is_none());
    }

    #[test]
    fn only_the_ink_sac_comes_in_a_stack() {
        assert_eq!(catch_stack(items::DYE, 0).count, 10);
        assert_eq!(catch_stack(items::FISH, 0).count, 1);
        assert_eq!(catch_stack(items::SADDLE, 0).count, 1);
    }
}
