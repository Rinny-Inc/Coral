pub const GRAVITY: f64 = 0.04;
pub const AIR_DRAG: f64 = 0.98;
pub const GROUND_FRICTION: f64 = 0.6 * AIR_DRAG;
pub const GROUND_BOUNCE: f64 = -0.5;
pub const REST_SPEED: f64 = 0.003;
pub const HALF_WIDTH: f64 = 0.125;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ItemMotion {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub vx: f64,
    pub vy: f64,
    pub vz: f64,
    pub on_ground: bool,
}
impl ItemMotion {
    pub fn new(x: f64, y: f64, z: f64, vx: f64, vy: f64, vz: f64) -> Self {
        Self {
            x,
            y,
            z,
            vx,
            vy,
            vz,
            on_ground: false,
        }
    }

    pub fn at_rest(&self) -> bool {
        self.on_ground
            && self.vx.abs() < REST_SPEED
            && self.vy.abs() < REST_SPEED
            && self.vz.abs() < REST_SPEED
    }
}

pub fn step<F>(item: &ItemMotion, solid_at: F) -> ItemMotion
where
    F: Fn(i32, i32, i32) -> bool,
{
    let mut next = *item;
    next.vy -= GRAVITY;

    // Vertical first so landing is known before horizontal drag
    let mut landed = false;
    let target_y = next.y + next.vy;
    if next.vy < 0.0 {
        let feet = target_y.floor() as i32;
        if solid_at(next.x.floor() as i32, feet, next.z.floor() as i32) {
            next.y = (feet + 1) as f64;
            landed = true;
            next.vy = 0.0;
        } else {
            next.y = target_y;
        }
    } else {
        let head = (target_y + HALF_WIDTH * 2.0).floor() as i32;
        if solid_at(next.x.floor() as i32, head, next.z.floor() as i32) {
            next.vy = 0.0;
        } else {
            next.y = target_y;
        }
    }

    let blocked =
        |x: f64, z: f64| solid_at(x.floor() as i32, next.y.floor() as i32, z.floor() as i32);
    let target_x = next.x + next.vx;
    if blocked(target_x, next.z) {
        next.vx = 0.0;
    } else {
        next.x = target_x;
    }
    let target_z = next.z + next.vz;
    if blocked(next.x, target_z) {
        next.vz = 0.0;
    } else {
        next.z = target_z;
    }

    next.on_ground = landed
        || item.on_ground && next.vy <= 0.0 && {
            let feet = (next.y - 0.01).floor() as i32;
            solid_at(next.x.floor() as i32, feet, next.z.floor() as i32)
        };
    let horizontal = if next.on_ground {
        GROUND_FRICTION
    } else {
        AIR_DRAG
    };
    next.vx *= horizontal;
    next.vz *= horizontal;
    next.vy *= AIR_DRAG;
    if next.on_ground {
        next.vy *= GROUND_BOUNCE;
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floor_at_63(_x: i32, y: i32, _z: i32) -> bool {
        y <= 63
    }

    fn open_air(_x: i32, _y: i32, _z: i32) -> bool {
        false
    }

    fn settle(mut item: ItemMotion, ticks: u32) -> ItemMotion {
        for _ in 0..ticks {
            item = step(&item, floor_at_63);
        }
        item
    }

    #[test]
    fn a_drop_in_mid_air_falls() {
        let item = ItemMotion::new(0.5, 70.0, 0.5, 0.0, 0.0, 0.0);
        let after = step(&item, open_air);
        assert!(after.y < 70.0, "it should have moved down");
        assert_eq!(after.y, 70.0 - GRAVITY);
        assert!(!after.on_ground);
    }

    #[test]
    fn a_fall_accelerates() {
        let mut item = ItemMotion::new(0.5, 70.0, 0.5, 0.0, 0.0, 0.0);
        let mut speeds = Vec::new();
        for _ in 0..5 {
            item = step(&item, open_air);
            speeds.push(item.vy);
        }
        for pair in speeds.windows(2) {
            assert!(pair[1] < pair[0], "should accelerate: {speeds:?}");
        }
    }

    #[test]
    fn a_drop_from_height_comes_to_rest_on_the_floor() {
        let item = settle(ItemMotion::new(0.5, 70.0, 0.5, 0.0, 0.0, 0.0), 200);
        assert_eq!(item.y, 64.0, "it should sit on top of the floor block");
        assert!(item.on_ground);
        assert!(item.at_rest(), "it should have settled: {item:?}");
    }

    #[test]
    fn a_drop_already_on_the_floor_stays_put() {
        let item = settle(ItemMotion::new(0.5, 64.0, 0.5, 0.0, 0.0, 0.0), 60);
        assert_eq!(item.y, 64.0);
        assert!(item.at_rest());
    }

    #[test]
    fn a_thrown_item_travels_then_stops() {
        let thrown = ItemMotion::new(0.5, 65.0, 0.5, 0.3, 0.1, 0.0);
        let after = settle(thrown, 200);
        assert!(after.x > 1.0, "it should have carried forward: {}", after.x);
        assert!(after.at_rest(), "it should settle: {after:?}");
        assert!(after.x < 6.0, "it slid too far: {}", after.x);
    }

    #[test]
    fn landing_stops_the_fall_dead() {
        let mut item = ItemMotion::new(0.5, 66.0, 0.5, 0.0, 0.0, 0.0);
        for _ in 0..40 {
            let before = item.y;
            item = step(&item, floor_at_63);
            if item.y == 64.0 && before > 64.0 {
                assert_eq!(item.vy, 0.0, "the fall should be spent");
                return;
            }
        }
        panic!("it never landed");
    }

    #[test]
    fn an_item_pressed_against_a_wall_does_not_pass_through_it() {
        let wall = |x: i32, _y: i32, _z: i32| x >= 1;
        let item = ItemMotion::new(0.5, 70.0, 0.5, 0.5, 0.0, 0.0);
        let after = step(&item, wall);
        assert!(after.x < 1.0, "it should not enter the wall: {}", after.x);
        assert_eq!(after.vx, 0.0, "and should lose that speed");
    }

    #[test]
    fn an_item_under_a_ceiling_does_not_rise_through_it() {
        let ceiling = |_x: i32, y: i32, _z: i32| y >= 71;
        let item = ItemMotion::new(0.5, 70.5, 0.5, 0.0, 0.5, 0.0);
        let after = step(&item, ceiling);
        assert!(after.y <= 70.9, "it should stay under: {}", after.y);
    }

    #[test]
    fn resting_is_not_claimed_while_still_moving() {
        let sliding = ItemMotion {
            on_ground: true,
            vx: 0.2,
            ..ItemMotion::new(0.5, 64.0, 0.5, 0.0, 0.0, 0.0)
        };
        assert!(!sliding.at_rest());
        let falling = ItemMotion::new(0.5, 70.0, 0.5, 0.0, 0.0, 0.0);
        assert!(!falling.at_rest(), "mid-air is never at rest");
    }
}
