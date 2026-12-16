use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;
use std::vec;

use bytes::{Buf, Bytes, BytesMut};
use coral::JoinLeave;
use coral_protocol::framing::{
    CompressionEnvelope, decompress_checked, validate_compression_envelope, validate_packet_length,
    validate_uncompressed_size,
};
use coral_protocol::limits::MAX_COMPRESSED_PACKET_SIZE;
use coral_protocol::packets::play::ResourcePackSend;
use coral_protocol::packets::play::scoreboard::{
    DisplayScoreboard, ScoreboardObjective, TeamPacket, UpdateScore,
};
use coral_protocol::reader::ReadError;
use coral_protocol::{CONTINUE_BIT, SEGMENT_BITS};
use coral_server::bounding_box::EntityBounds;
use coral_server::crafting::CraftingGrid;
use coral_server::data_watcher::DataWatcher;
use coral_server::effects::{ActiveEffect, EffectKind};
use coral_server::experience::xp_to_level;
use coral_server::items::{Item, ItemRegistry};
use coral_server::projectile::Projectile;
use coral_server::scoreboard::ScoreboardManager;
use coral_server::scoreboard::team::TeamManager;
use coral_server::tile_entities::TileEntityStore;
use coral_types::ids::EMPTY_SLOT;
use coral_types::{GameMode, SoundEffect};
use coral_world::blocks::fluid::Fluid;
use coral_world::playerdata::{MAX_AIR_TICKS, load_player_data};
use coral_world::spawn::{self, SpawnPos};
use coral_world::world::World;
use flate2::{Compress, Compression, FlushCompress, Status};
use futures::SinkExt;
use rand::RngExt;
use tokio::net::TcpStream;
use tokio::sync::{RwLock, broadcast::Sender};
use tokio_util::codec::{Decoder, Encoder, Framed};
use uuid::Uuid;

use crate::codec::state::play::{self, send_chunks, send_spawn_player, send_weather};
use crate::codec::state::preplay::{JoinRequest, PrePlayContext};
use crate::codec::state::throttle;
use crate::{Channels, EquipmentUpdate, ServerContext};
use coral_config::Config;
use coral_protocol::encryption::Encryption;
use coral_protocol::packets::login::SetCompression;
use coral_protocol::packets::login::disconnect::{LoginDisconnect, PlayDisconnect};
use coral_protocol::packets::play::chat::builder::ChatBuilder;
use coral_protocol::packets::play::chat::builder::ChatColor;
use coral_protocol::packets::play::entity::MetadataValue;
use coral_protocol::packets::play::game::{ChangeGameState, SetExperience, UpdateHealth};
use coral_protocol::packets::play::inventory::{
    Inventory, ItemStack, SetSlot, Slot, WindowItems, WindowType,
};
use coral_protocol::packets::play::movement::PlayerPositionAndLook;
use coral_protocol::packets::play::player_list::{PlayerListItem17, PlayerListItemAdd};
use coral_protocol::packets::{Frame, PacketOut};
use coral_protocol::{
    packets::{
        PacketKey, PacketRegistry,
        handshake::{self, EnumProtocol},
        login::LoginSuccess,
        play::{PlayerAbilities, SpawnPosition, SpawnPosition17, join_game::JoinGame},
    },
    reader::Reader,
    writer::Writer,
};
use coral_server::{
    entity_tracker::{EntityTracker, TrackedEntity},
    player::Player,
    player::registry::{PlayerRegistry, next_entity_id},
};
use coral_world::weather::WeatherState;

mod state;

pub struct Codec {
    pub registry: Arc<PacketRegistry>,
    pub pending_writes: u32,
    pub state: EnumProtocol,
    pub encryption: Option<Encryption>,
    compression_threshold: i32,
    decrypted_buf: BytesMut,
    encode_buf: Vec<u8>,
    compress_buf: Vec<u8>,
    compressor: Compress,
}

const MAX_VARINT_BYTES: usize = 5;

fn zlib_compress_into(state: &mut Compress, data: &[u8], out: &mut Vec<u8>) {
    state.reset();
    out.reserve(data.len() / 64 + 64);

    loop {
        if out.len() == out.capacity() {
            out.reserve(out.capacity().max(64));
        }
        let consumed = state.total_in() as usize;
        let status = state
            .compress_vec(&data[consumed..], out, FlushCompress::Finish)
            .expect("in-memory deflate cannot fail");
        if status == Status::StreamEnd {
            return;
        }
        if state.total_in() as usize == consumed {
            out.reserve(out.capacity().max(64));
        }
    }
}

fn put_varint(dst: &mut BytesMut, value: i32) -> usize {
    let mut buf = [0u8; MAX_VARINT_BYTES];
    let mut value = value as u32;
    let mut n = 0;
    loop {
        if value & !(SEGMENT_BITS as u32) == 0 {
            buf[n] = value as u8;
            n += 1;
            break;
        }
        buf[n] = ((value & SEGMENT_BITS as u32) as u8) | CONTINUE_BIT;
        n += 1;
        value >>= 7;
    }
    dst.extend_from_slice(&buf[..n]);
    n
}

fn varint_len(value: i32) -> usize {
    let mut value = value as u32;
    let mut n = 1;
    while value & !(SEGMENT_BITS as u32) != 0 {
        value >>= 7;
        n += 1;
    }
    n
}

impl Decoder for Codec {
    type Item = Frame;
    type Error = std::io::Error;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        // decrypt any new incoming bytes into our persistent decrypted buffer
        if let Some(enc) = &mut self.encryption {
            if !src.is_empty() {
                let mut new_bytes = src.to_vec();
                enc.decrypt(&mut new_bytes);
                self.decrypted_buf.extend_from_slice(&new_bytes);
                src.clear();
            }
        } else {
            if !src.is_empty() {
                self.decrypted_buf.extend_from_slice(src);
                src.clear();
            }
        }

        if self.decrypted_buf.is_empty() {
            return Ok(None);
        }

        if self.decrypted_buf.len() > MAX_COMPRESSED_PACKET_SIZE {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "inbound buffer exceeded maximum packet size",
            ));
        }

        // parse length from decrypted buffer
        let mut reader = Reader::new(&self.decrypted_buf);
        let raw_length = reader.read_varint();

        match reader.error {
            Some(ReadError::UnexpectedEof) => return Ok(None),
            Some(ref e) => return Err(e.clone().into()),
            None => {}
        }

        let length_prefix_size = reader.position;
        let length = validate_packet_length(raw_length)?;

        if self.decrypted_buf.len() < length_prefix_size + length {
            return Ok(None);
        }

        self.decrypted_buf.advance(length_prefix_size);
        // `split_to` hands over an owned `BytesMut` so `freeze()` turns it into `Bytes` by transferring ownership:
        // no allocation, no copy
        let mut payload = self.decrypted_buf.split_to(length);

        let inner: Bytes = if self.compression_threshold >= 0 {
            let mut r = Reader::new(&payload);
            let data_length = r.read_varint();
            r.finish()?;
            let header_size = r.position;
            let threshold = self.compression_threshold as usize;

            match validate_compression_envelope(data_length, threshold)? {
                CompressionEnvelope::Uncompressed => {
                    validate_uncompressed_size(payload.len() - header_size, threshold)?;
                    payload.advance(header_size);
                    payload.freeze()
                }
                CompressionEnvelope::Compressed { uncompressed_size } => Bytes::from(
                    decompress_checked(&payload[header_size..], uncompressed_size)?,
                ),
            }
        } else {
            payload.freeze()
        };

        let mut bytes = inner;

        let id = {
            let mut inner_reader = Reader::new(&bytes);
            let id = inner_reader.read_varint();
            inner_reader.finish()?;
            bytes.advance(inner_reader.position);
            id
        };

        let key = PacketKey {
            state: self.state.clone(),
            id,
        };

        if self.registry.knows(&key) {
            return Ok(Some(Frame::new(id, bytes)));
        }

        if self.state == EnumProtocol::Play {
            tracing::warn!("Ignoring unknown Play packet ID; 0x{:02X} ({})", id, id);
            Ok(None)
        } else if self.state == EnumProtocol::Status {
            Ok(None)
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Unknown packet ID: {}", id),
            ))
        }
    }
}

impl<P: PacketOut> Encoder<P> for Codec {
    type Error = std::io::Error;

    fn encode(&mut self, item: P, dst: &mut BytesMut) -> Result<(), Self::Error> {
        self.pending_writes = self.pending_writes.saturating_add(1);
        let mut writer = Writer::with_buffer(std::mem::take(&mut self.encode_buf));
        item.encode(&mut writer)?;

        self.encode_buf = writer.into_data();

        let start = dst.len();
        let body = &self.encode_buf;

        if self.compression_threshold < 0 {
            dst.reserve(MAX_VARINT_BYTES + body.len());
            put_varint(dst, body.len() as i32);
            dst.extend_from_slice(body);
        } else if body.len() >= self.compression_threshold as usize {
            self.compress_buf.clear();
            let mut header = Writer::with_buffer(std::mem::take(&mut self.compress_buf));
            header.write_varint(body.len() as i32);
            self.compress_buf = header.into_data();
            zlib_compress_into(&mut self.compressor, body, &mut self.compress_buf);

            dst.reserve(MAX_VARINT_BYTES + self.compress_buf.len());
            put_varint(dst, self.compress_buf.len() as i32);
            dst.extend_from_slice(&self.compress_buf);
        } else {
            let payload_len = 1 + body.len();
            dst.reserve(varint_len(payload_len as i32) + payload_len);
            put_varint(dst, payload_len as i32);
            dst.extend_from_slice(&[0]);
            dst.extend_from_slice(body);
        }

        if let Some(enc) = &mut self.encryption {
            enc.encrypt(&mut dst[start..]);
        }
        Ok(())
    }
}

async fn send_packet<P: PacketOut + 'static>(framed: &mut Framed<TcpStream, Codec>, packet: P) {
    if let Err(e) = framed.feed(packet).await
        && !is_normal_disconnect(&e)
    {
        tracing::error!("Failed to cleanly buffer packet frame: {e}");
    }
}

async fn flush_packets(framed: &mut Framed<TcpStream, Codec>) {
    framed.codec_mut().pending_writes = 0;
    if let Err(e) = <Framed<TcpStream, Codec> as SinkExt<PlayDisconnect>>::flush(framed).await
        && is_normal_disconnect(&e)
    {
        tracing::error!("Failed to cleanly flush packet frames: {e}");
    }
}

struct PlayerState {
    uuid: Uuid,
    entity_id: i32,
    gamemode: GameMode,
    held_item: Arc<dyn Item>,
    held_slot: u8,
    health: f32,
    food: i32,
    food_saturation: f32,
    food_exhaustion: f32,
    regen_timer: i32,
    absorption_hp: f32,
    active_effects: Vec<ActiveEffect>,
    is_dead: bool,
    is_sneaking: bool,
    is_sprinting: bool,
    is_flying: bool,
    was_on_ground: bool,
    latency_ms: (i32, i32),
    name: String,
    keep_alive_count: i32,
    last_sent_keep_alive: Option<(i32, std::time::Instant)>,
    inventory: Inventory,
    breaking_block: Option<(i32, i32, i32)>,
    breaking_started_tick: i64,
    breaking_required_ticks: u32,
    current_weather: WeatherState,
    client_brand: Option<String>,
    skin_parts: u8, // TODO: make enum
    tick_count: i64,
    chunk_x: i32,
    chunk_z: i32,
    loaded_chunks: HashSet<(i32, i32)>,
    fall_distance: f32,
    eating: Option<Instant>,
    bow_charging: Option<Instant>,
    fishing_hook_eid: Option<i32>,
    is_op: bool,
    first_position_received: bool,
    pending_teleport: Option<(f64, f64, f64)>,
    pending_teleport_at: Option<Instant>,
    xp_level: i32,
    xp_total: i32,
    xp_progress: f32, // 0.0 to 1.0
    is_sleeping: bool,
    bed_spawn: Option<(i32, i32, i32)>,
    open_window: Option<WindowType>,
    window_id_counter: u8,
    cursor_item: Option<ItemStack>,
    crafting_grid: CraftingGrid,
    drag: Option<crate::codec::state::play::drag::Drag>,
    editing_sign: Option<(i32, i32, i32)>,
    last_message_from: Option<String>,
    last_position: (f64, f64, f64),
    last_position_tick: Instant,
    velocity: (f64, f64, f64), // blocks per tick, smoothed
    air_ticks: i16,
    last_sent_air_tick: i16,
    fire_ticks: i16,
    arrows_stuck: u8,
    arrow_hit_timer: i32,
    watcher: DataWatcher,
    in_lava: bool,
}
impl PlayerState {
    fn has_chunk_at(&self, x: i32, z: i32) -> bool {
        self.loaded_chunks.contains(&(x >> 4, z >> 4))
    }

    fn has_chunk_at_pos(&self, x: f64, z: f64) -> bool {
        self.has_chunk_at(x.floor() as i32, z.floor() as i32)
    }

    fn new(uuid: Uuid, name: String, item_registry: &ItemRegistry) -> Self {
        Self {
            uuid,
            entity_id: 0,
            gamemode: GameMode::Survival,
            held_item: item_registry.resolve(EMPTY_SLOT),
            held_slot: 0,
            health: 20.0,
            food: 20,
            food_saturation: 5.0,
            food_exhaustion: 0.0,
            regen_timer: 0,
            absorption_hp: 0.0,
            active_effects: vec![],
            is_dead: false,
            is_sneaking: false,
            is_sprinting: false,
            is_flying: false,
            was_on_ground: true,
            latency_ms: (0, 0),
            name,
            keep_alive_count: 0,
            last_sent_keep_alive: None,
            inventory: Inventory::new(),
            breaking_block: None,
            breaking_started_tick: 0,
            breaking_required_ticks: 0,
            current_weather: WeatherState::Clear,
            client_brand: None,
            skin_parts: 0x7F,
            tick_count: 0,
            chunk_x: 0,
            chunk_z: 0,
            loaded_chunks: HashSet::new(),
            fall_distance: 0.0,
            eating: None,
            bow_charging: None,
            fishing_hook_eid: None,
            is_op: false,
            first_position_received: false,
            pending_teleport: None,
            pending_teleport_at: None,
            xp_level: 0,
            xp_total: 0,
            xp_progress: 0.0,
            is_sleeping: false,
            bed_spawn: None,
            open_window: None,
            window_id_counter: 1,
            cursor_item: None,
            crafting_grid: CraftingGrid::player(),
            drag: None,
            editing_sign: None,
            last_message_from: None,
            last_position: (0.0, 0.0, 0.0),
            last_position_tick: Instant::now(),
            velocity: (0.0, 0.0, 0.0),
            air_ticks: MAX_AIR_TICKS,
            last_sent_air_tick: MAX_AIR_TICKS,
            fire_ticks: 0,
            arrows_stuck: 0,
            arrow_hit_timer: 0,
            watcher: DataWatcher::new(),
            in_lava: false,
        }
    }

    fn await_teleport(&mut self, x: f64, y: f64, z: f64) {
        self.pending_teleport = Some((x, y, z));
        self.pending_teleport_at = Some(Instant::now());
        self.fall_distance = 0.0;
        self.velocity = (0.0, 0.0, 0.0);
    }

    /// Helmet, chestplate, leggings, boots
    ///
    /// `Inventory::packet_to_internal` maps packet armor slots 5..=8 to internal 36..=39
    /// This read internal 5..=8, which are ordinary main-inventory slots
    fn get_equipped_armor(&self) -> (i16, i16, i16, i16) {
        let slot = |i: usize| -> i16 { self.inventory.slots[i].as_ref().map_or(-1, |s| s.item_id) };
        (
            slot(Inventory::ARMOR_HELMET),
            slot(Inventory::ARMOR_CHESTPLATE),
            slot(Inventory::ARMOR_LEGGINGS),
            slot(Inventory::ARMOR_BOOTS),
        )
    }

    fn consume_arrow_from_inventory(&mut self) {
        for slot in self.inventory.slots.iter_mut() {
            if let Some(s) = slot
                && s.item_id == 262
            {
                s.count -= 1;
                if s.count == 0 {
                    *slot = None;
                }
                return;
            }
        }
    }

    fn damage_item(&mut self, cost: i16, item_registry: &Arc<ItemRegistry>) -> bool {
        let slot_idx = self.held_slot as usize;
        let Some(slot) = self.inventory.slots[slot_idx].as_mut() else {
            return false;
        };

        let Some(max_dur) = item_registry.max_durability(slot.item_id) else {
            return false;
        };

        let unbreaking =
            coral_server::enchantment::level_of(slot, coral_server::enchantment::UNBREAKING);
        if unbreaking > 0 {
            let mut spent = 0;
            for _ in 0..cost.max(0) {
                let roll = rand::rng().random_range(0..=unbreaking);
                if coral_server::enchantment::effect::unbreaking_spends_durability(unbreaking, roll)
                {
                    spent += 1;
                }
            }
            if spent == 0 {
                return false;
            }
            slot.metadata += spent;
        } else {
            slot.metadata += cost;
        }
        if slot.metadata >= max_dur {
            self.inventory.slots[slot_idx] = None;
            self.held_item = item_registry.resolve(EMPTY_SLOT);
            return true;
        }
        false
    }

    pub async fn send_full_inventory(&self, framed: &mut Framed<TcpStream, Codec>) {
        let mut slots = Vec::with_capacity(46);
        for i in 0..46 {
            if let Some(idx) = Inventory::packet_to_internal(i as i16)
                && let Some(Some(s)) = self.inventory.slots.get(idx)
            {
                slots.push(Slot::from(s));
                continue;
            }
            slots.push(Slot::EMPTY);
        }
        send_packet(
            framed,
            WindowItems {
                window_id: 0,
                slots,
            },
        )
        .await;
        send_packet(
            framed,
            SetSlot {
                window_id: -1,
                slot: -1,
                item_id: self.cursor_item.as_ref().map_or(-1, |s| s.item_id),
                count: self.cursor_item.as_ref().map_or(0, |s| s.count),
                metadata: self.cursor_item.as_ref().map_or(0, |s| s.metadata),
                nbt: None,
            },
        )
        .await;
    }

    async fn is_head_in_water(&self, world: &Arc<World>) -> bool {
        let (x, y, z) = self.last_position;
        let eye = y + EntityBounds::player_eye_height(self.is_sneaking, self.is_sleeping);
        let by = eye.floor() as i32;
        if !(0..=255).contains(&by) {
            return false;
        }
        Fluid::is_water(
            world
                .get(x.floor() as i32, by as u8, z.floor() as i32)
                .await
                .id,
        )
    }

    async fn sync_armor(
        &self,
        player_registry: &Arc<PlayerRegistry>,
        equip_tx: &Arc<Sender<EquipmentUpdate>>,
    ) {
        let (helmet, chest, legs, boots) = self.get_equipped_armor();

        player_registry
            .update_armor(&self.uuid, helmet, chest, legs, boots)
            .await;

        for (slot, item) in [(1, boots), (2, legs), (3, chest), (4, helmet)] {
            equip_tx.send((self.entity_id, slot, item, 1, 0)).ok();
        }
    }

    async fn try_retract_fishing_hook(
        &mut self,
        projectiles: &RwLock<Vec<Projectile>>,
        despawn_tx: &Sender<Vec<i32>>,
    ) -> bool {
        let Some(hook_eid) = self.fishing_hook_eid.take() else {
            return false;
        };
        projectiles
            .write()
            .await
            .retain(|p| p.entity_id != hook_eid);
        despawn_tx.send(vec![hook_eid]).ok();
        true
    }

    async fn clear_experience(
        &mut self,
        framed: &mut Framed<TcpStream, Codec>,
        player_registry: &Arc<PlayerRegistry>,
    ) {
        if self.xp_total == 0 && self.xp_level == 0 {
            return;
        }
        self.xp_total = 0;
        self.xp_level = 0;
        self.xp_progress = 0.0;
        player_registry.update_experience(&self.uuid, 0, 0).await;

        send_packet(
            framed,
            SetExperience {
                experience_bar: 0.0,
                level: 0,
                total_experience: 0,
            },
        )
        .await;
    }

    async fn damage_player(
        &mut self,
        framed: &mut Framed<TcpStream, Codec>,
        amount: f32,
        player_registry: &Arc<PlayerRegistry>,
    ) -> bool {
        self.health = (self.health - amount).max(0.0);

        player_registry
            .update_health(&self.uuid, self.health, self.food, self.food_saturation)
            .await;

        send_packet(
            framed,
            UpdateHealth {
                health: self.health,
                food: self.food,
                food_saturation: self.food_saturation,
            },
        )
        .await;

        if self.health <= 0.0 {
            self.is_dead = true;
            self.clear_experience(framed, player_registry).await;
            return true;
        }
        false
    }

    fn send_held_equip(&self, equip_tx: &Arc<Sender<EquipmentUpdate>>) {
        let (item_id, count, metadata) = self.inventory.slots[self.held_slot as usize]
            .as_ref()
            .map(|s| (s.item_id, s.count, s.metadata))
            .unwrap_or((-1, 0, 0));

        equip_tx
            .send((self.entity_id, 0, item_id, count, metadata))
            .ok();
    }

    pub async fn send_hotbar_slot_packet(&self, framed: &mut Framed<TcpStream, Codec>) {
        let hotbar_slot = self.held_slot as usize;
        let packet_slot = (36 + hotbar_slot) as i16;
        let remaining = self.inventory.slots[hotbar_slot].as_ref();

        send_packet(
            framed,
            SetSlot {
                window_id: 0,
                slot: packet_slot,
                item_id: remaining.map(|s| s.item_id).unwrap_or(-1),
                count: remaining.map(|s| s.count).unwrap_or(0),
                metadata: remaining.map(|s| s.metadata).unwrap_or(0),
                nbt: None,
            },
        )
        .await;
    }

    pub async fn sync_held_item_registry(
        &mut self,
        item_id: i16,
        player_registry: &Arc<PlayerRegistry>,
        item_registry: &Arc<ItemRegistry>,
        channels: &Channels,
    ) {
        self.held_item = item_registry.resolve(item_id);
        player_registry.update_held_item(&self.uuid, item_id).await;
        self.send_held_equip(&channels.equip_tx);
    }

    pub async fn sync_hotbar_slot(
        &mut self,
        framed: &mut Framed<TcpStream, Codec>,
        player_registry: &Arc<PlayerRegistry>,
        item_registry: &Arc<ItemRegistry>,
        channels: &Channels,
    ) {
        self.send_hotbar_slot_packet(framed).await;
        let item_id = self.inventory.slots[self.held_slot as usize]
            .as_ref()
            .map(|s| s.item_id)
            .unwrap_or(EMPTY_SLOT);
        self.sync_held_item_registry(item_id, player_registry, item_registry, channels)
            .await;
    }

    pub async fn sync_held_slot_after_damage(
        &mut self,
        framed: &mut Framed<TcpStream, Codec>,
        player_registry: &Arc<PlayerRegistry>,
        item_registry: &Arc<ItemRegistry>,
        channels: &Channels,
        broke: bool,
    ) {
        self.send_hotbar_slot_packet(framed).await;
        if broke {
            self.sync_held_item_registry(EMPTY_SLOT, player_registry, item_registry, channels)
                .await;
        }
    }

    pub async fn consume_held_one(
        &mut self,
        framed: &mut Framed<TcpStream, Codec>,
        player_registry: &Arc<PlayerRegistry>,
        item_registry: &Arc<ItemRegistry>,
        channels: &Channels,
    ) {
        let hotbar_slot = self.held_slot as usize;
        if let Some(slot) = self.inventory.slots[hotbar_slot].as_mut() {
            slot.count -= 1;
            if slot.count == 0 {
                self.inventory.slots[hotbar_slot] = None;
            }
        }
        self.sync_hotbar_slot(framed, player_registry, item_registry, channels)
            .await;
    }

    pub async fn replace_held_item(
        &mut self,
        framed: &mut Framed<TcpStream, Codec>,
        new_item: ItemStack,
        player_registry: &Arc<PlayerRegistry>,
        item_registry: &Arc<ItemRegistry>,
        channels: &Channels,
    ) {
        let hotbar_slot = self.held_slot as usize;
        self.inventory.slots[hotbar_slot] = Some(new_item);
        self.sync_hotbar_slot(framed, player_registry, item_registry, channels)
            .await;
    }

    async fn check_fire_lava_damage(
        &mut self,
        framed: &mut Framed<TcpStream, Codec>,
        player: &Player,
        world: &Arc<World>,
        player_registry: &Arc<PlayerRegistry>,
        chat_tx: &Arc<Sender<String>>,
        sound_tx: &Arc<Sender<SoundEffect>>,
    ) {
        if self.gamemode != GameMode::Survival && self.gamemode != GameMode::Adventure {
            return;
        }
        let bx = player.x.floor() as i32;
        let bz = player.z.floor() as i32;
        let by_feet = player.y.floor().clamp(0.0, 255.0) as u8;
        let by_body = (player.y + 1.0).floor().clamp(0.0, 255.0) as u8;

        let feet = world.get(bx, by_feet, bz).await;
        let body = world.get(bx, by_body, bz).await;

        let touching_lava = Fluid::is_lava(feet.id) || Fluid::is_lava(body.id);
        let touching_fire = feet.id == 51 || body.id == 51;

        self.in_lava = touching_lava;

        let has_fire_resistance = self
            .active_effects
            .iter()
            .any(|e| e.kind == EffectKind::FireResistance);

        if touching_lava {
            if !has_fire_resistance && self.tick_count % 10 == 0 {
                let died = self.damage_player(framed, 4.0, player_registry).await;
                sound_tx
                    .send(("damage.fireburn", player.x, player.y, player.z, 1.0, 63))
                    .ok();
                if died {
                    chat_tx
                        .send(ChatBuilder::plain_json(&format!(
                            "{} tried to swim in lava",
                            self.name,
                        )))
                        .ok();
                }
            }
            self.fire_ticks = if has_fire_resistance {
                0
            } else {
                self.fire_ticks.max(300)
            };
        } else if touching_fire {
            if !has_fire_resistance && self.tick_count % 20 == 0 {
                let died = self.damage_player(framed, 1.0, player_registry).await;
                if died {
                    chat_tx
                        .send(ChatBuilder::plain_json(&format!(
                            "{} went up in flames",
                            self.name
                        )))
                        .ok();
                }
            }
            self.fire_ticks = if has_fire_resistance {
                0
            } else {
                self.fire_ticks.max(160)
            };
        }

        if has_fire_resistance {
            self.fire_ticks = 0;
        } else if self.fire_ticks > 0 {
            self.fire_ticks -= 1;
            if self.tick_count % 20 == 0 {
                let died = self.damage_player(framed, 1.0, player_registry).await;
                if died {
                    chat_tx
                        .send(ChatBuilder::plain_json(&format!(
                            "{} burned to death",
                            self.name
                        )))
                        .ok();
                }
            }
            if Fluid::is_water(feet.id) || Fluid::is_water(body.id) {
                self.fire_ticks = 0;
            }
        }

        self.watcher
            .set(0, MetadataValue::Byte(self.entity_flags()));
        player_registry
            .update_on_fire(&self.uuid, self.fire_ticks > 0)
            .await;
    }

    pub fn entity_flags(&self) -> u8 {
        let mut flags = 0u8;
        if self.fire_ticks > 0 {
            flags |= 0x01;
        }
        if self.is_sneaking {
            flags |= 0x02;
        }
        if self.is_sprinting {
            flags |= 0x08;
        }
        flags
    }
}

pub async fn process(socket: TcpStream, ctx: ServerContext) {
    let codec = Codec {
        registry: ctx.packet_registry.clone(),
        pending_writes: 0,
        state: EnumProtocol::Handshaking,
        encryption: None,
        compression_threshold: -1,
        decrypted_buf: BytesMut::new(),
        encode_buf: Vec::new(),
        compress_buf: Vec::new(),
        compressor: Compress::new(Compression::default(), true),
    };
    let peer_ip = socket.peer_addr().ok();
    let mut framed = Framed::new(socket, codec);

    let Some((uuid, req)) = state::preplay::pre_play(
        &mut framed,
        PrePlayContext {
            player_registry: ctx.player_registry.clone(),
            config: ctx.config.clone(),
            server_icon: ctx.server_icon.clone(),
            banlist: ctx.banlist.clone(),
            whitelist: ctx.whitelist.clone(),
            ops: ctx.ops.clone(),
            private_key: ctx.private_key.clone(),
            public_key_der: ctx.public_key_der.clone(),
            channels: ctx.channels.clone(),
            bungee_adresses: Arc::new(ctx.config.bungee.addresses.clone()),
            connection_throttle: Arc::new(throttle::ConnectionThrottle::new(
                ctx.config.server.connection_throttle_ms,
            )),
        },
        peer_ip,
    )
    .await
    else {
        return;
    };

    let client_protocol = req.client_protocol;
    // uuid and name are known at this point
    let mut state = PlayerState::new(uuid, req.profile.username.clone(), &ctx.item_registry);

    make_player_join(
        &mut framed,
        &mut state,
        req,
        &ctx.player_registry,
        &ctx.item_registry,
        &ctx.channels.join_tx,
        &ctx.channels.chat_tx,
        &ctx.world,
        &ctx.tile_entities,
        &ctx.server_loaded_chunks,
        &ctx.entity_tracker,
        &ctx.config,
        &ctx.spawn_point,
        &ctx.world_dir,
        &ctx.scoreboard,
        &ctx.teams,
    )
    .await;

    play::play(&mut framed, &mut state, ctx, client_protocol).await;
}

async fn kick(framed: &mut Framed<TcpStream, Codec>, reason: &str) {
    match framed.codec().state {
        EnumProtocol::Login => {
            send_packet(framed, LoginDisconnect::new(reason)).await;
        }
        EnumProtocol::Play => {
            send_packet(framed, PlayDisconnect::new(reason)).await;
        }
        _ => return,
    }
    flush_packets(framed).await;
}

#[allow(clippy::too_many_arguments)]
async fn make_player_join(
    framed: &mut Framed<TcpStream, Codec>,
    state: &mut PlayerState,
    req: JoinRequest,
    player_registry: &Arc<PlayerRegistry>,
    item_registry: &Arc<ItemRegistry>,
    join_tx: &Arc<Sender<JoinLeave>>,
    chat_tx: &Arc<Sender<String>>,
    world: &Arc<World>,
    tile_entities: &Arc<RwLock<TileEntityStore>>,
    server_loaded_chunks: &Arc<RwLock<HashSet<(i32, i32)>>>,
    entity_tracker: &Arc<RwLock<EntityTracker>>,
    config: &Config,
    spawn_point: &Arc<RwLock<SpawnPos>>,
    world_dir: &Path,
    scoreboard: &Arc<ScoreboardManager>,
    teams: &Arc<TeamManager>,
) {
    if config.server.compression_threshold >= 0 {
        send_packet(
            framed,
            SetCompression {
                threshold: config.server.compression_threshold,
            },
        )
        .await;

        framed.codec_mut().compression_threshold = config.server.compression_threshold;
    }

    let JoinRequest {
        profile,
        client_protocol,
        peer_ip,
        is_op,
    } = req;

    let entity_id = next_entity_id();

    send_packet(
        framed,
        LoginSuccess {
            uuid: state.uuid,
            username: profile.username.clone(),
        },
    )
    .await;

    framed.codec_mut().state = handshake::EnumProtocol::Play;

    let saved = load_player_data(world_dir, &state.uuid).await;
    let world_spawn = *spawn_point.read().await;
    let (px, py, pz, pyaw, ppitch) = spawn::join_position(saved.as_ref(), world_spawn);
    let (phealth, pfood, psat, pgm, xp_total) = if let Some(d) = &saved {
        (
            d.health,
            d.food,
            d.food_saturation,
            GameMode::try_from(d.gamemode).unwrap_or(GameMode::Survival),
            d.xp_total,
        )
    } else {
        (
            20.0,
            20,
            5.0,
            GameMode::try_from(config.server.default_gamemode).unwrap_or(GameMode::Survival),
            0,
        )
    };

    state.is_dead = phealth <= 0.0;
    state.bed_spawn = saved.as_ref().and_then(|d| d.bed_spawn);

    let surface = world.surface_y(px.floor() as i32, pz.floor() as i32).await;
    let floating = world.is_floating_spawn(px, py, pz).await;

    let (px, py, pz) = if floating && saved.is_none() {
        let y = surface.map_or(py, f64::from);
        tracing::info!(
            "[World] Spawn point ({px:.1}, {py:.1}, {pz:.1}) is floating; using surface y={y}"
        );

        (px, y, pz)
    } else {
        if floating {
            tracing::info!(
                "[World] {} joins at ({px:.1}, {py:.1}, {pz:.1}) but the surface there is y={}; \
                they will fall {:.0} blocks. This is their saved position, so it is not \
                overridden — clear their playerdata, or /setworldspawn somewhere solid.",
                profile.username,
                surface.map_or("none".to_string(), |s| s.to_string()),
                py - surface.map_or(py, f64::from),
            );
        }
        (px, py, pz)
    };
    let gamemode = if config.server.enforce_default_gamemode {
        GameMode::try_from(config.server.default_gamemode).unwrap_or(GameMode::Survival)
    } else {
        pgm
    };
    let gamemodeu8 = u8::from(gamemode);

    send_packet(
        framed,
        JoinGame {
            entity_id,
            gamemode: gamemodeu8,
            dimension: 0,
            difficulty: world.difficulty(),
            max_player: config.server.max_players as u8,
            level_type: world.level_type().to_string(),
            reduced_debug_info: false,
        },
    )
    .await;

    send_packet(framed, ChangeGameState::set_gamemode(gamemodeu8)).await;

    if client_protocol == 47 {
        send_packet(
            framed,
            PlayerListItemAdd {
                uuid: state.uuid,
                username: profile.username.clone(),
                properties: profile.properties.clone(),
                gamemode: gamemodeu8 as i32,
                ping: state.latency_ms.0,
            },
        )
        .await;

        let already_online = player_registry.get_all().await;

        for p in &already_online {
            if p.uuid == state.uuid {
                continue;
            }
            send_packet(
                framed,
                PlayerListItemAdd {
                    uuid: p.uuid,
                    username: p.username.to_string(),
                    properties: p.properties.to_vec(),
                    gamemode: p.gamemode as i32,
                    ping: p.latency_ms,
                },
            )
            .await;
        }
    } else {
        send_packet(
            framed,
            PlayerListItem17 {
                username: profile.username.clone(),
                online: true,
                ping: state.latency_ms.0 as i16,
            },
        )
        .await;
    }

    if let Some(d) = &saved {
        for (packet_slot, item_id, count, metadata) in &d.inventory {
            if let Some(idx) = Inventory::packet_to_internal(*packet_slot) {
                state.inventory.slots[idx] = Some(ItemStack {
                    item_id: *item_id,
                    count: *count,
                    metadata: *metadata,
                    durability: 0,
                    nbt: None,
                });
            }
        }

        state.held_slot = d.held_slot;
        state.is_flying = d.is_flying;
        state.fire_ticks = d.fire_ticks;
        state.air_ticks = d.air_ticks;
        state.active_effects = d
            .active_effects
            .iter()
            .filter_map(|(id, amplifier, remaining)| {
                EffectKind::from_id(*id).map(|kind| ActiveEffect::new(kind, *amplifier, *remaining))
            })
            .collect();
    }

    if client_protocol == 47 {
        send_packet(
            framed,
            SpawnPosition {
                x: px as i32,
                y: py as i32,
                z: pz as i32,
            },
        )
        .await;
    } else {
        send_packet(
            framed,
            SpawnPosition17 {
                x: px as i32,
                y: py as i32,
                z: pz as i32,
            },
        )
        .await;
    }

    let (ability_flags, flying) = ability_flags_on_join(gamemode, state.is_flying);
    state.is_flying = flying;
    let (fly_speed, walk_speed) = (0.05, 0.1);

    send_packet(
        framed,
        PlayerAbilities {
            flags: ability_flags,
            fly_speed,
            walk_speed,
        },
    )
    .await;

    (state.chunk_x, state.chunk_z) = spawn::spawn_chunk(px, pz);

    send_chunks(
        framed,
        client_protocol,
        world,
        tile_entities,
        server_loaded_chunks,
        state.chunk_x,
        state.chunk_z,
        config.server.view_distance,
        &mut state.loaded_chunks,
    )
    .await;

    send_packet(
        framed,
        PlayerPositionAndLook {
            x: px,
            y: py,
            z: pz,
            yaw: pyaw,
            pitch: ppitch,
            on_ground: false,
        },
    )
    .await;

    state.await_teleport(px, py, pz);
    state.was_on_ground = true;

    let (xp_level, xp_progress) = xp_to_level(xp_total);

    let player = Player::new(
        entity_id,
        state.uuid,
        profile.username.clone(),
        profile.properties.clone(),
        px,
        py,
        pz,
        pyaw,
        ppitch,
        pgm,
        phealth,
        pfood,
        psat,
        xp_total,
        xp_level,
    );
    player_registry.add(player.clone()).await;

    chat_tx
        .send(ChatBuilder::colored_json(
            &format!("{} joined the game", profile.username),
            ChatColor::Yellow,
        ))
        .ok();
    tracing::info!(
        "{}[/{}] logged in with entity id {}, at ([{:?}] {:02}, {:02}, {:02})",
        profile.username,
        peer_ip
            .map(|a| a.to_string())
            .unwrap_or_else(|| "unknown".to_string()),
        entity_id,
        world_dir.file_name().unwrap_or("unknown".as_ref()),
        px,
        py,
        pz
    );

    let existing_players = player_registry.get_all().await;
    for p in existing_players {
        if p.uuid == state.uuid {
            continue;
        }
        send_spawn_player(framed, &p).await;
    }

    let (objectives, scores, sidebar) = scoreboard.full_state_packets().await;
    for (name, display_name, render_type) in objectives {
        send_packet(
            framed,
            ScoreboardObjective {
                name,
                mode: 0,
                display_name,
                render_type,
            },
        )
        .await;
    }
    for (holder, objective, value) in scores {
        send_packet(
            framed,
            UpdateScore {
                name: holder,
                action: 0,
                objective,
                value,
            },
        )
        .await;
    }
    if let Some(obj) = sidebar {
        send_packet(
            framed,
            DisplayScoreboard {
                position: 1,
                objective: obj,
            },
        )
        .await;
    }

    for team in teams.all_teams().await {
        send_packet(
            framed,
            TeamPacket {
                name: team.name,
                mode: 0,
                display_name: team.display_name,
                prefix: team.prefix,
                suffix: team.suffix,
                friendly_fire: if team.friendly_fire { 1 } else { 0 },
                name_tag_visibility: "always".to_string(),
                color: team.color,
                players: team.players,
            },
        )
        .await;
    }

    state
        .watcher
        .set(0, MetadataValue::Byte(state.entity_flags()));
    state.watcher.set(1, MetadataValue::Short(300)); // full air
    state.watcher.set(10, MetadataValue::Byte(state.skin_parts));

    send_packet(framed, state.watcher.full_snapshot(entity_id)).await;

    send_packet(
        framed,
        UpdateHealth {
            health: phealth,
            food: pfood,
            food_saturation: psat,
        },
    )
    .await;

    send_packet(
        framed,
        SetExperience {
            experience_bar: xp_progress,
            level: xp_level,
            total_experience: xp_total,
        },
    )
    .await;

    join_tx.send((player, true)).ok();

    state.entity_id = entity_id;
    state.gamemode = gamemode;
    state.held_item = item_registry.resolve(
        state.inventory.slots[state.held_slot as usize]
            .as_ref()
            .map(|s| s.item_id)
            .unwrap_or(EMPTY_SLOT),
    );
    state.health = phealth;
    state.food = pfood;
    state.food_saturation = psat;
    state.xp_total = xp_total;
    state.xp_level = xp_level;
    state.xp_progress = xp_progress;
    state.is_op = is_op;
    state.last_position = (px, py, pz);
    state.last_position_tick = Instant::now();

    entity_tracker.write().await.track(TrackedEntity::player(
        entity_id,
        state.uuid,
        px,
        py,
        pz,
        config.tracking.player,
    ));
    let mut slots = Vec::with_capacity(46);
    for i in 0..46 {
        let internal = Inventory::packet_to_internal(i as i16);
        if let Some(idx) = internal
            && let Some(Some(s)) = state.inventory.slots.get(idx)
        {
            slots.push(Slot::from(s));
            continue;
        }
        slots.push(Slot::EMPTY);
    }

    send_packet(
        framed,
        WindowItems {
            window_id: 0,
            slots,
        },
    )
    .await;
    send_weather(framed, state.current_weather.clone()).await;

    if !config.resource_pack.url.is_empty() {
        send_packet(
            framed,
            ResourcePackSend {
                url: config.resource_pack.url.clone(),
                hash: config.resource_pack.hash.clone(),
            },
        )
        .await;
    }
}

fn is_normal_disconnect(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::BrokenPipe
            | std::io::ErrorKind::UnexpectedEof
            | std::io::ErrorKind::InvalidData
    )
}

fn ability_flags_on_join(gamemode: GameMode, saved_flying: bool) -> (u8, bool) {
    let may_fly = matches!(gamemode, GameMode::Creative | GameMode::Spectator);
    let flying = (saved_flying && may_fly) || gamemode == GameMode::Spectator;

    let flags = u8::from(may_fly)
        | (u8::from(flying) << 1)
        | (u8::from(may_fly) << 2)
        | (u8::from(gamemode == GameMode::Creative) << 3);

    (flags, flying)
}

#[cfg(test)]
mod ability_tests {
    use super::*;

    const INVULNERABLE: u8 = 0x01;
    const FLYING: u8 = 0x02;
    const MAY_FLY: u8 = 0x04;
    const CREATIVE: u8 = 0x08;

    #[test]
    fn survival_can_never_fly_however_it_was_saved() {
        for saved in [false, true] {
            let (flags, flying) = ability_flags_on_join(GameMode::Survival, saved);
            assert_eq!(flags, 0, "survival gets no ability bits (saved={saved})");
            assert!(!flying);
        }
        for saved in [false, true] {
            let (flags, flying) = ability_flags_on_join(GameMode::Adventure, saved);
            assert_eq!(flags, 0, "adventure gets no ability bits (saved={saved})");
            assert!(!flying);
        }
    }

    #[test]
    fn creative_carries_the_saved_flying_state() {
        let (grounded, flying) = ability_flags_on_join(GameMode::Creative, false);
        assert_eq!(grounded & FLYING, 0, "left on the ground, joined flying");
        assert!(!flying);
        assert_eq!(grounded, INVULNERABLE | MAY_FLY | CREATIVE);

        let (airborne, flying) = ability_flags_on_join(GameMode::Creative, true);
        assert_eq!(airborne & FLYING, FLYING);
        assert!(flying);
        assert_eq!(airborne, INVULNERABLE | FLYING | MAY_FLY | CREATIVE);
    }

    #[test]
    fn spectator_always_flies_and_is_never_creative() {
        for saved in [false, true] {
            let (flags, flying) = ability_flags_on_join(GameMode::Spectator, saved);
            assert_eq!(
                flags & FLYING,
                FLYING,
                "spectator cannot walk (saved={saved})"
            );
            assert!(flying);
            assert_eq!(flags & CREATIVE, 0);
            assert_eq!(flags, INVULNERABLE | FLYING | MAY_FLY);
        }
    }

    #[test]
    fn may_fly_is_set_whenever_flying_is() {
        for gamemode in [
            GameMode::Survival,
            GameMode::Creative,
            GameMode::Adventure,
            GameMode::Spectator,
        ] {
            for saved in [false, true] {
                let (flags, _) = ability_flags_on_join(gamemode, saved);
                if flags & FLYING != 0 {
                    assert_eq!(
                        flags & MAY_FLY,
                        MAY_FLY,
                        "{gamemode:?} saved={saved} is flying without permission"
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod encode_tests {
    use coral_protocol::encryption::Encryption;

    use super::*;

    #[derive(Debug, Clone)]
    struct Blob {
        bytes: Vec<u8>,
    }

    impl Blob {
        fn repetitive(len: usize) -> Self {
            Self {
                bytes: vec![0xAB; len],
            }
        }

        fn varied(len: usize) -> Self {
            let mut state = 0x1234_5678u32;
            let bytes = (0..len)
                .map(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (state >> 24) as u8
                })
                .collect();
            Self { bytes }
        }
    }

    impl PacketOut for Blob {
        fn encode(&self, writer: &mut Writer) -> std::io::Result<()> {
            writer.write_varint(self.bytes.len() as i32);
            writer.data.extend_from_slice(&self.bytes);
            Ok(())
        }
    }

    fn codec(compression_threshold: i32, encrypted: bool) -> Codec {
        Codec {
            registry: Arc::new(PacketRegistry::new()),
            pending_writes: 0,
            state: EnumProtocol::Play,
            encryption: encrypted.then(|| Encryption::new(&[7u8; 16])),
            compression_threshold,
            decrypted_buf: BytesMut::new(),
            encode_buf: Vec::new(),
            compress_buf: Vec::new(),
            compressor: Compress::new(Compression::default(), true),
        }
    }

    fn oracle_frame(
        packet: &Blob,
        compression_threshold: i32,
        encryption: &mut Option<Encryption>,
    ) -> Vec<u8> {
        fn zlib_compress(data: &[u8]) -> Vec<u8> {
            use flate2::write::ZlibEncoder;
            use std::io::Write;
            let mut encoder = ZlibEncoder::new(Vec::new(), Default::default());
            encoder.write_all(data).unwrap();
            encoder.finish().unwrap()
        }

        let mut writer = Writer::new();
        packet.encode(&mut writer).unwrap();
        let data = writer.data;

        let body = if compression_threshold >= 0 {
            if data.len() >= compression_threshold as usize {
                let compressed = zlib_compress(&data);
                let mut w = Writer::new();
                w.write_varint(data.len() as i32);
                w.data.extend_from_slice(&compressed);
                w.data
            } else {
                let mut w = Writer::new();
                w.write_varint(0);
                w.data.extend_from_slice(&data);
                w.data
            }
        } else {
            data
        };

        let mut length_writer = Writer::new();
        length_writer.write_varint(body.len() as i32);
        let mut frame = length_writer.data;
        frame.extend_from_slice(&body);

        if let Some(enc) = encryption {
            enc.encrypt(&mut frame);
        }
        frame
    }

    /// Sizes that straddle every boundary
    fn sizes() -> Vec<usize> {
        vec![
            0, 1, 2, 125, 126, 127, 128, 129, 255, 256, 257, 1000, 16383, 16384,
        ]
    }

    fn check(compression_threshold: i32, encrypted: bool) {
        let mut codec = codec(compression_threshold, encrypted);
        let mut oracle_enc = encrypted.then(|| Encryption::new(&[7u8; 16]));
        let mut dst = BytesMut::new();
        let mut expected: Vec<u8> = Vec::new();

        for size in sizes() {
            for packet in [Blob::repetitive(size), Blob::varied(size)] {
                expected.extend_from_slice(&oracle_frame(
                    &packet,
                    compression_threshold,
                    &mut oracle_enc,
                ));
                codec.encode(packet, &mut dst).unwrap();
            }
        }

        assert_eq!(
            dst.len(),
            expected.len(),
            "stream length differs (threshold {compression_threshold}, encrypted {encrypted})"
        );
        assert_eq!(
            &dst[..],
            &expected[..],
            "stream differs (threshold {compression_threshold}, encrypted {encrypted})"
        );
    }

    #[test]
    fn it_frames_exactly_as_before_with_compression_off() {
        check(-1, false);
    }

    #[test]
    fn it_frames_exactly_as_before_below_and_above_the_threshold() {
        check(256, false);
    }

    #[test]
    fn it_frames_exactly_as_before_when_everything_compresses() {
        check(0, false);
    }

    #[test]
    fn it_frames_exactly_as_before_under_encryption() {
        check(-1, true);
        check(256, true);
    }

    #[test]
    fn the_scratch_buffers_are_reused_rather_than_regrown() {
        let mut codec = codec(256, false);
        let mut dst = BytesMut::new();

        codec.encode(Blob::varied(4096), &mut dst).unwrap();
        let (body_cap, compressed_cap) =
            (codec.encode_buf.capacity(), codec.compress_buf.capacity());
        assert!(body_cap >= 4096, "the body buffer did not grow");

        for _ in 0..50 {
            codec.encode(Blob::varied(4096), &mut dst).unwrap();
        }

        assert_eq!(codec.encode_buf.capacity(), body_cap, "body buffer regrew");
        assert_eq!(
            codec.compress_buf.capacity(),
            compressed_cap,
            "compression buffer regrew"
        );
    }
}

#[cfg(test)]
mod chunk_visibility_tests {
    use super::*;

    fn state_with(chunks: &[(i32, i32)]) -> PlayerState {
        let registry = ItemRegistry::new();
        let mut state = PlayerState::new(Uuid::nil(), "tester".to_string(), &registry);
        state.loaded_chunks = chunks.iter().copied().collect();
        state
    }

    #[test]
    fn a_position_inside_a_loaded_chunk_is_visible() {
        let state = state_with(&[(0, 0)]);
        for (x, z) in [(0, 0), (15, 15), (7, 3)] {
            assert!(state.has_chunk_at(x, z), "({x}, {z}) should be visible");
        }
    }

    #[test]
    fn a_position_outside_every_loaded_chunk_is_not() {
        let state = state_with(&[(0, 0)]);
        for (x, z) in [(16, 0), (0, 16), (-1, 0), (0, -1), (1000, 1000)] {
            assert!(!state.has_chunk_at(x, z), "({x}, {z}) should be hidden");
        }
    }

    #[test]
    fn negative_coordinates_map_to_the_chunk_below_zero() {
        let state = state_with(&[(-1, -1)]);
        assert!(state.has_chunk_at(-1, -1));
        assert!(state.has_chunk_at(-16, -16));
        assert!(!state.has_chunk_at(0, 0));
        assert!(!state.has_chunk_at(-17, -17));
    }

    #[test]
    fn a_client_with_nothing_loaded_sees_nothing() {
        let state = state_with(&[]);
        assert!(!state.has_chunk_at(0, 0));
        assert!(!state.has_chunk_at_pos(0.5, 0.5));
    }

    #[test]
    fn float_positions_floor_rather_than_truncate() {
        let state = state_with(&[(-1, -1)]);
        assert!(state.has_chunk_at_pos(-0.5, -0.5));
        assert!(!state.has_chunk_at_pos(0.5, 0.5));
    }

    #[test]
    fn a_position_on_a_chunk_border_belongs_to_the_higher_chunk() {
        let state = state_with(&[(1, 1)]);
        assert!(state.has_chunk_at_pos(16.0, 16.0));
        assert!(!state.has_chunk_at_pos(15.999, 15.999));
    }
}

#[cfg(test)]
mod decode_tests {
    use coral_protocol::packets::play::chat::ChatMessage;
    use coral_protocol::packets::play::keepalive::KeepAlive;
    use flate2::{Compression as FlateCompression, write::ZlibEncoder};
    use std::io::Write as _;

    use super::*;

    fn codec(compression_threshold: i32) -> Codec {
        Codec {
            registry: Arc::new(PacketRegistry::new()),
            pending_writes: 0,
            state: EnumProtocol::Play,
            encryption: None,
            compression_threshold,
            decrypted_buf: BytesMut::new(),
            encode_buf: Vec::new(),
            compress_buf: Vec::new(),
            compressor: Compress::new(Compression::default(), true),
        }
    }

    fn varint(value: i32, out: &mut Vec<u8>) {
        let mut v = value as u32;
        loop {
            if v & !0x7F == 0 {
                out.push(v as u8);
                return;
            }
            out.push((v & 0x7F) as u8 | 0x80);
            v >>= 7;
        }
    }

    fn body(id: i32, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        varint(id, &mut out);
        out.extend_from_slice(payload);
        out
    }

    fn varint_payload(value: i32) -> Vec<u8> {
        let mut out = Vec::new();
        varint(value, &mut out);
        out
    }

    fn string_payload(text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        varint(text.len() as i32, &mut out);
        out.extend_from_slice(text.as_bytes());
        out
    }

    fn frame(body: &[u8], compression_threshold: i32) -> Vec<u8> {
        let mut framed = Vec::new();
        if compression_threshold < 0 {
            varint(body.len() as i32, &mut framed);
            framed.extend_from_slice(body);
            return framed;
        }

        let mut envelope = Vec::new();
        if body.len() >= compression_threshold as usize {
            varint(body.len() as i32, &mut envelope);
            let mut encoder = ZlibEncoder::new(Vec::new(), FlateCompression::default());
            encoder.write_all(body).unwrap();
            envelope.extend_from_slice(&encoder.finish().unwrap());
        } else {
            varint(0, &mut envelope);
            envelope.extend_from_slice(body);
        }
        varint(envelope.len() as i32, &mut framed);
        framed.extend_from_slice(&envelope);
        framed
    }

    fn decode_one(codec: &mut Codec, bytes: &[u8]) -> Frame {
        let mut buf = BytesMut::from(bytes);
        codec
            .decode(&mut buf)
            .expect("decode should not error")
            .expect("a whole frame should yield a packet")
    }

    #[test]
    fn a_packet_survives_with_compression_off() {
        let mut codec = codec(-1);
        let bytes = frame(&body(0x00, &varint_payload(7)), -1);

        let frame = decode_one(&mut codec, &bytes);
        assert!(frame.is::<KeepAlive>());
        let ka: KeepAlive = frame.decode().expect("should decode as KeepAlive");
        assert_eq!(ka.id, 7);
    }

    #[test]
    fn a_packet_below_the_threshold_survives_the_uncompressed_envelope() {
        let threshold = 256;
        let mut codec = codec(threshold);
        let bytes = frame(&body(0x00, &varint_payload(9)), threshold);

        let frame = decode_one(&mut codec, &bytes);
        assert!(
            frame.is::<KeepAlive>(),
            "the envelope header was not advanced past, so the id was misread"
        );
        let ka: KeepAlive = frame.decode().expect("should decode as KeepAlive");
        assert_eq!(ka.id, 9);
    }

    #[test]
    fn a_packet_above_the_threshold_survives_decompression() {
        let threshold = 16;
        let mut codec = codec(threshold);
        let message = "x".repeat(400);
        let bytes = frame(&body(0x01, &string_payload(&message)), threshold);

        let frame = decode_one(&mut codec, &bytes);
        assert!(frame.is::<ChatMessage>());
        let chat: ChatMessage = frame.decode().expect("should decode as ChatMessage");
        assert_eq!(chat.message, message);
    }

    #[test]
    fn both_envelope_branches_agree_on_the_same_body() {
        let threshold = 64;
        let short = "hello";
        let long = "y".repeat(300);

        for message in [short.to_string(), long] {
            let body = body(0x01, &string_payload(&message));
            let compressed_path = body.len() >= threshold as usize;

            let mut codec = codec(threshold);
            let via_envelope = decode_one(&mut codec, &frame(&body, threshold));

            let mut plain = self::codec(-1);
            let via_plain = decode_one(&mut plain, &frame(&body, -1));

            let a: ChatMessage = via_envelope.decode().expect("envelope path");
            let b: ChatMessage = via_plain.decode().expect("plain path");
            assert_eq!(
                a.message,
                b.message,
                "paths disagreed (compressed={compressed_path}) for a {} byte body",
                body.len()
            );
            assert_eq!(a.message, message);
        }
    }

    #[test]
    fn two_frames_in_one_read_both_decode() {
        let mut codec = codec(-1);
        let mut bytes = frame(&body(0x00, &varint_payload(1)), -1);
        bytes.extend_from_slice(&frame(&body(0x00, &varint_payload(2)), -1));

        let mut buf = BytesMut::from(bytes.as_slice());
        let first = codec.decode(&mut buf).unwrap().expect("first packet");
        let second = codec.decode(&mut buf).unwrap().expect("second packet");

        assert_eq!(first.decode::<KeepAlive>().unwrap().id, 1);
        assert_eq!(second.decode::<KeepAlive>().unwrap().id, 2);
    }

    #[test]
    fn a_partial_frame_yields_nothing_and_waits() {
        let mut codec = codec(-1);
        let bytes = frame(&body(0x00, &varint_payload(5)), -1);

        let mut buf = BytesMut::from(&bytes[..bytes.len() - 2]);
        assert!(
            codec.decode(&mut buf).unwrap().is_none(),
            "an incomplete frame must not decode"
        );

        let mut rest = BytesMut::from(&bytes[bytes.len() - 2..]);
        let packet = codec
            .decode(&mut rest)
            .unwrap()
            .expect("the frame completes once the rest arrives");
        assert_eq!(packet.decode::<KeepAlive>().unwrap().id, 5);
    }
}
