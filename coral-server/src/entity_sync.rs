pub type Encoded = (i32, i32, i32);

pub fn encode(x: f64, y: f64, z: f64) -> Encoded {
    (
        (x * 32.0).floor() as i32,
        (y * 32.0).floor() as i32,
        (z * 32.0).floor() as i32,
    )
}

pub const ARROW_SYNC_TICKS: u32 = 20;
pub const FISHING_HOOK_SYNC_TICKS: u32 = 5;
pub const SPLASH_POTION_SYNC_TICKS: u32 = 10;
pub const DROPPED_ITEM_SYNC_TICKS: u32 = 20;

pub const FORCED_SYNC_TICKS: u32 = 60;

pub const SYNC_EPSILON: i32 = 4;

pub fn needs_sync(age: u32, interval: u32, last_sent: Encoded, current: Encoded) -> bool {
    let forced = age.is_multiple_of(FORCED_SYNC_TICKS);
    if !forced && !age.is_multiple_of(interval) {
        return false;
    }
    if forced {
        return true;
    }
    moved_enough(last_sent, current)
}

pub fn moved_enough(last_sent: Encoded, current: Encoded) -> bool {
    (current.0 - last_sent.0).abs() >= SYNC_EPSILON
        || (current.1 - last_sent.1).abs() >= SYNC_EPSILON
        || (current.2 - last_sent.2).abs() >= SYNC_EPSILON
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: Encoded = (0, 0, 0);

    #[test]
    fn encoding_matches_the_wire_format() {
        assert_eq!(encode(0.0, 0.0, 0.0), (0, 0, 0));
        assert_eq!(encode(1.0, 2.0, 3.0), (32, 64, 96));
        assert_eq!(encode(0.5, 0.5, 0.5), (16, 16, 16));
        assert_eq!(encode(-0.5, -0.5, -0.5), (-16, -16, -16));
        assert_eq!(encode(-0.01, 0.0, 0.0).0, -1);
    }

    #[test]
    fn nothing_is_sent_between_the_scheduled_ticks() {
        let moved = encode(100.0, 100.0, 100.0);
        for age in 1..SPLASH_POTION_SYNC_TICKS {
            assert!(
                !needs_sync(age, SPLASH_POTION_SYNC_TICKS, ORIGIN, moved),
                "sent at tick {age}, off schedule"
            );
        }
    }

    #[test]
    fn a_moving_entity_is_corrected_on_schedule() {
        let moved = encode(10.0, 10.0, 10.0);
        for multiple in 1..6 {
            let age = SPLASH_POTION_SYNC_TICKS * multiple;
            assert!(needs_sync(age, SPLASH_POTION_SYNC_TICKS, ORIGIN, moved));
        }
    }

    #[test]
    fn a_still_entity_is_left_alone_on_its_schedule() {
        assert!(!needs_sync(
            SPLASH_POTION_SYNC_TICKS,
            SPLASH_POTION_SYNC_TICKS,
            ORIGIN,
            ORIGIN
        ));
        assert!(!needs_sync(
            ARROW_SYNC_TICKS,
            ARROW_SYNC_TICKS,
            ORIGIN,
            ORIGIN
        ));
    }

    #[test]
    fn a_still_entity_is_resynced_once_a_minute_of_ticks() {
        assert!(needs_sync(
            FORCED_SYNC_TICKS,
            SPLASH_POTION_SYNC_TICKS,
            ORIGIN,
            ORIGIN
        ));
        assert!(needs_sync(FORCED_SYNC_TICKS, 7, ORIGIN, ORIGIN));
    }

    #[test]
    fn a_movement_below_a_thirty_second_of_a_block_is_not_worth_a_packet() {
        let nudged = (SYNC_EPSILON - 1, 0, 0);
        assert!(!needs_sync(
            SPLASH_POTION_SYNC_TICKS,
            SPLASH_POTION_SYNC_TICKS,
            ORIGIN,
            nudged
        ));

        let enough = (SYNC_EPSILON, 0, 0);
        assert!(needs_sync(
            SPLASH_POTION_SYNC_TICKS,
            SPLASH_POTION_SYNC_TICKS,
            ORIGIN,
            enough
        ));
    }

    #[test]
    fn the_threshold_applies_to_each_axis_on_its_own() {
        for axis in 0..3 {
            let mut moved = ORIGIN;
            match axis {
                0 => moved.0 = SYNC_EPSILON,
                1 => moved.1 = SYNC_EPSILON,
                _ => moved.2 = SYNC_EPSILON,
            }
            assert!(moved_enough(ORIGIN, moved), "axis {axis} ignored");
        }
    }

    #[test]
    fn the_threshold_is_symmetric() {
        assert!(moved_enough(ORIGIN, (-SYNC_EPSILON, 0, 0)));
        assert!(moved_enough((SYNC_EPSILON, 0, 0), ORIGIN));
        assert!(!moved_enough(ORIGIN, (-SYNC_EPSILON + 1, 0, 0)));
    }

    #[test]
    fn tick_zero_is_not_a_correction() {
        assert!(needs_sync(0, ARROW_SYNC_TICKS, ORIGIN, ORIGIN));
    }

    #[test]
    fn an_arrow_is_corrected_a_fifth_as_often_as_a_hook() {
        let flown = encode(50.0, 50.0, 50.0);
        let hook = (1..=60)
            .filter(|age| needs_sync(*age, FISHING_HOOK_SYNC_TICKS, ORIGIN, flown))
            .count();
        let arrow = (1..=60)
            .filter(|age| needs_sync(*age, ARROW_SYNC_TICKS, ORIGIN, flown))
            .count();
        assert_eq!(hook, 12);
        assert_eq!(arrow, 3);
    }

    #[test]
    fn a_flying_arrow_costs_three_packets_a_second_instead_of_twenty() {
        let mut sent = 0;
        let mut last = ORIGIN;
        for age in 1..=20 {
            let current = encode(age as f64 * 3.0, 60.0, 0.0);
            if needs_sync(age, ARROW_SYNC_TICKS, last, current) {
                sent += 1;
                last = current;
            }
        }
        assert_eq!(sent, 1, "one correction a second for an arrow");
    }
}
