use coral_types::ids::items;

use crate::items::potions::potion_effects;

fn is_set(value: i32, bit: u32) -> bool {
    value & mask(bit) != 0
}

fn mask(bit: u32) -> i32 {
    1 << (bit & 31)
}

fn brew_bit(value: i32, bit: u32, clear: bool, toggle: bool, require: bool) -> i32 {
    if require {
        if !is_set(value, bit) { 0 } else { value }
    } else if clear {
        value & !mask(bit)
    } else if toggle {
        if value & mask(bit) == 0 {
            value | mask(bit)
        } else {
            value & !mask(bit)
        }
    } else {
        value | mask(bit)
    }
}

pub fn apply_ingredient(metadata: i16, rules: &str) -> i16 {
    let mut value = metadata as i32;
    let mut bit = 0u32;
    let mut reading = false;
    let (mut toggle, mut clear, mut require) = (false, false, false);

    for c in rules.chars() {
        match c {
            '0'..='9' => {
                bit = bit * 10 + c as u32 - '0' as u32;
                reading = true;
            }
            '!' | '-' | '+' | '&' => {
                if reading {
                    value = brew_bit(value, bit, clear, toggle, require);
                    toggle = false;
                    clear = false;
                    require = false;
                    reading = false;
                    bit = 0;
                }
                match c {
                    '!' => toggle = true,
                    '-' => clear = true,
                    '&' => require = true,
                    _ => {}
                }
            }
            _ => {}
        }
    }
    if reading {
        value = brew_bit(value, bit, clear, toggle, require);
    }

    (value & 32767) as i16
}

pub fn ingredient_rules(item_id: i16, metadata: i16) -> Option<&'static str> {
    Some(match item_id {
        items::NETHER_WART => "+4",
        items::SUGAR => "-0+1-2-3&4-4+13",
        items::GHAST_TEAR => "+0-1-2-3&4-4+13",
        items::SPIDER_EYE => "-0-1+2-3&4-4+13",
        items::FERMENTED_SPIDER_EYE => "-0+3-4+13",
        items::SPECKLED_MELON => "+0-1+2-3&4-4+13",
        items::BLAZE_POWDER => "+0-1-2+3&4-4+13",
        items::MAGMA_CREAM => "+0+1-2-3&4-4+13",
        items::GOLDEN_CARROT => "-0+1+2-3+13&4-4",
        items::RABBIT_FOOT => "+0+1-2+3&4-4+13",
        items::REDSTONE => "-5+6-7",
        items::GLOWSTONE_DUST => "+5-6-7",
        items::GUNPOWDER => "+14&13-13",
        items::FISH if metadata == 3 => "+0-1+2+3+13&4-4",
        _ => return None,
    })
}

pub fn is_ingredient(item_id: i16, metadata: i16) -> bool {
    ingredient_rules(item_id, metadata).is_some()
}

pub fn is_splash(metadata: i16) -> bool {
    is_set(metadata as i32, 14)
}

pub fn brew_result(bottle: i16, ingredient_id: i16, ingredient_meta: i16) -> Option<i16> {
    let rules = ingredient_rules(ingredient_id, ingredient_meta)?;
    let result = apply_ingredient(bottle, rules);
    (result != bottle).then_some(result)
}

pub fn worth_brewing(bottle: i16, ingredient_id: i16, ingredient_meta: i16) -> bool {
    let Some(result) = brew_result(bottle, ingredient_id, ingredient_meta) else {
        return false;
    };
    let after = potion_effects(result);
    if after.is_empty() {
        return false;
    }
    if !is_splash(bottle) && is_splash(result) {
        return true;
    }
    let before = potion_effects(bottle);
    before.len() != after.len()
        || before.iter().zip(after.iter()).any(|(a, b)| {
            a.kind != b.kind || a.amplifier != b.amplifier || a.duration_ticks != b.duration_ticks
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WATER: i16 = 0;
    const AWKWARD: i16 = 16;
    const HEALING: i16 = 8197;
    const SWIFTNESS: i16 = 8194;

    #[test]
    fn nether_wart_turns_water_into_awkward() {
        assert_eq!(apply_ingredient(WATER, "+4"), AWKWARD);
    }

    #[test]
    fn an_awkward_base_takes_an_effect() {
        assert_eq!(
            brew_result(AWKWARD, items::SPECKLED_MELON, 0),
            Some(HEALING)
        );
        assert_eq!(brew_result(AWKWARD, items::SUGAR, 0), Some(SWIFTNESS));
    }

    #[test]
    fn an_effect_without_an_awkward_base_makes_an_effectless_potion() {
        assert_eq!(brew_result(WATER, items::SPECKLED_MELON, 0), Some(8192));
        assert_eq!(brew_result(WATER, items::SUGAR, 0), Some(8192));
        assert!(
            crate::items::potions::potion_effects(8192).is_empty(),
            "and it does nothing when drunk"
        );
    }

    #[test]
    fn the_stand_refuses_a_brew_that_grants_nothing() {
        assert!(!worth_brewing(WATER, items::SUGAR, 0), "no awkward base");
        assert!(worth_brewing(AWKWARD, items::SUGAR, 0), "a real potion");
        assert!(
            worth_brewing(HEALING, items::GUNPOWDER, 0),
            "made throwable"
        );
        assert!(
            !worth_brewing(AWKWARD, items::NETHER_WART, 0),
            "already awkward"
        );
    }

    #[test]
    fn glowstone_strengthens_and_redstone_extends() {
        assert_eq!(
            brew_result(HEALING, items::GLOWSTONE_DUST, 0),
            Some(HEALING | 32)
        );
        assert_eq!(
            brew_result(SWIFTNESS, items::REDSTONE, 0),
            Some(SWIFTNESS | 64)
        );
    }

    #[test]
    fn strong_and_extended_drive_each_other_out() {
        let extended = brew_result(SWIFTNESS, items::REDSTONE, 0).expect("extendable");
        let then_strong = brew_result(extended, items::GLOWSTONE_DUST, 0).expect("strengthenable");

        assert!(is_set(then_strong as i32, 5), "strong");
        assert!(!is_set(then_strong as i32, 6), "no longer extended");
    }

    #[test]
    fn gunpowder_makes_a_splash_of_a_real_potion_only() {
        let splash = brew_result(HEALING, items::GUNPOWDER, 0).expect("splashable");
        assert!(is_splash(splash));
        assert_eq!(splash, 16389, "the value a client shows for splash healing");

        assert_eq!(
            apply_ingredient(WATER, "+14&13-13"),
            0,
            "a water bottle is voided rather than thrown"
        );
    }

    #[test]
    fn an_ingredient_that_changes_nothing_is_not_a_brew() {
        assert_eq!(brew_result(AWKWARD, items::NETHER_WART, 0), None);
    }

    #[test]
    fn something_that_is_not_an_ingredient_brews_nothing() {
        assert!(brew_result(AWKWARD, items::COBBLESTONE, 0).is_none());
        assert!(!is_ingredient(items::COBBLESTONE, 0));
        assert!(is_ingredient(items::NETHER_WART, 0));
    }

    #[test]
    fn only_the_pufferfish_variant_of_fish_brews() {
        assert!(is_ingredient(items::FISH, 3));
        assert!(!is_ingredient(items::FISH, 0));
    }

    #[test]
    fn a_fermented_spider_eye_corrupts_a_finished_potion() {
        let corrupted = brew_result(HEALING, items::FERMENTED_SPIDER_EYE, 0).expect("corruptible");
        assert_ne!(corrupted, HEALING);
        assert!(is_set(corrupted as i32, 3), "the corrupting bit");
    }

    #[test]
    fn an_effectless_potion_cannot_be_made_worth_throwing() {
        let effectless = brew_result(WATER, items::SUGAR, 0).expect("a value, just no effect");
        assert!(
            !worth_brewing(effectless, items::GUNPOWDER, 0),
            "gunpowder sets the throw flag, but there is nothing to throw"
        );
        assert!(
            !worth_brewing(AWKWARD, items::GUNPOWDER, 0),
            "gunpowder voids an awkward potion back to water"
        );
    }

    #[test]
    fn the_parser_ignores_characters_it_does_not_know() {
        assert_eq!(
            apply_ingredient(AWKWARD, "+4 & !1 xyz"),
            apply_ingredient(AWKWARD, "+4&!1")
        );
        assert_eq!(apply_ingredient(AWKWARD, ""), AWKWARD);
        apply_ingredient(AWKWARD, "+99");
    }

    #[test]
    fn nothing_escapes_the_fifteen_bit_damage_value() {
        for rules in ["+14", "+13+14", "+15", "+31", "+99"] {
            let got = apply_ingredient(AWKWARD, rules);
            assert!(got >= 0, "{rules} gave {got}");
        }
        assert_eq!(apply_ingredient(0, "+15"), 0);
    }
}
