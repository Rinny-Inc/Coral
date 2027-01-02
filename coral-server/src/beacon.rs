use crate::effects::EffectKind;

pub const MAX_LEVELS: u8 = 4;
pub const PROPERTY_LEVELS: i16 = 0;
pub const PROPERTY_PRIMARY: i16 = 1;
pub const PROPERTY_SECONDARY: i16 = 2;
pub const APPLY_INTERVAL_TICKS: u32 = 80;

/// THe blocks a pyramid may be built from
pub fn is_pyramid_block(block_id: u8) -> bool {
    use coral_types::ids::blocks;
    matches!(
        block_id,
        blocks::IRON_BLOCK | blocks::GOLD_BLOCK | blocks::DIAMOND_BLOCK | blocks::EMERALD_BLOCK
    )
}

/// How wide the square is at a given layer
pub fn layer_radius(layer: u8) -> i32 {
    layer as i32
}

/// WOrks out how many compelte layers sit under a beacon
pub fn pyramid_levels(
    bx: i32,
    by: i32,
    bz: i32,
    mut solid: impl FnMut(i32, i32, i32) -> bool,
) -> u8 {
    let mut levels = 0;
    for layer in 1..=MAX_LEVELS {
        let y = by - layer as i32;
        if y < 0 {
            break;
        }
        let r = layer_radius(layer);
        let complete = (-r..=r)
            .flat_map(|dx| (-r..=r).map(move |dz| (dx, dz)))
            .all(|(dx, dz)| solid(bx + dx, y, bz + dz));
        if !complete {
            break;
        }
        levels = layer;
    }
    levels
}

pub fn primary_choices(levels: u8) -> &'static [EffectKind] {
    match levels {
        0 => &[],
        1 => &[EffectKind::Speed, EffectKind::Haste],
        2 => &[
            EffectKind::Speed,
            EffectKind::Haste,
            EffectKind::Resistance,
            EffectKind::JumpBoost,
        ],
        _ => &[
            EffectKind::Speed,
            EffectKind::Haste,
            EffectKind::Resistance,
            EffectKind::JumpBoost,
            EffectKind::Strength,
        ],
    }
}

pub fn allows_primary(levels: u8, effect: EffectKind) -> bool {
    primary_choices(levels).contains(&effect)
}

pub fn allows_secondary(levels: u8, primary: EffectKind, secondary: EffectKind) -> bool {
    levels >= MAX_LEVELS
        && (secondary == EffectKind::Regeneration || secondary == primary)
        && allows_primary(levels, primary)
}

pub fn applied(
    levels: u8,
    primary: Option<EffectKind>,
    secondary: Option<EffectKind>,
) -> Vec<(EffectKind, u8)> {
    let Some(primary) = primary.filter(|e| allows_primary(levels, *e)) else {
        return vec![];
    };
    let doubled = levels >= MAX_LEVELS && secondary == Some(primary);
    let mut out = vec![(primary, u8::from(doubled))];

    if levels >= MAX_LEVELS
        && let Some(second) = secondary
        && second != primary
        && allows_secondary(levels, primary, second)
    {
        out.push((second, 0));
    }
    out
}

pub fn range(levels: u8) -> f64 {
    (levels as f64) * 10.0 + 10.0
}

pub fn duration_ticks(levels: u8) -> i32 {
    (9 + levels as i32 * 2) * 20
}

pub fn is_payment(item_id: i16) -> bool {
    use coral_types::ids::items;
    matches!(
        item_id,
        items::IRON_INGOT | items::GOLD_INGOT | items::DIAMOND | items::EMERALD
    )
}

#[cfg(test)]
mod tests {
    use coral_types::ids::blocks;

    use super::*;

    const BEACON_Y: i32 = 10;

    fn pyramid(levels: u8) -> impl FnMut(i32, i32, i32) -> bool {
        move |x, y, z| {
            let layer = BEACON_Y - y;
            if layer < 1 || layer > levels as i32 {
                return false;
            }
            x.abs() <= layer && z.abs() <= layer
        }
    }

    #[test]
    fn a_complete_pyramid_counts_its_layers() {
        for levels in 0..=MAX_LEVELS {
            assert_eq!(
                pyramid_levels(0, BEACON_Y, 0, pyramid(levels)),
                levels,
                "{levels} layers"
            );
        }
    }

    #[test]
    fn a_fifth_layer_adds_nothing() {
        assert_eq!(pyramid_levels(0, BEACON_Y, 0, pyramid(6)), MAX_LEVELS);
    }

    #[test]
    fn a_hole_anywhere_in_a_layer_stops_the_count() {
        let mut full = pyramid(4);
        let holed = |x: i32, y: i32, z: i32| {
            if (x, y, z) == (2, BEACON_Y - 2, -1) {
                return false;
            }
            full(x, y, z)
        };
        assert_eq!(
            pyramid_levels(0, BEACON_Y, 0, holed),
            1,
            "only the first layer"
        );
    }

    #[test]
    fn the_corners_of_a_layer_are_required() {
        let cross = |x: i32, y: i32, z: i32| {
            y == BEACON_Y - 1 && (x == 0 || z == 0) && x.abs() <= 1 && z.abs() <= 1
        };
        assert_eq!(pyramid_levels(0, BEACON_Y, 0, cross), 0);
    }

    #[test]
    fn a_pyramid_cannot_run_off_the_bottom_of_the_world() {
        assert_eq!(
            pyramid_levels(0, 2, 0, |_, _, _| true),
            2,
            "only y=1 and y=0"
        );
    }

    #[test]
    fn only_the_four_metal_blocks_build_one() {
        for id in [
            blocks::IRON_BLOCK,
            blocks::GOLD_BLOCK,
            blocks::DIAMOND_BLOCK,
            blocks::EMERALD_BLOCK,
        ] {
            assert!(is_pyramid_block(id), "block {id}");
        }
        for id in [blocks::STONE, blocks::COAL_BLOCK, blocks::AIR] {
            assert!(!is_pyramid_block(id), "block {id}");
        }
    }

    #[test]
    fn each_level_widens_what_may_be_chosen() {
        assert!(primary_choices(0).is_empty());
        assert_eq!(primary_choices(1).len(), 2, "speed and haste");
        assert_eq!(primary_choices(2).len(), 4);
        assert_eq!(primary_choices(3).len(), 5, "strength arrives");
        assert_eq!(
            primary_choices(4).len(),
            5,
            "a full pyramid adds the secondary slot, not another primary"
        );

        assert!(!allows_primary(1, EffectKind::Strength));
        assert!(allows_primary(3, EffectKind::Strength));
        assert!(
            !allows_primary(4, EffectKind::FireResistance),
            "never offered"
        );
    }

    #[test]
    fn the_secondary_slot_needs_a_full_pyramid() {
        assert!(!allows_secondary(
            3,
            EffectKind::Speed,
            EffectKind::Regeneration
        ));
        assert!(allows_secondary(
            4,
            EffectKind::Speed,
            EffectKind::Regeneration
        ));
        assert!(
            allows_secondary(4, EffectKind::Speed, EffectKind::Speed),
            "or the primary again"
        );
        assert!(
            !allows_secondary(4, EffectKind::Speed, EffectKind::Haste),
            "but not a different second effect"
        );
    }

    #[test]
    fn choosing_the_primary_twice_strengthens_it() {
        assert_eq!(
            applied(4, Some(EffectKind::Speed), Some(EffectKind::Speed)),
            vec![(EffectKind::Speed, 1)]
        );
        assert_eq!(
            applied(4, Some(EffectKind::Speed), Some(EffectKind::Regeneration)),
            vec![(EffectKind::Speed, 0), (EffectKind::Regeneration, 0)]
        );
        assert_eq!(
            applied(3, Some(EffectKind::Speed), Some(EffectKind::Speed)),
            vec![(EffectKind::Speed, 0)],
            "three layers cannot strengthen anything"
        );
    }

    #[test]
    fn a_beacon_with_no_pyramid_grants_nothing() {
        assert!(applied(0, Some(EffectKind::Speed), None).is_empty());
        assert!(applied(2, None, None).is_empty());
        assert!(
            applied(1, Some(EffectKind::Strength), None).is_empty(),
            "and refuses an effect its level never offered"
        );
    }

    #[test]
    fn range_and_duration_grow_with_the_pyramid() {
        assert_eq!(range(1), 20.0);
        assert_eq!(range(4), 50.0);
        assert_eq!(duration_ticks(1), 220);
        assert_eq!(duration_ticks(4), 340);
        assert!(
            duration_ticks(1) > APPLY_INTERVAL_TICKS as i32,
            "an effect must outlast the gap between applications"
        );
    }

    #[test]
    fn only_the_four_valuables_pay_for_a_beacon() {
        use coral_types::ids::items;
        for id in [
            items::IRON_INGOT,
            items::GOLD_INGOT,
            items::DIAMOND,
            items::EMERALD,
        ] {
            assert!(is_payment(id), "item {id}");
        }
        assert!(!is_payment(items::GOLD_NUGGET));
        assert!(!is_payment(items::IRON_BLOCK));
    }
}
