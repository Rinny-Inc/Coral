use coral_types::ids::{blocks, items};

pub const NOTES: u8 = 25;
pub const RECORD_EFFECT: i32 = 1005;
pub const INSTRUMENTS: [&str; 5] = [
    "note.harp",
    "note.bd",
    "note.snare",
    "note.hat",
    "note.bassattack",
];

/// The instrument the block below gives, as an index into [`INSTRUMENTS`]
pub fn instrument_below(block_id: u8) -> u8 {
    match block_id {
        blocks::STONE
        | blocks::COBBLESTONE
        | blocks::BEDROCK
        | blocks::OBSIDIAN
        | blocks::NETHERRACK
        | blocks::BRICK_BLOCK
        | blocks::STONEBRICK
        | blocks::SANDSTONE
        | blocks::RED_SANDSTONE
        | blocks::QUARTZ_BLOCK
        | blocks::COAL_ORE
        | blocks::IRON_ORE
        | blocks::GOLD_ORE
        | blocks::DIAMOND_ORE
        | blocks::REDSTONE_ORE
        | blocks::LAPIS_ORE
        | blocks::EMERALD_ORE => 1,
        blocks::SAND | blocks::GRAVEL | blocks::SOUL_SAND => 2,
        blocks::GLASS | blocks::STAINED_GLASS | blocks::GLOWSTONE => 3,
        blocks::LOG
        | blocks::LOG2
        | blocks::PLANKS
        | blocks::BOOKSHELF
        | blocks::WOODEN_SLAB
        | blocks::NOTEBLOCK
        | blocks::JUKEBOX => 4,
        _ => 0,
    }
}

pub fn next_note(note: u8) -> u8 {
    (note + 1) % NOTES
}

pub fn note_pitch(note: u8) -> f32 {
    2_f32.powf((note as f32 - 12.0) / 12.0)
}
pub fn note_pitch_byte(note: u8) -> u8 {
    (note_pitch(note) * 63.0).round().clamp(0.0, 255.0) as u8
}

pub fn is_record(item_id: i16) -> bool {
    (items::RECORD_13..=items::RECORD_WAIT).contains(&item_id)
}

pub fn potted_plant(item_id: i16, metadata: i16) -> Option<(i16, i16)> {
    let potted = match item_id {
        items::YELLOW_FLOWER
        | items::RED_FLOWER
        | items::CACTUS
        | items::BROWN_MUSHROOM
        | items::RED_MUSHROOM
        | items::SAPLING
        | items::DEADBUSH => true,
        items::TALLGRASS => metadata == 2,
        _ => false,
    };
    potted.then_some((item_id, metadata))
}
