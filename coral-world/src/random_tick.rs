pub const DEFAULT_RANDOM_TICK_SPEED: u32 = 3;
pub const TICK_CHANCE_DENOMINATOR: u32 = 16 * 16 * 16;

pub fn ticks_randomly(block_id: u8) -> bool {
    use coral_types::ids::blocks;
    matches!(
        block_id,
        blocks::WHEAT | blocks::CARROTS | blocks::POTATOES | blocks::FARMLAND | blocks::REEDS
    )
}

#[derive(Debug, Clone)]
pub struct TickLcg {
    state: u32,
}
impl TickLcg {
    pub fn new(seed: u32) -> Self {
        Self { state: seed }
    }

    pub fn next_in_section(&mut self) -> (u8, u8, u8) {
        self.state = self.state.wrapping_mul(3).wrapping_add(1_013_904_223);
        let drawn = self.state >> 2;
        let x = (drawn & 15) as u8;
        let y = ((drawn >> 8) & 15) as u8;
        let z = ((drawn >> 16) & 15) as u8;
        (x, y, z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawn_position_is_always_inside_the_section() {
        let mut lcg = TickLcg::new(0);
        for _ in 0..20_000 {
            let (x, y, z) = lcg.next_in_section();
            assert!(x < 16 && y < 16 && z < 16, "({x}, {y}, {z}) is outside");
        }
    }

    #[test]
    fn the_generator_reaches_every_coordinate() {
        let mut lcg = TickLcg::new(1);
        let mut seen_x = [false; 16];
        let mut seen_y = [false; 16];
        let mut seen_z = [false; 16];
        for _ in 0..100_000 {
            let (x, y, z) = lcg.next_in_section();
            seen_x[x as usize] = true;
            seen_y[y as usize] = true;
            seen_z[z as usize] = true;
        }
        assert!(seen_x.iter().all(|v| *v), "some x never came up");
        assert!(seen_y.iter().all(|v| *v), "some y never came up");
        assert!(seen_z.iter().all(|v| *v), "some z never came up");
    }

    #[test]
    fn the_draws_are_roughly_even() {
        let mut lcg = TickLcg::new(12345);
        let mut counts = [0u32; 16];
        const DRAWS: u32 = 160_000;
        for _ in 0..DRAWS {
            counts[lcg.next_in_section().0 as usize] += 1;
        }
        let expected = DRAWS / 16;
        for (value, count) in counts.iter().enumerate() {
            let off = (*count as i64 - expected as i64).abs();
            assert!(
                off < expected as i64 / 2,
                "x={value} came up {count} times, expected about {expected}"
            );
        }
    }

    #[test]
    fn the_sequence_is_reproducible() {
        let first: Vec<_> = {
            let mut lcg = TickLcg::new(99);
            (0..8).map(|_| lcg.next_in_section()).collect()
        };
        let second: Vec<_> = {
            let mut lcg = TickLcg::new(99);
            (0..8).map(|_| lcg.next_in_section()).collect()
        };
        assert_eq!(first, second);
    }

    #[test]
    fn it_does_not_overflow_in_debug() {
        let mut lcg = TickLcg::new(u32::MAX);
        for _ in 0..10_000 {
            lcg.next_in_section();
        }
    }

    #[test]
    fn a_blocks_chance_of_being_ticked_matches_vanillas_draws() {
        assert_eq!(DEFAULT_RANDOM_TICK_SPEED, 3);
        assert_eq!(TICK_CHANCE_DENOMINATOR, 4096);
    }

    #[test]
    fn only_blocks_with_behaviour_tick() {
        use coral_types::ids::blocks;
        for id in [
            blocks::WHEAT,
            blocks::CARROTS,
            blocks::POTATOES,
            blocks::FARMLAND,
            blocks::REEDS,
        ] {
            assert!(ticks_randomly(id), "block {id} should tick");
        }
        for id in [blocks::STONE, blocks::DIRT, blocks::CHEST, blocks::AIR] {
            assert!(!ticks_randomly(id), "block {id} should not tick");
        }
    }
}

#[cfg(test)]
mod chance_tests {
    use super::*;

    fn due(lcg: &mut TickLcg) -> bool {
        let (x, y, z) = lcg.next_in_section();
        let roll = (x as u32) | ((y as u32) << 4) | ((z as u32) << 8);
        roll < DEFAULT_RANDOM_TICK_SPEED
    }

    #[test]
    fn a_block_is_ticked_about_three_times_in_four_thousand() {
        let mut lcg = TickLcg::new(0xDEAD_BEEF);
        const TRIALS: u32 = 8_000_000;
        let mut hits = 0u32;
        for _ in 0..TRIALS {
            if due(&mut lcg) {
                hits += 1;
            }
        }
        let expected =
            TRIALS as f64 * DEFAULT_RANDOM_TICK_SPEED as f64 / TICK_CHANCE_DENOMINATOR as f64;
        let ratio = hits as f64 / expected;
        assert!(
            (0.85..1.15).contains(&ratio),
            "{hits} hits in {TRIALS} trials, expected about {expected:.0}"
        );
    }

    #[test]
    fn the_expected_wait_is_a_couple_of_minutes_a_stage() {
        let ticks_between_draws = TICK_CHANCE_DENOMINATOR as f64 / DEFAULT_RANDOM_TICK_SPEED as f64;
        let seconds = ticks_between_draws / 20.0;
        assert!(
            (60.0..80.0).contains(&seconds),
            "{seconds} seconds between draws"
        );
    }
}
