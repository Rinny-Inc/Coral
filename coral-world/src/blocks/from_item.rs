use coral_types::ids::{blocks, items};

use crate::blocks::hinge::DOOR_UPPER;

pub const BED_HEAD: u8 = 0x8;

pub fn block_for_item(item_id: i16) -> Option<u8> {
    if (1..=255).contains(&item_id) {
        return Some(item_id as u8);
    }

    Some(match item_id {
        items::WOODEN_DOOR => blocks::WOODEN_DOOR,
        items::IRON_DOOR => blocks::IRON_DOOR,
        items::SPRUCE_DOOR => blocks::SPRUCE_DOOR,
        items::BIRCH_DOOR => blocks::BIRCH_DOOR,
        items::JUNGLE_DOOR => blocks::JUNGLE_DOOR,
        items::ACACIA_DOOR => blocks::ACACIA_DOOR,
        items::DARK_OAK_DOOR => blocks::DARK_OAK_DOOR,

        items::BED => blocks::BED,
        items::CAKE => blocks::CAKE,
        items::REDSTONE => blocks::REDSTONE_WIRE,
        items::REPEATER => blocks::UNPOWERED_REPEATER,
        items::COMPARATOR => blocks::UNPOWERED_COMPARATOR,
        items::BREWING_STAND => blocks::BREWING_STAND,
        items::CAULDRON => blocks::CAULDRON,
        items::FLOWER_POT => blocks::FLOWER_POT,
        items::NETHER_WART => blocks::NETHER_WART,
        items::REEDS => blocks::REEDS,

        _ => return None,
    })
}

pub fn is_bed_item(item_id: i16) -> bool {
    item_id == items::BED
}

pub fn is_two_block_item(item_id: i16) -> bool {
    matches!(
        item_id,
        items::WOODEN_DOOR
            | items::IRON_DOOR
            | items::SPRUCE_DOOR
            | items::BIRCH_DOOR
            | items::JUNGLE_DOOR
            | items::ACACIA_DOOR
            | items::DARK_OAK_DOOR
    )
}

pub fn door_facing(yaw: f32) -> u8 {
    match super::yaw_to_facing(yaw) {
        super::BlockFace::North => 1,
        super::BlockFace::South => 3,
        super::BlockFace::East => 2,
        _ => 0,
    }
}

pub fn door_hinge_right(left: u8, right: u8, door_left: bool, door_right: bool) -> bool {
    if door_left && !door_right {
        return true;
    }
    right > left
}

pub fn door_halves(facing: u8, hinge_right: bool) -> (u8, u8) {
    let lower = facing & 0x3;
    let upper = DOOR_UPPER | u8::from(hinge_right);
    (lower, upper)
}

pub fn bed_facing(yaw: f32) -> u8 {
    match super::yaw_to_facing(yaw) {
        super::BlockFace::North => 0,
        super::BlockFace::East => 1,
        super::BlockFace::South => 2,
        _ => 3,
    }
}

pub fn bed_head_offset(facing: u8) -> (i32, i32) {
    match facing & 0x3 {
        0 => (0, 1),  // head to the south
        1 => (-1, 0), // west
        2 => (0, -1), // north
        _ => (1, 0),  // east
    }
}

pub fn bed_halves(facing: u8) -> (u8, u8) {
    let foot = facing & 0x3;
    (foot, foot | BED_HEAD)
}

pub fn bed_partner_offset(metadata: u8) -> (i32, i32) {
    let (dx, dz) = bed_head_offset(metadata);
    if metadata & BED_HEAD != 0 {
        (-dx, -dz)
    } else {
        (dx, dz)
    }
}

#[cfg(test)]
mod tests {
    use crate::blocks::hinge::door_partner_y;

    use super::*;

    #[test]
    fn a_block_id_is_its_own_item_id() {
        assert_eq!(block_for_item(1), Some(blocks::STONE));
        assert_eq!(block_for_item(96), Some(blocks::TRAPDOOR));
        assert_eq!(block_for_item(255), Some(255));
    }

    #[test]
    fn nothing_is_placed_by_an_empty_or_negative_slot() {
        assert_eq!(block_for_item(0), None);
        assert_eq!(block_for_item(-1), None);
    }

    #[test]
    fn every_door_item_finds_its_block() {
        for (item, block) in [
            (items::WOODEN_DOOR, blocks::WOODEN_DOOR),
            (items::IRON_DOOR, blocks::IRON_DOOR),
            (items::SPRUCE_DOOR, blocks::SPRUCE_DOOR),
            (items::BIRCH_DOOR, blocks::BIRCH_DOOR),
            (items::JUNGLE_DOOR, blocks::JUNGLE_DOOR),
            (items::ACACIA_DOOR, blocks::ACACIA_DOOR),
            (items::DARK_OAK_DOOR, blocks::DARK_OAK_DOOR),
        ] {
            assert_eq!(block_for_item(item), Some(block), "item {item}");
            assert!(is_two_block_item(item), "item {item} is two blocks tall");
        }
    }

    #[test]
    fn the_items_that_used_to_be_rejected_now_place_something() {
        for item in [
            items::BED,
            items::CAKE,
            items::REDSTONE,
            items::REPEATER,
            items::COMPARATOR,
            items::BREWING_STAND,
            items::CAULDRON,
            items::FLOWER_POT,
            items::NETHER_WART,
            items::REEDS,
        ] {
            assert!(item > 255, "item {item} was never rejected");
            assert!(block_for_item(item).is_some(), "item {item} places nothing");
        }
    }

    #[test]
    fn an_item_that_is_not_a_block_places_nothing() {
        for item in [
            items::SIGN,
            items::SKULL,
            items::BANNER,
            items::STRING,
            items::SUGAR,
            items::PUMPKIN_PIE,
            items::HOPPER_MINECART,
        ] {
            assert_eq!(block_for_item(item), None, "item {item}");
        }
    }

    #[test]
    fn only_a_door_is_two_blocks_tall() {
        for item in [items::BED, items::CAKE, items::REDSTONE, 1, 96] {
            assert!(!is_two_block_item(item), "item {item}");
        }
    }

    #[test]
    fn a_door_faces_the_way_the_placer_looked() {
        assert_eq!(door_facing(0.0), 1, "south");
        assert_eq!(door_facing(90.0), 2, "west");
        assert_eq!(door_facing(180.0), 3, "north");
        assert_eq!(door_facing(270.0), 0, "east");
    }

    #[test]
    fn every_yaw_gives_a_facing_in_range() {
        let mut yaw = -720.0f32;
        while yaw <= 720.0 {
            assert!(door_facing(yaw) < 4, "yaw {yaw}");
            yaw += 7.5;
        }
    }

    #[test]
    fn a_door_hinges_left_in_the_open() {
        assert!(!door_hinge_right(0, 0, false, false));
    }

    #[test]
    fn a_door_hinges_away_from_the_more_open_side() {
        assert!(door_hinge_right(0, 2, false, false));
        assert!(door_hinge_right(1, 2, false, false));
        assert!(!door_hinge_right(2, 0, false, false));
        assert!(!door_hinge_right(2, 2, false, false));
    }

    #[test]
    fn a_door_beside_another_hinges_to_meet_it() {
        assert!(door_hinge_right(0, 0, true, false));
        assert!(!door_hinge_right(0, 0, true, true));
        assert!(!door_hinge_right(0, 0, false, true));
    }

    #[test]
    fn the_halves_carry_their_own_bits() {
        let (lower, upper) = door_halves(2, false);
        assert_eq!(lower, 2, "facing on the lower half");
        assert_eq!(lower & 0x8, 0, "lower half is not marked upper");
        assert_eq!(upper & 0x8, 0x8, "upper half is marked");
        assert_eq!(upper & 0x1, 0, "hinge left");

        let (_, upper) = door_halves(2, true);
        assert_eq!(upper & 0x1, 1, "hinge right");
    }

    #[test]
    fn the_halves_agree_with_door_partner_y() {
        let (lower, upper) = door_halves(1, true);
        assert_eq!(door_partner_y(blocks::WOODEN_DOOR, lower, 64), Some(65));
        assert_eq!(door_partner_y(blocks::WOODEN_DOOR, upper, 65), Some(64));
    }
}

#[cfg(test)]
mod bed_tests {
    use super::*;

    #[test]
    fn the_head_points_the_way_the_placer_looked() {
        assert_eq!(bed_facing(0.0), 0, "looking south");
        assert_eq!(bed_facing(90.0), 1, "looking west");
        assert_eq!(bed_facing(180.0), 2, "looking north");
        assert_eq!(bed_facing(270.0), 3, "looking east");
    }

    #[test]
    fn the_head_offset_matches_the_facing() {
        assert_eq!(bed_head_offset(0), (0, 1));
        assert_eq!(bed_head_offset(1), (-1, 0));
        assert_eq!(bed_head_offset(2), (0, -1));
        assert_eq!(bed_head_offset(3), (1, 0));
    }

    #[test]
    fn the_halves_differ_only_by_the_head_bit() {
        for facing in 0..4 {
            let (foot, head) = bed_halves(facing);
            assert_eq!(foot & BED_HEAD, 0, "foot {facing}");
            assert_eq!(head & BED_HEAD, BED_HEAD, "head {facing}");
            assert_eq!(foot & 0x3, head & 0x3, "same facing {facing}");
        }
    }

    #[test]
    fn each_half_points_at_the_other() {
        for facing in 0..4 {
            let (foot, head) = bed_halves(facing);
            let to_head = bed_partner_offset(foot);
            let to_foot = bed_partner_offset(head);
            assert_eq!(to_head, bed_head_offset(facing), "foot {facing}");
            assert_eq!(
                (to_head.0 + to_foot.0, to_head.1 + to_foot.1),
                (0, 0),
                "the two offsets must cancel for facing {facing}"
            );
        }
    }

    #[test]
    fn a_bed_is_never_placed_occupied() {
        for facing in 0..4 {
            let (foot, head) = bed_halves(facing);
            assert_eq!(foot & 0x4, 0);
            assert_eq!(head & 0x4, 0);
        }
    }

    #[test]
    fn an_occupied_bed_still_finds_its_partner() {
        for facing in 0..4 {
            let (foot, head) = bed_halves(facing);
            assert_eq!(bed_partner_offset(foot | 0x4), bed_partner_offset(foot));
            assert_eq!(bed_partner_offset(head | 0x4), bed_partner_offset(head));
        }
    }

    #[test]
    fn only_a_bed_is_a_bed() {
        assert!(is_bed_item(items::BED));
        assert!(!is_bed_item(items::WOODEN_DOOR));
        assert!(!is_two_block_item(items::BED), "a bed is wide, not tall");
    }
}
