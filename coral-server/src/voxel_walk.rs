pub const MAX_BLOCKS_PER_STEP: usize = 16;
pub const SURFACE_CLEARANCE: f64 = 0.05;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crossing {
    pub block: (i32, i32, i32),
    pub t: f64,
}

pub struct VoxelWalk {
    block: (i32, i32, i32),
    step: (i32, i32, i32),
    next: (f64, f64, f64),
    delta: (f64, f64, f64),
    t: f64,
    emitted: usize,
    done: bool,
}
impl VoxelWalk {
    pub fn new(from: (f64, f64, f64), to: (f64, f64, f64)) -> Self {
        let d = (to.0 - from.0, to.1 - from.1, to.2 - from.2);
        let block = (
            from.0.floor() as i32,
            from.1.floor() as i32,
            from.2.floor() as i32,
        );

        let axis = |p: f64, d: f64, b: i32| -> (i32, f64, f64) {
            if d > 0.0 {
                (1, (f64::from(b) + 1.0 - p) / d, 1.0 / d)
            } else if d < 0.0 {
                (-1, (f64::from(b) - p) / d, -1.0 / d)
            } else {
                (0, f64::INFINITY, f64::INFINITY)
            }
        };
        let (sx, nx, dx) = axis(from.0, d.0, block.0);
        let (sy, ny, dy) = axis(from.1, d.1, block.1);
        let (sz, nz, dz) = axis(from.2, d.2, block.2);

        Self {
            block,
            step: (sx, sy, sz),
            next: (nx, ny, nz),
            delta: (dx, dy, dz),
            t: 0.0,
            emitted: 0,
            done: false,
        }
    }
}

impl Iterator for VoxelWalk {
    type Item = Crossing;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done || self.emitted >= MAX_BLOCKS_PER_STEP {
            return None;
        }
        let crossing = Crossing {
            block: self.block,
            t: self.t,
        };
        self.emitted += 1;

        let (nx, ny, nz) = self.next;
        let soonest = nx.min(ny).min(nz);
        if soonest >= 1.0 {
            self.done = true;
        } else if nx <= ny && nx <= nz {
            self.block.0 += self.step.0;
            self.t = nx;
            self.next.0 += self.delta.0;
        } else if ny <= nz {
            self.block.1 += self.step.1;
            self.t = ny;
            self.next.1 += self.delta.1;
        } else {
            self.block.2 += self.step.2;
            self.t = nz;
            self.next.2 += self.delta.2;
        }

        Some(crossing)
    }
}

pub fn point_at(from: (f64, f64, f64), to: (f64, f64, f64), t: f64) -> (f64, f64, f64) {
    (
        from.0 + (to.0 - from.0) * t,
        from.1 + (to.1 - from.1) * t,
        from.2 + (to.2 - from.2) * t,
    )
}

pub fn backed_off(
    point: (f64, f64, f64),
    from: (f64, f64, f64),
    to: (f64, f64, f64),
) -> (f64, f64, f64) {
    let d = (to.0 - from.0, to.1 - from.1, to.2 - from.2);
    let len = (d.0 * d.0 + d.1 * d.1 + d.2 * d.2).sqrt();
    if len <= f64::EPSILON {
        return point;
    }
    let back = SURFACE_CLEARANCE / len;
    (
        point.0 - d.0 * back,
        point.1 - d.1 * back,
        point.2 - d.2 * back,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(from: (f64, f64, f64), to: (f64, f64, f64)) -> Vec<(i32, i32, i32)> {
        VoxelWalk::new(from, to).map(|c| c.block).collect()
    }

    #[test]
    fn a_segment_inside_one_block_reports_only_that_block() {
        assert_eq!(blocks((0.2, 4.2, 0.2), (0.8, 4.8, 0.8)), vec![(0, 4, 0)]);
    }

    #[test]
    fn the_first_block_is_the_one_the_segment_starts_in() {
        let first = VoxelWalk::new((5.5, 70.25, -3.5), (5.5, 67.0, -3.5))
            .next()
            .unwrap();
        assert_eq!(first.block, (5, 70, -4));
        assert_eq!(first.t, 0.0);
    }

    #[test]
    fn a_downward_step_crosses_every_block_on_the_way() {
        assert_eq!(
            blocks((0.3, 5.5, 0.5), (0.3, 2.5, 0.5)),
            vec![(0, 5, 0), (0, 4, 0), (0, 3, 0), (0, 2, 0)]
        );
    }

    #[test]
    fn a_thin_wall_is_not_passed_through() {
        let crossed = blocks((2.5, 4.5, 0.5), (6.5, 4.5, 0.5));
        assert!(crossed.contains(&(4, 4, 0)), "{crossed:?}");
    }

    #[test]
    fn a_diagonal_step_crosses_both_axes() {
        let crossed = blocks((0.5, 4.5, 0.5), (2.5, 4.5, 2.5));
        assert_eq!(crossed.first(), Some(&(0, 4, 0)));
        assert_eq!(crossed.last(), Some(&(2, 4, 2)));
        for pair in crossed.windows(2) {
            let d = (
                (pair[1].0 - pair[0].0).abs(),
                (pair[1].1 - pair[0].1).abs(),
                (pair[1].2 - pair[0].2).abs(),
            );
            assert_eq!(d.0 + d.1 + d.2, 1, "{pair:?}");
        }
    }

    #[test]
    fn the_crossing_point_lands_on_the_block_face() {
        let from = (0.3, 5.5, 0.5);
        let to = (0.3, 2.5, 0.5);
        let entry = VoxelWalk::new(from, to)
            .find(|c| c.block == (0, 3, 0))
            .unwrap();
        let p = point_at(from, to, entry.t);
        assert!((p.1 - 4.0).abs() < 1e-9, "{p:?}");
    }

    #[test]
    fn the_resting_point_is_clear_of_the_surface() {
        let from = (0.3, 5.5, 0.5);
        let to = (0.3, 2.5, 0.5);
        let rest = backed_off((0.3, 4.0, 0.5), from, to);
        assert!((rest.1 - 4.05).abs() < 1e-9, "{rest:?}");
        assert_eq!(rest.0, 0.3);
    }

    #[test]
    fn a_still_projectile_does_not_divide_by_zero() {
        let p = (1.0, 2.0, 3.0);
        assert_eq!(backed_off(p, p, p), p);
        assert_eq!(blocks(p, p), vec![(1, 2, 3)]);
    }

    #[test]
    fn the_walk_is_bounded() {
        let n = VoxelWalk::new((0.0, 0.0, 0.0), (1e9, 1e9, 1e9)).count();
        assert_eq!(n, MAX_BLOCKS_PER_STEP);
    }

    #[test]
    fn negative_coordinates_walk_the_same_way() {
        assert_eq!(
            blocks((-0.5, 4.5, -0.5), (-3.5, 4.5, -0.5)),
            vec![(-1, 4, -1), (-2, 4, -1), (-3, 4, -1), (-4, 4, -1)]
        );
    }
}
