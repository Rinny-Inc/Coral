#[derive(Debug, Clone)]
pub struct BoundingBox {
    pub width: f64,
    pub height: f64,
}
impl BoundingBox {
    pub fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn intersects(
        &self,
        self_x: f64,
        self_y: f64,
        self_z: f64,
        other: &BoundingBox,
        other_x: f64,
        other_y: f64,
        other_z: f64,
    ) -> bool {
        let half_self = self.width / 2.0;
        let half_other = other.width / 2.0;

        let dx = (self_x - other_x).abs();
        let dy = (self_y - other_y).abs();
        let dz = (self_z - other_z).abs();

        dx < half_self + half_other
            && dy < self.height.max(other.height)
            && dz < half_self + half_other
    }

    #[allow(clippy::too_many_arguments)]
    pub fn intercepts_path(
        &self,
        box_x: f64,
        box_y: f64,
        box_z: f64,
        marging: f64,
        from: (f64, f64, f64),
        to: (f64, f64, f64),
    ) -> bool {
        self.path_entry(box_x, box_y, box_z, marging, from, to)
            .is_some()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn path_entry(
        &self,
        box_x: f64,
        box_y: f64,
        box_z: f64,
        marging: f64,
        from: (f64, f64, f64),
        to: (f64, f64, f64),
    ) -> Option<f64> {
        let half = self.width / 2.0 + marging;
        let min = (box_x - half, box_y - marging, box_z - half);
        let max = (box_x + half, box_y + self.height + marging, box_z + half);

        let mut enter = 0.0_f64;
        let mut leave = 1.0_f64;

        for axis in 0..3 {
            let (start, end, lo, hi) = match axis {
                0 => (from.0, to.0, min.0, max.0),
                1 => (from.1, to.1, min.1, max.1),
                _ => (from.2, to.2, min.2, max.2),
            };
            let delta = end - start;

            if delta == 0.0 {
                if start < lo || start > hi {
                    return None;
                }
                continue;
            }

            let mut near = (lo - start) / delta;
            let mut far = (hi - start) / delta;
            if near > far {
                std::mem::swap(&mut near, &mut far);
            }

            enter = enter.max(near);
            leave = leave.min(far);
            if enter > leave {
                return None;
            }
        }
        Some(enter)
    }

    pub fn contains(&self, box_x: f64, box_y: f64, box_z: f64, px: f64, py: f64, pz: f64) -> bool {
        let half = self.width / 2.0;
        px >= box_x - half
            && px <= box_x + half
            && py >= box_y
            && py <= box_y + self.height
            && pz >= box_z - half
            && pz <= box_z + half
    }
}

pub struct EntityBounds;
impl EntityBounds {
    pub fn player(sneaking: bool) -> BoundingBox {
        let height = if sneaking { 1.65 } else { 1.8 };
        BoundingBox::new(0.6, height)
    }

    pub fn player_eye_height(sneaking: bool, sleeping: bool) -> f64 {
        let mut height = if sleeping { 0.2 } else { 1.62 };
        if sneaking {
            height -= 0.08;
        }
        height
    }

    pub fn item() -> BoundingBox {
        BoundingBox::new(0.25, 0.25)
    }

    pub fn experience_orb() -> BoundingBox {
        BoundingBox::new(0.5, 0.5)
    }

    pub fn zombie() -> BoundingBox {
        BoundingBox::new(0.6, 1.95)
    }

    pub fn creeper() -> BoundingBox {
        BoundingBox::new(0.6, 1.7)
    }

    pub fn skeleton() -> BoundingBox {
        BoundingBox::new(0.6, 1.99)
    }

    pub fn spider() -> BoundingBox {
        BoundingBox::new(1.4, 0.9)
    }

    pub fn cow() -> BoundingBox {
        BoundingBox::new(0.9, 1.4)
    }

    pub fn pig() -> BoundingBox {
        BoundingBox::new(0.9, 0.9)
    }

    pub fn chicken() -> BoundingBox {
        BoundingBox::new(0.4, 0.7)
    }

    pub fn sheep() -> BoundingBox {
        BoundingBox::new(0.9, 1.3)
    }

    pub fn projectile() -> BoundingBox {
        BoundingBox::new(0.5, 0.5)
    }
}

#[cfg(test)]
mod intercepts_path_tests {
    use super::*;

    const MARGIN: f64 = 0.3;

    #[test]
    fn the_entry_point_is_where_the_path_meets_the_box() {
        let t = player()
            .path_entry(4.0, 0.0, 0.0, MARGIN, (0.0, 1.0, 0.0), (10.0, 1.0, 0.0))
            .unwrap();
        assert!((t - 0.34).abs() < 1e-9, "entry was {t}");
    }

    #[test]
    fn the_nearer_of_two_boxes_has_the_smaller_entry() {
        let near = player()
            .path_entry(2.0, 0.0, 0.0, MARGIN, (0.0, 1.0, 0.0), (10.0, 1.0, 0.0))
            .unwrap();
        let far = player()
            .path_entry(7.0, 0.0, 0.0, MARGIN, (0.0, 1.0, 0.0), (10.0, 1.0, 0.0))
            .unwrap();
        assert!(near < far);
    }

    #[test]
    fn a_path_that_misses_has_no_entry() {
        assert!(
            player()
                .path_entry(4.0, 0.0, 9.0, MARGIN, (0.0, 1.0, 0.0), (10.0, 1.0, 0.0))
                .is_none()
        );
    }

    #[test]
    fn a_path_starting_inside_enters_at_once() {
        let t = player()
            .path_entry(0.0, 0.0, 0.0, MARGIN, (0.0, 1.0, 0.0), (10.0, 1.0, 0.0))
            .unwrap();
        assert_eq!(t, 0.0);
    }

    #[test]
    fn the_entry_agrees_with_the_yes_or_no() {
        for z in [0.0, 0.5, 1.0, 5.0] {
            let from = (0.0, 1.0, 0.0);
            let to = (10.0, 1.0, 0.0);
            assert_eq!(
                player().intercepts_path(4.0, 0.0, z, MARGIN, from, to),
                player().path_entry(4.0, 0.0, z, MARGIN, from, to).is_some()
            );
        }
    }

    fn player() -> BoundingBox {
        EntityBounds::player(false)
    }

    fn hits(from: (f64, f64, f64), to: (f64, f64, f64)) -> bool {
        player().intercepts_path(0.0, 64.0, 0.0, MARGIN, from, to)
    }

    #[test]
    fn a_path_through_the_chest_hits() {
        assert!(hits((-5.0, 65.0, 0.0), (5.0, 65.0, 0.0)));
    }

    #[test]
    fn a_path_through_the_ankles_hits() {
        assert!(hits((-5.0, 64.1, 0.0), (5.0, 64.1, 0.0)));
    }

    #[test]
    fn a_path_over_the_head_misses() {
        assert!(!hits((-5.0, 67.0, 0.0), (5.0, 67.0, 0.0)));
    }

    #[test]
    fn a_path_under_the_feet_misses() {
        assert!(!hits((-5.0, 62.0, 0.0), (5.0, 62.0, 0.0)));
    }

    #[test]
    fn a_path_wide_of_the_shoulder_misses() {
        assert!(!hits((-5.0, 65.0, 2.0), (5.0, 65.0, 2.0)));
    }

    #[test]
    fn a_fast_step_clean_over_the_box_still_hits() {
        let from = (-1.5, 65.0, 0.0);
        let to = (1.5, 65.0, 0.0);
        assert!(!player().contains(0.0, 64.0, 0.0, from.0, from.1, from.2));
        assert!(!player().contains(0.0, 64.0, 0.0, to.0, to.1, to.2));
        assert!(hits(from, to), "the step tunnelled through");
    }

    #[test]
    fn a_path_that_stops_short_misses() {
        assert!(!hits((-5.0, 65.0, 0.0), (-2.0, 65.0, 0.0)));
    }

    #[test]
    fn a_path_that_starts_past_the_box_misses() {
        assert!(!hits((2.0, 65.0, 0.0), (5.0, 65.0, 0.0)));
    }

    #[test]
    fn a_path_ending_inside_hits() {
        assert!(hits((-5.0, 65.0, 0.0), (0.0, 65.0, 0.0)));
    }

    #[test]
    fn a_path_starting_inside_hits() {
        assert!(hits((0.0, 65.0, 0.0), (5.0, 65.0, 0.0)));
    }

    #[test]
    fn a_still_projectile_inside_the_box_hits() {
        assert!(hits((0.0, 65.0, 0.0), (0.0, 65.0, 0.0)));
    }

    #[test]
    fn a_still_projectile_outside_the_box_misses() {
        assert!(!hits((5.0, 65.0, 0.0), (5.0, 65.0, 0.0)));
        assert!(!hits((0.0, 70.0, 0.0), (0.0, 70.0, 0.0)));
    }

    #[test]
    fn the_margin_widens_the_target() {
        let grazing = ((-5.0, 65.0, 0.55), (5.0, 65.0, 0.55));
        assert!(player().intercepts_path(0.0, 64.0, 0.0, MARGIN, grazing.0, grazing.1));
        assert!(!player().intercepts_path(0.0, 64.0, 0.0, 0.0, grazing.0, grazing.1));
    }

    #[test]
    fn a_diagonal_path_through_a_corner_hits() {
        assert!(hits((-3.0, 63.0, -3.0), (3.0, 66.0, 3.0)));
    }

    #[test]
    fn a_diagonal_path_past_a_corner_misses() {
        assert!(!hits((-3.0, 63.0, -3.0), (-3.0, 70.0, 3.0)));
    }

    #[test]
    fn a_sneaking_player_is_a_smaller_target() {
        let standing = EntityBounds::player(false);
        let sneaking = EntityBounds::player(true);
        assert!(sneaking.height < standing.height);

        let path = (
            (-5.0, 64.0 + standing.height - 0.05, 0.0),
            (5.0, 64.0 + standing.height - 0.05, 0.0),
        );
        assert!(standing.intercepts_path(0.0, 64.0, 0.0, 0.0, path.0, path.1));
        assert!(!sneaking.intercepts_path(0.0, 64.0, 0.0, 0.0, path.0, path.1));
    }
}

#[cfg(test)]
mod eye_height_tests {
    use super::*;

    #[test]
    fn a_standing_player_sees_from_one_sixty_two() {
        assert_eq!(EntityBounds::player_eye_height(false, false), 1.62);
    }

    #[test]
    fn sneaking_lowers_the_eyes_by_eight_hundredths() {
        let standing = EntityBounds::player_eye_height(false, false);
        let sneaking = EntityBounds::player_eye_height(true, false);
        assert!((standing - sneaking - 0.08).abs() < 1e-12);
        assert!((sneaking - 1.54).abs() < 1e-12);
    }

    #[test]
    fn sleeping_replaces_the_height_rather_than_adjusting_it() {
        assert_eq!(EntityBounds::player_eye_height(false, true), 0.2);
        assert!((EntityBounds::player_eye_height(true, true) - 0.12).abs() < 1e-12);
    }

    #[test]
    fn the_eyes_are_below_the_top_of_the_head() {
        for sneaking in [false, true] {
            let eye = EntityBounds::player_eye_height(sneaking, false);
            let box_height = EntityBounds::player(sneaking).height;
            assert!(
                eye < box_height,
                "eyes at {eye} are not below a {box_height} box"
            );
        }
        assert!((EntityBounds::player(false).height - 1.62 - 0.18).abs() < 1e-12);
    }

    #[test]
    fn the_eyes_are_above_the_feet() {
        for sneaking in [false, true] {
            for sleeping in [false, true] {
                assert!(
                    EntityBounds::player_eye_height(sneaking, sleeping) > 0.0,
                    "sneaking {sneaking} sleeping {sleeping}"
                );
            }
        }
    }
}
