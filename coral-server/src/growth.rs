use coral_types::ids::blocks;

pub const CROP_RIPE: u8 = 7;
pub const FARMLAND_WET: u8 = 7;
pub const FARMLAND_WATER_REACH: i32 = 4;
pub const REED_MAX_HEIGHT: i32 = 3;

pub fn is_crop(block_id: u8) -> bool {
    matches!(block_id, blocks::WHEAT | blocks::CARROTS | blocks::POTATOES)
}

#[derive(Debug, Clone, Copy)]
pub struct CropSurroundings {
    pub soil: [[(u8, u8); 3]; 3],
    pub same_west: bool,
    pub same_east: bool,
    pub same_north: bool,
    pub same_south: bool,
    pub same_diagonal: bool,
}

pub fn crop_growth_chance(around: &CropSurroundings) -> f32 {
    let mut chance = 1.0_f32;

    for (dx, row) in around.soil.iter().enumerate() {
        for (dz, (id, metadata)) in row.iter().enumerate() {
            let mut contribution = 0.0_f32;
            if *id == blocks::FARMLAND {
                contribution = if *metadata > 0 { 3.0 } else { 1.0 };
            }
            if dx != 1 || dz != 1 {
                contribution /= 4.0;
            }
            chance += contribution;
        }
    }

    let crowded_on_x = around.same_west || around.same_east;
    let crowded_on_z = around.same_north || around.same_south;
    if (crowded_on_x && crowded_on_z) || around.same_diagonal {
        chance /= 2.0;
    }

    chance
}

pub fn crop_growth_roll(chance: f32) -> u32 {
    ((25.0 / chance) as u32).saturating_add(1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FarmlandOutcome {
    Unchanged,
    Moisture(u8),
    RevertToDirt,
}

pub fn farmland_outcome(moisture: u8, near_water: bool, has_crop: bool) -> FarmlandOutcome {
    if near_water {
        if moisture < FARMLAND_WET {
            return FarmlandOutcome::Moisture(FARMLAND_WET);
        }
        return FarmlandOutcome::Unchanged;
    }
    if moisture > 0 {
        return FarmlandOutcome::Moisture(moisture - 1);
    }

    if has_crop {
        FarmlandOutcome::Unchanged
    } else {
        FarmlandOutcome::RevertToDirt
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReedOutcome {
    Unchanged,
    Age(u8),
    GrowUpward,
}

pub fn reed_outcome(age: u8, height_below: i32, air_above: bool) -> ReedOutcome {
    if !air_above || height_below >= REED_MAX_HEIGHT {
        return ReedOutcome::Unchanged;
    }
    if age >= 15 {
        ReedOutcome::GrowUpward
    } else {
        ReedOutcome::Age(age + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn soil_of(id: u8, metadata: u8) -> [[(u8, u8); 3]; 3] {
        [[(id, metadata); 3]; 3]
    }

    fn alone(soil: [[(u8, u8); 3]; 3]) -> CropSurroundings {
        CropSurroundings {
            soil,
            same_west: false,
            same_east: false,
            same_north: false,
            same_south: false,
            same_diagonal: false,
        }
    }

    #[test]
    fn a_crop_on_bare_stone_grows_at_the_base_rate() {
        let around = alone(soil_of(blocks::STONE, 0));
        assert_eq!(crop_growth_chance(&around), 1.0);
        assert_eq!(crop_growth_roll(1.0), 26);
    }

    #[test]
    fn dry_farmland_underneath_doubles_the_rate() {
        let around = alone(soil_of(blocks::FARMLAND, 0));
        assert_eq!(crop_growth_chance(&around), 4.0);
    }

    #[test]
    fn wet_farmland_is_worth_three_times_dry() {
        let dry = crop_growth_chance(&alone(soil_of(blocks::FARMLAND, 0)));
        let wet = crop_growth_chance(&alone(soil_of(blocks::FARMLAND, FARMLAND_WET)));
        assert_eq!(wet, 10.0);
        assert!(wet > dry);
    }

    #[test]
    fn the_block_directly_underneath_counts_four_times_as_much() {
        let mut soil = soil_of(blocks::STONE, 0);
        soil[1][1] = (blocks::FARMLAND, 0);
        let under = crop_growth_chance(&alone(soil));

        let mut soil = soil_of(blocks::STONE, 0);
        soil[0][0] = (blocks::FARMLAND, 0);
        let beside = crop_growth_chance(&alone(soil));

        assert_eq!(under - 1.0, 1.0);
        assert_eq!(beside - 1.0, 0.25);
    }

    #[test]
    fn crowding_on_both_axes_halves_the_rate() {
        let soil = soil_of(blocks::FARMLAND, FARMLAND_WET);
        let spacious = crop_growth_chance(&alone(soil));

        let crowded = CropSurroundings {
            soil,
            same_west: true,
            same_east: false,
            same_north: true,
            same_south: false,
            same_diagonal: false,
        };
        assert_eq!(crop_growth_chance(&crowded), spacious / 2.0);
    }

    #[test]
    fn a_row_on_one_axis_is_not_penalised() {
        let soil = soil_of(blocks::FARMLAND, FARMLAND_WET);
        let row = CropSurroundings {
            soil,
            same_west: true,
            same_east: true,
            same_north: false,
            same_south: false,
            same_diagonal: false,
        };
        assert_eq!(crop_growth_chance(&row), crop_growth_chance(&alone(soil)));
    }

    #[test]
    fn a_diagonal_neighbour_halves_the_rate_on_its_own() {
        let soil = soil_of(blocks::FARMLAND, FARMLAND_WET);
        let diagonal = CropSurroundings {
            soil,
            same_diagonal: true,
            ..alone(soil)
        };
        assert_eq!(
            crop_growth_chance(&diagonal),
            crop_growth_chance(&alone(soil)) / 2.0
        );
    }

    #[test]
    fn a_better_spot_always_means_a_shorter_roll() {
        let mut previous = u32::MAX;
        for chance in [1.0, 2.0, 4.0, 10.0] {
            let roll = crop_growth_roll(chance);
            assert!(roll < previous, "chance {chance} did not help");
            previous = roll;
        }
        assert!(crop_growth_roll(10.0) >= 2);
    }

    #[test]
    fn a_growth_roll_is_never_zero() {
        for chance in [0.001, 1.0, 100.0, 1e9] {
            assert!(crop_growth_roll(chance) >= 1, "chance {chance}");
        }
    }

    #[test]
    fn water_nearby_soaks_farmland_immediately() {
        assert_eq!(
            farmland_outcome(0, true, false),
            FarmlandOutcome::Moisture(FARMLAND_WET)
        );
        assert_eq!(
            farmland_outcome(FARMLAND_WET, true, false),
            FarmlandOutcome::Unchanged
        );
    }

    #[test]
    fn farmland_dries_a_point_at_a_time() {
        assert_eq!(
            farmland_outcome(7, false, false),
            FarmlandOutcome::Moisture(6)
        );
        assert_eq!(
            farmland_outcome(1, false, false),
            FarmlandOutcome::Moisture(0)
        );
    }

    #[test]
    fn dry_farmland_with_a_crop_on_it_stays_farmland() {
        assert_eq!(farmland_outcome(0, false, true), FarmlandOutcome::Unchanged);
    }

    #[test]
    fn dry_bare_farmland_reverts_to_dirt() {
        assert_eq!(
            farmland_outcome(0, false, false),
            FarmlandOutcome::RevertToDirt
        );
    }

    #[test]
    fn farmland_always_ends_somewhere_sensible() {
        for moisture in 0..=FARMLAND_WET {
            for near_water in [false, true] {
                for has_crop in [false, true] {
                    match farmland_outcome(moisture, near_water, has_crop) {
                        FarmlandOutcome::Moisture(m) => {
                            assert!(m <= FARMLAND_WET, "moisture {m} out of range")
                        }
                        FarmlandOutcome::RevertToDirt => {
                            assert!(!near_water && moisture == 0 && !has_crop)
                        }
                        FarmlandOutcome::Unchanged => {}
                    }
                }
            }
        }
    }

    #[test]
    fn a_young_stalk_ages() {
        assert_eq!(reed_outcome(0, 1, true), ReedOutcome::Age(1));
        assert_eq!(reed_outcome(14, 1, true), ReedOutcome::Age(15));
    }

    #[test]
    fn a_ripe_stalk_grows_upward() {
        assert_eq!(reed_outcome(15, 1, true), ReedOutcome::GrowUpward);
    }

    #[test]
    fn a_stalk_at_full_height_stops() {
        assert_eq!(
            reed_outcome(15, REED_MAX_HEIGHT, true),
            ReedOutcome::Unchanged
        );
        assert_eq!(
            reed_outcome(0, REED_MAX_HEIGHT, true),
            ReedOutcome::Unchanged
        );
    }

    #[test]
    fn a_stalk_with_something_above_it_stops() {
        assert_eq!(reed_outcome(15, 1, false), ReedOutcome::Unchanged);
    }

    #[test]
    fn the_crops_are_the_three_that_grow_in_stages() {
        for id in [blocks::WHEAT, blocks::CARROTS, blocks::POTATOES] {
            assert!(is_crop(id), "block {id}");
        }
        for id in [blocks::FARMLAND, blocks::REEDS, blocks::DIRT] {
            assert!(!is_crop(id), "block {id}");
        }
    }
}
