use coral_types::ids::blocks;

#[derive(Debug, Clone)]
pub struct XpOrb {
    pub entity_id: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub vy: f64,
    pub amount: i32,
    pub ticks_alive: u32,
}

pub fn xp_for_block(block_id: u8) -> i32 {
    match block_id {
        blocks::COAL_ORE => random_range(0, 2),
        blocks::LAPIS_ORE => random_range(2, 5),
        blocks::DIAMOND_ORE => random_range(3, 7),
        blocks::REDSTONE_ORE | blocks::LIT_REDSTONE_ORE => random_range(1, 5),
        blocks::EMERALD_ORE => random_range(3, 7),
        blocks::QUARTZ_ORE => random_range(2, 5),
        _ => 0,
    }
}

pub fn xp_for_mob_kill(mob_type: &str) -> i32 {
    match mob_type {
        "zombie" | "skeleton" | "spider" | "creeper" | "enderman" => random_range(5, 5),
        "cow" | "pig" | "sheep" | "chicken" => random_range(1, 3),
        _ => 0,
    }
}

fn random_range(min: i32, max: i32) -> i32 {
    if min >= max {
        return min;
    }
    min + (rand::random::<u32>() % (max - min + 1) as u32) as i32
}

pub fn xp_to_level(total_xp: i32) -> (i32, f32) {
    let mut level = 0;
    let mut xp = total_xp;

    loop {
        let needed = xp_needed_for_level(level);
        if xp < needed {
            return (level, xp as f32 / needed as f32);
        }
        xp -= needed;
        level += 1;
    }
}

pub fn xp_at_level(level: i32) -> i32 {
    (0..level.max(0)).map(xp_needed_for_level).sum()
}

pub fn spend_levels(total_xp: i32, levels: i32) -> (i32, i32, f32) {
    let (level, _) = xp_to_level(total_xp);
    let new_level = (level - levels).max(0);
    let new_total = xp_at_level(new_level);
    (new_total, new_level, 0.0)
}

pub fn xp_needed_for_level(level: i32) -> i32 {
    if level >= 30 {
        return 9 * level - 158;
    }
    if level >= 15 {
        return 5 * level - 38;
    }
    2 * level + 7
}

pub fn orb_split(amount: i32) -> i32 {
    const LADDER: [i32; 10] = [2477, 1237, 617, 307, 149, 73, 37, 17, 7, 3];
    LADDER
        .into_iter()
        .find(|step| amount >= *step)
        .unwrap_or(1)
        .min(amount.max(1))
}

#[cfg(test)]
mod orb_split_tests {
    use super::*;

    #[test]
    fn small_payouts_come_out_as_single_points() {
        for amount in 1..3 {
            assert_eq!(orb_split(amount), 1, "amount {amount}");
        }
    }

    #[test]
    fn the_ladder_steps_where_vanilla_steps() {
        assert_eq!(orb_split(3), 3);
        assert_eq!(orb_split(6), 3);
        assert_eq!(orb_split(7), 7);
        assert_eq!(orb_split(16), 7);
        assert_eq!(orb_split(17), 17);
        assert_eq!(orb_split(2477), 2477);
        assert_eq!(orb_split(100_000), 2477);
    }

    #[test]
    fn a_payout_always_breaks_down_completely() {
        for amount in 1..600 {
            let mut remaining = amount;
            let mut orbs = 0;
            while remaining > 0 {
                let orb = orb_split(remaining);
                assert!(orb >= 1, "amount {amount} produced a {orb} orb");
                assert!(
                    orb <= remaining,
                    "amount {amount} overdrew: {orb} of {remaining}"
                );
                remaining -= orb;
                orbs += 1;
                assert!(orbs < 1000, "amount {amount} did not terminate");
            }
        }
    }

    #[test]
    fn an_experience_bottle_is_three_to_eleven_points() {
        for amount in 3..=11 {
            let mut remaining = amount;
            let mut total = 0;
            while remaining > 0 {
                let orb = orb_split(remaining);
                remaining -= orb;
                total += orb;
            }
            assert_eq!(total, amount);
        }
    }
}

#[cfg(test)]
mod level_tests {
    use super::{xp_needed_for_level, xp_to_level};

    fn total_at(level: i32) -> i32 {
        (0..level).map(xp_needed_for_level).sum()
    }

    #[test]
    fn the_per_level_cost_matches_the_client() {
        assert_eq!(xp_needed_for_level(0), 7);
        assert_eq!(xp_needed_for_level(14), 35);
        assert_eq!(xp_needed_for_level(15), 37);
        assert_eq!(xp_needed_for_level(29), 107);
        assert_eq!(xp_needed_for_level(30), 112);
        assert_eq!(xp_needed_for_level(40), 202);
    }

    #[test]
    fn no_experience_is_level_zero_with_an_empty_bar() {
        assert_eq!(xp_to_level(0), (0, 0.0));
    }

    #[test]
    fn a_boundary_total_is_the_new_level_with_an_empty_bar() {
        for level in 0..60 {
            let (got_level, progress) = xp_to_level(total_at(level));
            assert_eq!(got_level, level, "total {} ", total_at(level));
            assert_eq!(progress, 0.0, "level {level} did not start empty");
        }
    }

    #[test]
    fn one_short_of_a_boundary_is_the_level_below_with_a_nearly_full_bar() {
        for level in 1..60 {
            let (got_level, progress) = xp_to_level(total_at(level) - 1);
            assert_eq!(got_level, level - 1, "one before level {level}");
            let needed = xp_needed_for_level(level - 1) as f32;
            assert_eq!(progress, (needed - 1.0) / needed, "level {level}");
        }
    }

    #[test]
    fn the_bar_never_leaves_its_range() {
        for total in 0..6000 {
            let (level, progress) = xp_to_level(total);
            assert!(level >= 0, "total {total} gave level {level}");
            assert!(
                (0.0..1.0).contains(&progress),
                "total {total} gave a bar of {progress}"
            );
        }
    }

    #[test]
    fn the_level_never_goes_backwards_as_experience_is_added() {
        let mut last = 0;
        for total in 0..6000 {
            let (level, _) = xp_to_level(total);
            assert!(
                level >= last,
                "total {total} dropped from {last} to {level}"
            );
            last = level;
        }
    }
}

#[cfg(test)]
mod spend_tests {
    use super::*;

    #[test]
    fn the_bottom_of_a_level_is_the_sum_of_the_levels_below_it() {
        assert_eq!(xp_at_level(0), 0);
        assert_eq!(xp_at_level(1), 7, "the first level costs seven");
        assert_eq!(xp_at_level(2), 7 + 9);
    }

    #[test]
    fn spending_levels_leaves_no_progress_behind() {
        let part_way = xp_at_level(30) + 5;
        let (total, level, progress) = spend_levels(part_way, 3);

        assert_eq!(level, 27);
        assert_eq!(total, xp_at_level(27));
        assert_eq!(progress, 0.0, "the five spare points are gone");
    }

    #[test]
    fn spending_more_than_is_held_stops_at_nothing() {
        let (total, level, _) = spend_levels(xp_at_level(2), 10);
        assert_eq!(level, 0);
        assert_eq!(total, 0);
    }

    #[test]
    fn spending_nothing_changes_only_the_spare_progress() {
        let (_, level, _) = spend_levels(xp_at_level(12) + 3, 0);
        assert_eq!(level, 12);
    }
}
