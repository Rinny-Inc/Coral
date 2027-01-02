use std::io::Error;

use crate::{
    auth::ProfileProperty,
    packets::{
        PacketIn, PacketOut,
        play::{block::BlockPosition, inventory::ItemStack},
    },
    reader::Reader,
    writer::Writer,
};

use coral_types::{ext::AngleExt, nbt::NbtTag};

#[derive(Debug)]
pub struct SpawnPlayer {
    pub entity_id: i32,
    pub uuid: uuid::Uuid,
    // pub username: String,
    pub properties: Vec<ProfileProperty>,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub current_item: i16,
}

#[derive(Debug)]
pub struct EntityTeleport {
    pub entity_id: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
}

#[derive(Debug)]
pub struct EntityRelativeMove {
    pub entity_id: i32,
    pub dx: i8,
    pub dy: i8,
    pub dz: i8,
    pub on_ground: bool,
}

#[derive(Debug)]
pub struct EntityLookAndMove {
    pub entity_id: i32,
    pub dx: i8,
    pub dy: i8,
    pub dz: i8,
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
}

#[derive(Debug)]
pub struct EntityLook {
    pub entity_id: i32,
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
}

#[derive(Debug)]
pub struct DestroyEntities {
    pub entity_ids: Vec<i32>,
}

#[derive(Debug)]
pub struct EntityHeadLook {
    pub entity_id: i32,
    pub head_yaw: f32,
}

impl PacketOut for SpawnPlayer {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x0C);
        writer.write_varint(self.entity_id);

        writer.write_uuid(&self.uuid); // 1.7 = String UUID

        // 1.7 only
        /*
        writer.write_string(&self.username);
        writer.write_varint(self.properties.len() as i32);
        for prop in &self.properties {
            writer.write_string(&prop.name);
            writer.write_string(&prop.value);
            match &prop.signature {
                Some(sig) => {
                    writer.write_bool(true);
                    writer.write_string(sig);
                }
                None => writer.write_bool(false),
            }
        }
        */

        writer.write_i32((self.x * 32.0).floor() as i32);
        writer.write_i32((self.y * 32.0).floor() as i32);
        writer.write_i32((self.z * 32.0).floor() as i32);
        writer.write_byte(self.yaw.to_byte());
        writer.write_byte(self.pitch.to_byte());
        writer.write_i16(self.current_item);
        // metadata
        writer.write_byte(0x66);
        writer.write_f32(20.0);
        writer.write_byte(0x7F);
        Ok(())
    }
}

impl PacketOut for EntityTeleport {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x18);
        writer.write_varint(self.entity_id);
        writer.write_i32((self.x * 32.0).floor() as i32);
        writer.write_i32((self.y * 32.0).floor() as i32);
        writer.write_i32((self.z * 32.0).floor() as i32);
        writer.write_byte(self.yaw.to_byte());
        writer.write_byte(self.pitch.to_byte());
        writer.write_bool(self.on_ground);
        Ok(())
    }
}

impl PacketOut for EntityRelativeMove {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x15);
        writer.write_varint(self.entity_id);
        writer.write_byte(self.dx as u8);
        writer.write_byte(self.dy as u8);
        writer.write_byte(self.dz as u8);
        writer.write_bool(self.on_ground);
        Ok(())
    }
}

impl PacketOut for EntityLookAndMove {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x17);
        writer.write_varint(self.entity_id);
        writer.write_byte(self.dx as u8);
        writer.write_byte(self.dy as u8);
        writer.write_byte(self.dz as u8);
        writer.write_byte(self.yaw.to_byte());
        writer.write_byte(self.pitch.to_byte());
        writer.write_bool(self.on_ground);
        Ok(())
    }
}

impl PacketOut for EntityLook {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x16);
        writer.write_varint(self.entity_id);
        writer.write_byte(self.yaw.to_byte());
        writer.write_byte(self.pitch.to_byte());
        writer.write_bool(self.on_ground);
        Ok(())
    }
}

impl PacketOut for DestroyEntities {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x13);
        writer.write_varint(self.entity_ids.len() as i32);
        for id in &self.entity_ids {
            writer.write_varint(*id);
        }
        Ok(())
    }
}

impl PacketOut for EntityHeadLook {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x19);
        writer.write_varint(self.entity_id);
        writer.write_byte(self.head_yaw.to_byte());
        Ok(())
    }
}

#[derive(Debug)]
pub struct ArmAnimation;

#[derive(Debug, Clone)]
#[repr(u8)]
pub enum EntityAnimationType {
    SwingArm,
    TakeDamage,
    LeaveBed,
    Eat,
    CriticalEffect(bool),
}

#[derive(Debug)]
pub struct EntityAnimation {
    pub entity_id: i32,
    pub animation: EntityAnimationType,
}

impl PacketIn for ArmAnimation {
    const ID: i32 = 0x0A;

    fn decode(_buf: &mut bytes::Bytes) -> std::io::Result<Self> {
        Ok(ArmAnimation)
    }
}
impl PacketOut for EntityAnimation {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x0B);
        writer.write_varint(self.entity_id);
        let animation: u8 = match self.animation {
            EntityAnimationType::SwingArm => 0,
            EntityAnimationType::TakeDamage => 1,
            EntityAnimationType::LeaveBed => 2,
            EntityAnimationType::Eat => 3,
            EntityAnimationType::CriticalEffect(is_magic) => {
                if is_magic {
                    5
                } else {
                    4
                }
            }
        };
        writer.write_byte(animation);
        Ok(())
    }
}

#[derive(Debug, PartialEq)]
#[repr(u8)]
pub enum EntityActionType {
    Sneaking(bool),
    LeaveBed,
    Sprinting(bool),
    HorseJump,
    OpenRiddenHorseInventory,
}
impl TryFrom<u8> for EntityActionType {
    type Error = u8;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Sneaking(true)),
            1 => Ok(Self::Sneaking(false)),
            2 => Ok(Self::LeaveBed),
            3 => Ok(Self::Sprinting(true)),
            4 => Ok(Self::Sprinting(false)),
            5 => Ok(Self::HorseJump),
            6 => Ok(Self::OpenRiddenHorseInventory),
            _ => Err(value),
        }
    }
}

#[derive(Debug)]
pub struct EntityAction {
    pub entity_id: i32,
    pub action: EntityActionType,
    pub jump_boost: i32, // Horse Only
}

#[derive(Debug)]
#[repr(u8)]
pub enum UseEntityAction {
    Interact,
    Attack,
    InteractAt,
}
impl TryFrom<u8> for UseEntityAction {
    type Error = u8;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Interact),
            1 => Ok(Self::Attack),
            2 => Ok(Self::InteractAt),
            _ => Err(value),
        }
    }
}

#[derive(Debug)]
pub struct UseEntity {
    pub target_entity_id: i32,
    pub action: UseEntityAction,
}

#[derive(Debug)]
pub struct EntityVelocity {
    pub entity_id: i32,
    pub vx: f64,
    pub vy: f64,
    pub vz: f64,
}

#[derive(Debug, Clone)]
pub enum MetadataValue {
    Byte(u8),
    Short(i16),
    Int(i32),
    Float(f32),
    // TODO: to extend String, Slot...
}
impl MetadataValue {
    pub fn type_tag(&self) -> u8 {
        match self {
            MetadataValue::Byte(_) => 0,
            MetadataValue::Short(_) => 1,
            MetadataValue::Int(_) => 2,
            MetadataValue::Float(_) => 3,
        }
    }
    pub fn write(&self, writer: &mut Writer) {
        match self {
            MetadataValue::Byte(v) => writer.write_byte(*v),
            MetadataValue::Short(v) => writer.write_i16(*v),
            MetadataValue::Int(v) => writer.write_i32(*v),
            MetadataValue::Float(v) => writer.write_f32(*v),
        }
    }
}
#[derive(Debug, Clone)]
pub struct EntityMetadata {
    pub entity_id: i32,
    pub entries: Vec<(u8, MetadataValue)>, // (index, value)
                                           // index 0 BYTE -> on fire, crouch, sprint, invisible, eating/blocking
                                           // index 1 BYTE -> air tick
                                           // index 6 FLOAT -> health
                                           // index 7 INT -> potion effect color
                                           // index 8 BYTE -> potion effect ambiant
                                           // index 9 BYTE -> arrows in entity
                                           // index 10 BYTE -> skin parts
}

impl PacketIn for EntityAction {
    const ID: i32 = 0x0B;

    fn decode(buf: &mut bytes::Bytes) -> std::io::Result<Self> {
        let mut reader = Reader::new(buf);
        let entity_id = reader.read_varint();
        let action = EntityActionType::try_from(reader.read_varint() as u8).map_err(|e| {
            Error::new(
                std::io::ErrorKind::InvalidData,
                format!("EntityAction packet hacked: {}", e),
            )
        })?;
        let jump_boost = reader.read_varint();
        Ok(EntityAction {
            entity_id,
            action,
            jump_boost,
        })
    }
}
impl PacketIn for UseEntity {
    const ID: i32 = 0x02;

    fn decode(buf: &mut bytes::Bytes) -> std::io::Result<Self> {
        let mut reader = Reader::new(buf);
        let target_entity_id = reader.read_varint();
        let action = UseEntityAction::try_from(reader.read_varint() as u8).map_err(|e| {
            Error::new(
                std::io::ErrorKind::InvalidData,
                format!("UseEntity packet hacked: {}", e),
            )
        })?;
        Ok(UseEntity {
            target_entity_id,
            action,
        })
    }
}

impl PacketOut for EntityVelocity {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        let factor = 8000.0f64;
        let max = 3.9f64;

        writer.write_varint(0x12);
        writer.write_varint(self.entity_id);
        writer.write_i16((self.vx.clamp(-max, max) * factor) as i16);
        writer.write_i16((self.vy.clamp(-max, max) * factor) as i16);
        writer.write_i16((self.vz.clamp(-max, max) * factor) as i16);
        Ok(())
    }
}
impl PacketOut for EntityMetadata {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x1C);
        writer.write_varint(self.entity_id);

        for (index, value) in &self.entries {
            let key = (value.type_tag() << 5) | (index & 0x1F);
            writer.write_byte(key);
            value.write(writer);
        }

        writer.write_byte(0x7F);
        Ok(())
    }
}

#[derive(Debug)]
pub struct SpawnObject {
    pub entity_id: i32,
    pub object_type: u8,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: u8,
    pub pitch: u8,
    pub data: i32,
    pub vx: f64,
    pub vy: f64,
    pub vz: f64,
}

impl PacketOut for SpawnObject {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x0E);
        writer.write_varint(self.entity_id);
        writer.write_byte(self.object_type);
        writer.write_i32((self.x * 32.0) as i32);
        writer.write_i32((self.y * 32.0) as i32);
        writer.write_i32((self.z * 32.0) as i32);
        writer.write_byte(self.pitch);
        writer.write_byte(self.yaw);
        writer.write_i32(self.data);
        if self.data > 0 {
            let min = i16::MIN as f64;
            let max = i16::MAX as f64;
            writer.write_i16((self.vx * 8000.0).clamp(min, max) as i16);
            writer.write_i16((self.vy * 8000.0).clamp(min, max) as i16);
            writer.write_i16((self.vz * 8000.0).clamp(min, max) as i16);
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct CollectItem {
    pub collected_entity_id: i32,
    pub collector_entity_id: i32,
}
impl PacketOut for CollectItem {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x0D);
        writer.write_varint(self.collected_entity_id);
        writer.write_varint(self.collector_entity_id);
        Ok(())
    }
}

#[derive(Debug)]
pub struct EntityEquipment {
    pub entity_id: i32,
    pub slot: i16,
    pub item_id: i16,
    pub count: u8,
    pub metadata: i16,
}
impl PacketOut for EntityEquipment {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x04);
        writer.write_varint(self.entity_id);
        writer.write_i16(self.slot);
        writer.write_i16(self.item_id);
        if self.item_id != -1 {
            writer.write_byte(self.count);
            writer.write_i16(self.metadata);
            writer.write_byte(0);
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct SpawnExperienceOrb {
    pub entity_id: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub count: i16,
}
impl PacketOut for SpawnExperienceOrb {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x11);
        writer.write_varint(self.entity_id);
        writer.write_i32((self.x * 32.0) as i32);
        writer.write_i32((self.y * 32.0) as i32);
        writer.write_i32((self.z * 32.0) as i32);
        writer.write_i16(self.count);
        Ok(())
    }
}

#[derive(Debug)]
pub struct UseBed {
    pub entity_id: i32,
    pub x: i32,
    pub y: i32,
    pub z: i32,
}
impl PacketOut for UseBed {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x0A);
        writer.write_varint(self.entity_id);
        let pos = BlockPosition::new(self.x, self.y as u8, self.z);
        writer.write_block_position(pos);
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub enum TileEntity {
    Sign {
        lines: [String; 4],
    },
    Skull {
        skull_type: u8,
        rotation: u8,
    },
    Banner {
        base: i32,
        patterns: Option<NbtTag>,
    },
    Chest {
        items: Vec<Option<ItemStack>>,
        viewers: u8,
    },
    Beacon {
        levels: u8,
        primary: u8,
        secondary: u8,
        payment: Option<ItemStack>,
        viewers: u8,
    },
    FlowerPot {
        item_id: i16,
        metadata: i16,
    },
    NoteBlock {
        note: u8,
    },
    Jukebox {
        record_id: i16,
    },
    Brewing {
        bottles: [Option<ItemStack>; 3],
        ingredient: Option<ItemStack>,
        brew_ticks: i16,
        viewers: u8,
    },
    EnderChest {
        viewers: u8,
    },
    Furnace {
        input: Option<ItemStack>,
        fuel: Option<ItemStack>,
        output: Option<ItemStack>,
        burn_ticks: i16,
        burn_ticks_total: i16,
        cook_ticks: i16,
        viewers: u8,
    },
}
impl TileEntity {
    pub fn contents(&self) -> Vec<ItemStack> {
        match self {
            TileEntity::Chest { items, .. } => items.iter().flatten().cloned().collect(),
            TileEntity::Furnace {
                input,
                fuel,
                output,
                ..
            } => [input, fuel, output]
                .into_iter()
                .flatten()
                .cloned()
                .collect(),
            TileEntity::Brewing {
                bottles,
                ingredient,
                ..
            } => bottles
                .iter()
                .chain(std::iter::once(ingredient))
                .flatten()
                .cloned()
                .collect(),
            TileEntity::FlowerPot { item_id, metadata } if *item_id > 0 => vec![ItemStack {
                item_id: *item_id,
                count: 1,
                metadata: *metadata,
                durability: 0,
                nbt: None,
            }],
            TileEntity::Jukebox { record_id } if *record_id > 0 => vec![ItemStack {
                item_id: *record_id,
                count: 1,
                metadata: 0,
                durability: 0,
                nbt: None,
            }],
            TileEntity::Beacon { payment, .. } => payment.iter().cloned().collect(),
            TileEntity::EnderChest { .. }
            | TileEntity::FlowerPot { .. }
            | TileEntity::NoteBlock { .. }
            | TileEntity::Jukebox { .. }
            | TileEntity::Sign { .. }
            | TileEntity::Skull { .. }
            | TileEntity::Banner { .. } => vec![],
        }
    }
}

#[derive(Debug)]
pub struct UpdateBlockEntity {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    /// What kind of block entity this is: 4 = skull; 6 = banner
    pub action: u8,
    pub tag: NbtTag,
}
impl PacketOut for UpdateBlockEntity {
    fn encode(&self, writer: &mut Writer) -> std::io::Result<()> {
        writer.write_varint(0x35);
        writer.write_block_position(BlockPosition::new(self.x, self.y as u8, self.z));
        writer.write_byte(self.action);
        let mut nbt = Vec::new();
        NbtTag::write_named_root("", &self.tag, &mut nbt);
        writer.write_bytes(&nbt);
        Ok(())
    }
}

// FIXME do an enum
pub mod block_entity_action {
    pub const MOB_SPAWNER: u8 = 1;
    pub const COMMAND_BLOCK: u8 = 2;
    pub const BEACON: u8 = 3;
    pub const SKULL: u8 = 4;
    pub const FLOWER_POT: u8 = 5;
    pub const BANNER: u8 = 6;
}

#[derive(Debug)]
pub struct UpdateSign {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub lines: [String; 4],
}
impl PacketOut for UpdateSign {
    fn encode(&self, writer: &mut crate::writer::Writer) -> std::io::Result<()> {
        writer.write_varint(0x33);
        let pos = BlockPosition::new(self.x, self.y as u8, self.z);
        writer.write_block_position(pos);
        for line in &self.lines {
            writer.write_string(line);
        }
        Ok(())
    }
}
impl PacketIn for UpdateSign {
    const ID: i32 = 0x12;

    fn decode(buf: &mut bytes::Bytes) -> std::io::Result<Self> {
        let mut reader = Reader::new(buf);
        let BlockPosition { x, y, z } = reader.read_block_position();

        let lines = [
            reader.read_string(),
            reader.read_string(),
            reader.read_string(),
            reader.read_string(),
        ];
        Ok(UpdateSign {
            x,
            y: y as i32,
            z,
            lines,
        })
    }
}

#[cfg(test)]
mod spawn_player_tests {
    use super::*;
    use crate::packets::PacketOut;
    use crate::reader::Reader;
    use crate::writer::Writer;

    fn spawn_at(x: f64, y: f64, z: f64) -> SpawnPlayer {
        SpawnPlayer {
            entity_id: 42,
            uuid: uuid::Uuid::from_u128(1),
            properties: vec![],
            x,
            y,
            z,
            yaw: 0.0,
            pitch: 0.0,
            current_item: 0,
        }
    }

    fn position_bytes(p: &SpawnPlayer) -> (i32, i32, i32) {
        let mut w = Writer::new();
        p.encode(&mut w).unwrap();
        let mut r = Reader::new(&w.data);
        r.read_varint(); // packet id
        r.read_varint(); // entity id
        r.read_long(); // uuid msb
        r.read_long(); // uuid lsb
        let mut next = || {
            let b = r.read_bytes(4);
            i32::from_be_bytes([b[0], b[1], b[2], b[3]])
        };
        let out = (next(), next(), next());
        assert!(r.is_ok());
        out
    }

    #[test]
    fn position_is_fixed_width_int() {
        assert_eq!(position_bytes(&spawn_at(8.5, 64.0, 8.5)), (272, 2048, 272));

        let mut w = Writer::new();
        spawn_at(8.5, 64.0, 8.5).encode(&mut w).unwrap();
        let mut narrow = Writer::new();
        spawn_at(1.0, 1.0, 1.0).encode(&mut narrow).unwrap();
        assert_eq!(
            w.data.len(),
            narrow.data.len(),
            "position must not change the packet length"
        );
    }

    #[test]
    fn negative_coordinates_encode() {
        assert_eq!(
            position_bytes(&spawn_at(-8.5, 64.0, -2000.5)),
            (-272, 2048, -64_016)
        );
    }
}

#[cfg(test)]
mod contents_tests {
    use super::*;

    fn stack(item_id: i16) -> ItemStack {
        ItemStack {
            item_id,
            count: 1,
            metadata: 0,
            durability: 0,
            nbt: None,
        }
    }

    #[test]
    fn a_chest_spills_only_the_slots_that_hold_something() {
        let mut items = vec![None; 27];
        items[0] = Some(stack(276));
        items[26] = Some(stack(278));

        let spilled = TileEntity::Chest { items, viewers: 0 }.contents();
        assert_eq!(spilled.len(), 2);
        assert_eq!(spilled[0].item_id, 276);
        assert_eq!(spilled[1].item_id, 278);
    }

    #[test]
    fn a_furnace_spills_all_three_of_its_slots() {
        let spilled = TileEntity::Furnace {
            input: Some(stack(15)),
            fuel: Some(stack(263)),
            output: Some(stack(265)),
            viewers: 0,
            burn_ticks: 0,
            cook_ticks: 0,
            burn_ticks_total: 0,
        }
        .contents();
        assert_eq!(spilled.len(), 3);

        let empty = TileEntity::Furnace {
            input: None,
            fuel: None,
            output: None,
            viewers: 0,
            burn_ticks: 0,
            cook_ticks: 0,
            burn_ticks_total: 0,
        }
        .contents();
        assert!(empty.is_empty());
    }

    #[test]
    fn a_brewing_stand_spills_its_bottles_and_its_ingredient() {
        let spilled = TileEntity::Brewing {
            bottles: [Some(stack(373)), None, Some(stack(373))],
            ingredient: Some(stack(377)),
            brew_ticks: 220,
            viewers: 0,
        }
        .contents();
        assert_eq!(spilled.len(), 3, "two bottles and the nether wart");
        assert_eq!(spilled[2].item_id, 377, "the ingredient comes last");

        let empty = TileEntity::Brewing {
            bottles: [None, None, None],
            ingredient: None,
            brew_ticks: 0,
            viewers: 0,
        }
        .contents();
        assert!(empty.is_empty());
    }

    #[test]
    fn an_ender_chest_spills_nothing() {
        assert!(
            TileEntity::EnderChest { viewers: 0 }.contents().is_empty(),
            "breaking one would duplicate every ender inventory on the server"
        );
    }
}
