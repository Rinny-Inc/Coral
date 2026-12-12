use coral_types::ids::blocks;

const HINGE_OPEN: u8 = 0x4;
pub const DOOR_UPPER: u8 = 0x8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HingeToggle {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub metadata: u8,
    pub open: bool,
}

pub fn is_hinged(block_id: u8) -> bool {
    matches!(
        block_id,
        blocks::WOODEN_DOOR
            | blocks::IRON_DOOR
            | blocks::SPRUCE_DOOR
            | blocks::BIRCH_DOOR
            | blocks::JUNGLE_DOOR
            | blocks::ACACIA_DOOR
            | blocks::DARK_OAK_DOOR
            | blocks::TRAPDOOR
            | blocks::IRON_TRAPDOOR
            | blocks::FENCE_GATE
            | blocks::SPRUCE_FENCE_GATE
            | blocks::BIRCH_FENCE_GATE
            | blocks::JUNGLE_FENCE_GATE
            | blocks::DARK_OAK_FENCE_GATE
            | blocks::ACACIA_FENCE_GATE
    )
}

pub fn is_redstone_only(block_id: u8) -> bool {
    matches!(block_id, blocks::IRON_DOOR | blocks::IRON_TRAPDOOR)
}

pub fn door_partner_y(block_id: u8, metadata: u8, y: u8) -> Option<u8> {
    if !is_door(block_id) {
        return None;
    }
    if metadata & DOOR_UPPER != 0 {
        y.checked_sub(1)
    } else {
        y.checked_add(1)
    }
}

pub fn is_door(block_id: u8) -> bool {
    matches!(
        block_id,
        blocks::WOODEN_DOOR
            | blocks::IRON_DOOR
            | blocks::SPRUCE_DOOR
            | blocks::BIRCH_DOOR
            | blocks::JUNGLE_DOOR
            | blocks::ACACIA_DOOR
            | blocks::DARK_OAK_DOOR
    )
}

fn is_fence_gate(block_id: u8) -> bool {
    matches!(
        block_id,
        blocks::FENCE_GATE
            | blocks::SPRUCE_FENCE_GATE
            | blocks::BIRCH_FENCE_GATE
            | blocks::JUNGLE_FENCE_GATE
            | blocks::DARK_OAK_FENCE_GATE
            | blocks::ACACIA_FENCE_GATE
    )
}

fn yaw_to_facing_index(yaw: f32) -> u8 {
    ((yaw / 90.0 + 0.5).floor() as i32 & 3) as u8
}

pub fn hinge_toggle(
    block_id: u8,
    clicked_metadata: u8,
    x: i32,
    y: i32,
    z: i32,
    lower_half: Option<(u8, u8)>,
    yaw: f32,
) -> Option<HingeToggle> {
    if !is_hinged(block_id) || is_redstone_only(block_id) {
        return None;
    }
    if is_door(block_id) {
        let (ty, metadata) = if clicked_metadata & DOOR_UPPER != 0 {
            let (below_id, below_meta) = lower_half?;
            if below_id != block_id {
                return None;
            }
            (y - 1, below_meta)
        } else {
            (y, clicked_metadata)
        };

        let metadata = metadata ^ HINGE_OPEN;
        return Some(HingeToggle {
            x,
            y: ty,
            z,
            metadata,
            open: metadata & HINGE_OPEN != 0,
        });
    }
    if is_fence_gate(block_id) {
        let was_open = clicked_metadata & HINGE_OPEN != 0;
        let metadata = if was_open {
            clicked_metadata & !HINGE_OPEN
        } else {
            let facing = yaw_to_facing_index(yaw);
            let mut meta = clicked_metadata;
            if meta & 3 == facing ^ 2 {
                meta = (meta & !3) | facing;
            }
            meta | HINGE_OPEN
        };

        return Some(HingeToggle {
            x,
            y,
            z,
            metadata,
            open: !was_open,
        });
    }

    let metadata = clicked_metadata ^ HINGE_OPEN;
    Some(HingeToggle {
        x,
        y,
        z,
        metadata,
        open: metadata & HINGE_OPEN != 0,
    })
}

#[cfg(test)]
mod hinge_tests {
    use coral_protocol::packets::play::block::BlockFace;

    use crate::blocks::{placement_metadata, yaw_to_facing};

    use super::*;

    fn toggle(id: u8, meta: u8) -> Option<HingeToggle> {
        hinge_toggle(id, meta, 10, 64, -3, None, 0.0)
    }

    #[test]
    fn a_closed_wooden_door_opens() {
        let t = toggle(blocks::WOODEN_DOOR, 1).unwrap();
        assert_eq!((t.x, t.y, t.z), (10, 64, -3));
        assert_eq!(t.metadata, 1 | 0x4);
        assert!(t.open);
    }

    #[test]
    fn an_open_wooden_door_closes() {
        let t = toggle(blocks::WOODEN_DOOR, 1 | 0x4).unwrap();
        assert_eq!(t.metadata, 1);
        assert!(!t.open);
    }

    #[test]
    fn the_facing_bits_survive_the_toggle() {
        for facing in 0..4u8 {
            let t = toggle(blocks::WOODEN_DOOR, facing).unwrap();
            assert_eq!(t.metadata & 3, facing, "facing {facing} changed");
        }
    }

    #[test]
    fn clicking_the_top_of_a_door_edits_the_half_below_it() {
        let t = hinge_toggle(
            blocks::WOODEN_DOOR,
            0x8 | 0x1,
            10,
            64,
            -3,
            Some((blocks::WOODEN_DOOR, 2)),
            0.0,
        )
        .unwrap();
        assert_eq!(t.y, 63, "edited the wrong half");
        assert_eq!(t.metadata, 2 | 0x4);
        assert_eq!(t.metadata & 0x8, 0);
        assert!(t.open);
    }

    #[test]
    fn an_upper_half_with_nothing_below_is_a_no_op() {
        assert!(hinge_toggle(blocks::WOODEN_DOOR, 0x8, 10, 64, -3, None, 0.0).is_none());
    }

    #[test]
    fn an_upper_half_above_a_different_block_is_a_no_op() {
        assert!(
            hinge_toggle(
                blocks::WOODEN_DOOR,
                0x8,
                10,
                64,
                -3,
                Some((blocks::STONE, 0)),
                0.0,
            )
            .is_none()
        );
    }

    #[test]
    fn an_upper_half_above_a_different_door_wood_is_a_no_op() {
        assert!(
            hinge_toggle(
                blocks::WOODEN_DOOR,
                0x8,
                10,
                64,
                -3,
                Some((blocks::SPRUCE_DOOR, 0)),
                0.0,
            )
            .is_none()
        );
    }

    #[test]
    fn every_wooden_door_opens() {
        for id in [
            blocks::WOODEN_DOOR,
            blocks::SPRUCE_DOOR,
            blocks::BIRCH_DOOR,
            blocks::JUNGLE_DOOR,
            blocks::ACACIA_DOOR,
            blocks::DARK_OAK_DOOR,
        ] {
            assert!(toggle(id, 0).is_some(), "door {id} did not open");
        }
    }

    #[test]
    fn an_iron_door_needs_redstone() {
        assert!(toggle(blocks::IRON_DOOR, 0).is_none());
        assert!(toggle(blocks::IRON_TRAPDOOR, 0).is_none());
        assert!(is_hinged(blocks::IRON_DOOR));
        assert!(is_hinged(blocks::IRON_TRAPDOOR));
    }

    #[test]
    fn a_trapdoor_toggles_in_place() {
        let t = toggle(blocks::TRAPDOOR, 0x8 | 0x2).unwrap();
        assert_eq!((t.x, t.y, t.z), (10, 64, -3));
        assert_eq!(t.metadata, 0x8 | 0x2 | 0x4);
        assert!(t.open);

        let t = toggle(blocks::TRAPDOOR, 0x8 | 0x2 | 0x4).unwrap();
        assert_eq!(t.metadata, 0x8 | 0x2);
        assert!(!t.open);
    }

    #[test]
    fn a_gate_opened_from_the_front_keeps_its_facing() {
        let t = hinge_toggle(blocks::FENCE_GATE, 0, 10, 64, -3, None, 0.0).unwrap();
        assert_eq!(t.metadata, 0x4);
        assert!(t.open);
    }

    #[test]
    fn a_gate_opened_from_behind_swings_to_face_the_player() {
        let t = hinge_toggle(blocks::FENCE_GATE, 2, 10, 64, -3, None, 0.0).unwrap();
        assert_eq!(t.metadata & 3, 0, "gate did not re-face");
        assert_eq!(t.metadata, 0x4);
    }

    #[test]
    fn a_gate_facing_sideways_is_left_alone() {
        let t = hinge_toggle(blocks::FENCE_GATE, 1, 10, 64, -3, None, 0.0).unwrap();
        assert_eq!(t.metadata, 1 | 0x4);
    }

    #[test]
    fn closing_a_gate_never_re_faces_it() {
        let t = hinge_toggle(blocks::FENCE_GATE, 2 | 0x4, 10, 64, -3, None, 0.0).unwrap();
        assert_eq!(t.metadata, 2);
        assert!(!t.open);
    }

    #[test]
    fn a_gate_keeps_its_powered_bit() {
        let t = hinge_toggle(blocks::FENCE_GATE, 1 | 0x8, 10, 64, -3, None, 0.0).unwrap();
        assert_eq!(t.metadata & 0x8, 0x8);
    }

    #[test]
    fn every_fence_gate_opens() {
        for id in [
            blocks::FENCE_GATE,
            blocks::SPRUCE_FENCE_GATE,
            blocks::BIRCH_FENCE_GATE,
            blocks::JUNGLE_FENCE_GATE,
            blocks::DARK_OAK_FENCE_GATE,
            blocks::ACACIA_FENCE_GATE,
        ] {
            let t = toggle(id, 0).expect("gate did not open");
            assert!(t.open, "gate {id} did not open");
        }
    }

    #[test]
    fn a_block_that_is_not_hinged_is_a_no_op() {
        for id in [blocks::STONE, blocks::CHEST, blocks::FENCE, blocks::AIR] {
            assert!(toggle(id, 0).is_none(), "block {id} toggled");
            assert!(!is_hinged(id));
        }
    }

    #[test]
    fn toggling_twice_returns_to_the_start() {
        for id in [blocks::WOODEN_DOOR, blocks::TRAPDOOR] {
            for meta in 0..16u8 {
                let first = hinge_toggle(id, meta, 0, 64, 0, Some((id, meta)), 0.0);
                let Some(first) = first else { continue };
                if first.y != 64 {
                    continue;
                }
                let second = hinge_toggle(id, first.metadata, 0, 64, 0, Some((id, meta)), 0.0)
                    .expect("second toggle refused");
                assert_eq!(
                    second.metadata, meta,
                    "block {id} meta {meta} did not round-trip"
                );
            }
        }
    }

    #[test]
    fn a_gate_rotates_at_most_once_however_often_it_is_worked() {
        let mut meta = 2;
        let first = hinge_toggle(blocks::FENCE_GATE, meta, 0, 64, 0, None, 0.0).unwrap();
        assert_eq!(first.metadata & 3, 0);
        meta = first.metadata;

        for cycle in 0..4 {
            let closed = hinge_toggle(blocks::FENCE_GATE, meta, 0, 64, 0, None, 0.0).unwrap();
            assert!(!closed.open, "cycle {cycle}");
            let opened =
                hinge_toggle(blocks::FENCE_GATE, closed.metadata, 0, 64, 0, None, 0.0).unwrap();
            assert!(opened.open, "cycle {cycle}");
            assert_eq!(opened.metadata, meta, "gate drifted on cycle {cycle}");
            meta = opened.metadata;
        }
    }

    #[test]
    fn the_two_yaw_helpers_stay_opposite() {
        for step in 0..72 {
            let yaw = step as f32 * 5.0 - 180.0;
            let index = yaw_to_facing_index(yaw);
            let away = match yaw_to_facing(yaw) {
                BlockFace::South => 0,
                BlockFace::West => 1,
                BlockFace::North => 2,
                BlockFace::East => 3,
                other => panic!("not horizontal: {other:?}"),
            };
            assert_eq!(index ^ 2, away, "yaw {yaw} disagrees");
        }
    }

    #[test]
    fn a_gate_is_placed_facing_the_way_the_player_looks() {
        for step in 0..72 {
            let yaw = step as f32 * 5.0 - 180.0;
            let placed = placement_metadata(blocks::FENCE_GATE, 0, BlockFace::Up, yaw, 0.5);
            assert_eq!(placed & 3, yaw_to_facing_index(yaw), "yaw {yaw}");

            let opened = hinge_toggle(blocks::FENCE_GATE, placed, 0, 64, 0, None, yaw).unwrap();
            assert_eq!(opened.metadata & 3, placed & 3, "gate turned on opening");
            assert!(opened.open);
        }
    }

    #[test]
    fn yaw_maps_to_the_vanilla_facing_order() {
        assert_eq!(yaw_to_facing_index(0.0), 0);
        assert_eq!(yaw_to_facing_index(90.0), 1);
        assert_eq!(yaw_to_facing_index(180.0), 2);
        assert_eq!(yaw_to_facing_index(-90.0), 3);
        assert_eq!(yaw_to_facing_index(270.0), 3);
        assert_eq!(yaw_to_facing_index(44.0), 0);
        assert_eq!(yaw_to_facing_index(46.0), 1);
    }
}
