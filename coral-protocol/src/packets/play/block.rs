use std::io::Error;

use coral_types::nbt::NbtTag;

use crate::{
    packets::{PacketIn, PacketOut, play::inventory::Slot},
    reader::Reader,
};

#[derive(Debug)]
pub struct BlockPosition {
    pub x: i32,
    pub y: u8,
    pub z: i32,
}
impl BlockPosition {
    pub fn new(x: i32, y: u8, z: i32) -> Self {
        Self { x, y, z }
    }

    pub fn from_long_checked(position: i64) -> Option<Self> {
        let y = (position >> 26) & 0xFFF;
        if !(0..=255).contains(&y) {
            return None;
        }
        Some(Self {
            x: (position >> 38) as i32,
            y: y as u8,
            z: (position << 38 >> 38) as i32,
        })
    }

    pub fn from_long(position: i64) -> Self {
        Self::from_long_checked(position).unwrap_or(Self {
            x: (position >> 38) as i32,
            y: 255,
            z: (position << 38 >> 38) as i32,
        })
    }
    pub fn to_long(&self) -> i64 {
        ((self.x as i64 & 0x3FFFFFF) << 38)
            | ((self.y as i64 & 0xFFF) << 26)
            | (self.z as i64 & 0x3FFFFFF)
    }
}

#[derive(Debug, PartialEq)]
#[repr(u8)]
pub enum DigStatus {
    StartDig,
    CancelDig,
    FinishDig,
    DropItem(bool),
    ShootOrFinishEating,
}
impl DigStatus {
    pub fn needs_reach_check(&self) -> bool {
        matches!(self, Self::StartDig | Self::FinishDig)
    }
}
impl TryFrom<u8> for DigStatus {
    type Error = u8;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::StartDig),
            1 => Ok(Self::CancelDig),
            2 => Ok(Self::FinishDig),
            3 | 4 => Ok(Self::DropItem(value == 3)),
            5 => Ok(Self::ShootOrFinishEating),
            _ => Err(value),
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[repr(u8)]
pub enum BlockFace {
    Down,
    Up,
    North,
    South,
    West,
    East,
}
impl BlockFace {
    pub fn to_placement(&self, x: i32, y: i32, z: i32) -> (i32, i32, i32) {
        match self {
            Self::Down => (x, y - 1, z),
            Self::Up => (x, y + 1, z),
            Self::North => (x, y, z - 1),
            Self::South => (x, y, z + 1),
            Self::West => (x - 1, y, z),
            Self::East => (x + 1, y, z),
        }
    }
}
impl TryFrom<u8> for BlockFace {
    type Error = u8;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Down),
            1 => Ok(Self::Up),
            2 => Ok(Self::North),
            3 => Ok(Self::South),
            4 => Ok(Self::West),
            5 => Ok(Self::East),
            _ => Err(value),
        }
    }
}

#[derive(Debug)]
pub struct PlayerDig {
    pub status: DigStatus,
    pub x: i32,
    pub y: u8,
    pub z: i32,
    pub face: Option<BlockFace>,
}

#[derive(Debug)]
pub struct PlayerBlockPlacement {
    pub x: i32,
    pub y: u8,
    pub z: i32,
    pub face: Option<BlockFace>,
    pub held_item_id: i16,
    pub held_item_count: u8,
    pub held_item_damage: i16,
    pub cursor_x: u8,
    pub cursor_y: u8,
    pub cursor_z: u8,
}

#[derive(Debug)]
pub struct HeldItemChange {
    pub slot: i16,
}

#[derive(Debug)]
pub struct BlockChange {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub block_id: i32,
    pub block_metadata: u8,
}

impl PacketIn for PlayerDig {
    const ID: i32 = 0x07;

    fn decode(buf: &mut bytes::Bytes) -> std::io::Result<Self> {
        let mut reader = Reader::new(buf);
        let status = reader.read_byte();
        let position = reader.read_long();
        let Some(BlockPosition { x, y, z }) = BlockPosition::from_long_checked(position) else {
            return Err(Error::new(
                std::io::ErrorKind::InvalidData,
                "PlayerDig is outside the world",
            ));
        };
        let face = BlockFace::try_from(reader.read_byte()).ok();
        Ok(PlayerDig {
            status: DigStatus::try_from(status).map_err(|e| {
                Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("PlayerDig hacked packet: {}", e),
                )
            })?,
            x,
            y,
            z,
            face,
        })
    }
}
impl PacketIn for PlayerBlockPlacement {
    const ID: i32 = 0x08;

    fn decode(buf: &mut bytes::Bytes) -> std::io::Result<Self> {
        let mut reader = Reader::new(buf);
        let position = reader.read_long();
        let placement = BlockPosition::from_long_checked(position);
        let face = BlockFace::try_from(reader.read_byte()).ok();
        let BlockPosition { x, y, z } = match (placement, face.is_none()) {
            (Some(p), _) => p,
            (None, true) => BlockPosition {
                x: -1,
                y: 255,
                z: -1,
            },
            (None, false) => {
                return Err(Error::new(
                    std::io::ErrorKind::InvalidData,
                    "PlayerBlockPlacement position is outside the world",
                ));
            }
        };
        let held = Slot::read_untrusted(&mut reader);
        let (cursor_x, cursor_y, cursor_z) =
            (reader.read_byte(), reader.read_byte(), reader.read_byte());
        let (held_item_id, held_item_count, held_item_damage) =
            (held.item_id, held.count, held.metadata);
        Ok(PlayerBlockPlacement {
            x,
            y,
            z,
            face,
            held_item_id,
            held_item_count,
            held_item_damage,
            cursor_x,
            cursor_y,
            cursor_z,
        })
    }
}
impl PacketIn for HeldItemChange {
    const ID: i32 = 0x09;

    fn decode(buf: &mut bytes::Bytes) -> std::io::Result<Self> {
        let mut reader = Reader::new(buf);
        let slot = reader.read_i16();
        Ok(HeldItemChange { slot })
    }
}
impl PacketOut for HeldItemChange {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x09);
        writer.write_byte(self.slot as u8);
        Ok(())
    }
}
impl PacketOut for BlockChange {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x23);

        let position = BlockPosition::new(self.x, self.y as u8, self.z);
        writer.write_block_position(position);

        writer.write_varint((self.block_id << 4) | (self.block_metadata as i32 & 0xF));
        Ok(())
    }
}

#[derive(Debug)]
pub struct BlockBreakAnimation {
    pub entity_id: i32,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub destroy_stage: u8,
}
impl PacketOut for BlockBreakAnimation {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x25);
        writer.write_varint(self.entity_id);
        let position = BlockPosition::new(self.x, self.y as u8, self.z);
        writer.write_block_position(position);
        writer.write_byte(self.destroy_stage);
        Ok(())
    }
}

#[derive(Debug)]
pub struct ItemEntityMetadata {
    pub entity_id: i32,
    pub index: u8,
    pub item_id: i16,
    pub item_count: u8,
    pub item_damage: i16,
    pub nbt: Option<NbtTag>,
}
impl ItemEntityMetadata {
    /// Index a dropped item and a thrown potion keep their stack in
    pub const ITEM_INDEX: u8 = 10;
    /// Index a firework rocket keeps its stack in
    pub const FIREWORK_INDEX: u8 = 8;
}
impl PacketOut for ItemEntityMetadata {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x1C);
        writer.write_varint(self.entity_id);
        writer.write_byte((5 << 5) | (self.index & 0x1F));
        Slot {
            item_id: self.item_id,
            count: self.item_count,
            metadata: self.item_damage,
            nbt: self.nbt.clone(),
        }
        .write(writer);
        writer.write_byte(0x7F);
        Ok(())
    }
}

#[derive(Debug)]
pub struct BlockAction {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub action_id: u8,
    pub action_param: u8,
    pub block_type: i32,
}
impl PacketOut for BlockAction {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x24);
        let pos = BlockPosition::new(self.x, self.y as u8, self.z);
        writer.write_block_position(pos);
        writer.write_byte(self.action_id);
        writer.write_byte(self.action_param);
        writer.write_varint(self.block_type);
        Ok(())
    }
}

#[cfg(test)]
mod position_tests {
    use super::*;

    fn pack(x: i64, y: i64, z: i64) -> i64 {
        ((x & 0x3FF_FFFF) << 38) | ((y & 0xFFF) << 26) | (z & 0x3FF_FFFF)
    }

    #[test]
    fn ordinary_positions_round_trip() {
        for (x, y, z) in [
            (0i64, 0i64, 0i64),
            (100, 64, -200),
            (-1, 255, -1),
            (30_000_000, 1, -30_000_000),
        ] {
            let p = BlockPosition::from_long_checked(pack(x, y, z)).expect("in range");
            assert_eq!((p.x as i64, p.y as i64, p.z as i64), (x, y, z));
        }
    }

    #[test]
    fn out_of_range_y_is_rejected_not_wrapped() {
        for y in [256i64, 263, 1000, 4095] {
            assert!(
                BlockPosition::from_long_checked(pack(0, y, 0)).is_none(),
                "y={y} was accepted"
            );
            // and the lossy form clamps up, never down
            assert_eq!(BlockPosition::from_long(pack(0, y, 0)).y, 255, "y={y}");
        }
    }

    #[test]
    fn the_air_use_sentinel_still_decodes() {
        let packed = pack(-1, -1, -1);
        assert!(BlockPosition::from_long_checked(packed).is_none());
        let p = BlockPosition::from_long(packed);
        assert_eq!((p.x, p.z), (-1, -1));
    }
}

#[cfg(test)]
mod dig_status_tests {
    use super::*;

    #[test]
    fn only_the_statuses_that_change_the_world_are_reach_checked() {
        assert!(DigStatus::StartDig.needs_reach_check());
        assert!(DigStatus::FinishDig.needs_reach_check());
    }

    #[test]
    fn the_statuses_with_no_target_are_not() {
        assert!(!DigStatus::DropItem(true).needs_reach_check());
        assert!(!DigStatus::DropItem(false).needs_reach_check());
        assert!(!DigStatus::ShootOrFinishEating.needs_reach_check());
    }

    #[test]
    fn a_cancel_is_let_through_at_any_distance() {
        assert!(!DigStatus::CancelDig.needs_reach_check());
    }
}

#[cfg(test)]
mod block_placement_decode_tests {
    use super::*;

    fn long_pos(x: i64, y: i64, z: i64) -> [u8; 8] {
        (((x & 0x3FFFFFF) << 38) | ((y & 0xFFF) << 26) | (z & 0x3FFFFFF)).to_be_bytes()
    }

    fn packet(held: &[u8], cursor: [u8; 3]) -> bytes::Bytes {
        let mut v = Vec::new();
        v.extend_from_slice(&long_pos(1, 4, 0));
        v.push(3); // south
        v.extend_from_slice(held);
        v.extend_from_slice(&cursor);
        bytes::Bytes::from(v)
    }

    #[test]
    fn the_cursor_survives_the_held_item_s_nbt_field() {
        let held = [0x00, 0x35, 0x01, 0x00, 0x00, 0x00];
        let mut buf = packet(&held, [8, 12, 4]);
        let p = PlayerBlockPlacement::decode(&mut buf).unwrap();
        assert_eq!(p.held_item_id, 53);
        assert_eq!(p.held_item_count, 1);
        assert_eq!((p.cursor_x, p.cursor_y, p.cursor_z), (8, 12, 4));
    }

    #[test]
    fn an_empty_hand_still_carries_a_cursor() {
        let mut buf = packet(&[0xFF, 0xFF], [2, 15, 9]);
        let p = PlayerBlockPlacement::decode(&mut buf).unwrap();
        assert_eq!(p.held_item_id, -1);
        assert_eq!((p.cursor_x, p.cursor_y, p.cursor_z), (2, 15, 9));
    }

    #[test]
    fn a_held_item_carrying_real_nbt_is_walked_past() {
        let held = [0x00, 0x35, 0x01, 0x00, 0x00, 0x0A, 0x00, 0x00, 0x00];
        let mut buf = packet(&held, [1, 2, 3]);
        let p = PlayerBlockPlacement::decode(&mut buf).unwrap();
        assert_eq!(p.held_item_id, 53);
        assert_eq!((p.cursor_x, p.cursor_y, p.cursor_z), (1, 2, 3));
    }
}
