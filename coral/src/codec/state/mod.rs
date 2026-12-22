use std::{collections::HashSet, path::Path, sync::Arc, time::Instant};

use coral::{Channels, JoinLeave};
use coral_config::Config;
use coral_protocol::packets::{
    handshake,
    login::{LoginSuccess, SetCompression},
    play::{
        PlayerAbilities, ResourcePackSend, SpawnPosition, SpawnPosition17,
        chat::builder::{ChatBuilder, ChatColor},
        entity::MetadataValue,
        game::{ChangeGameState, SetExperience, UpdateHealth},
        inventory::{Inventory, ItemStack, SetSlot, Slot, WindowItems, WindowType},
        join_game::JoinGame,
        movement::PlayerPositionAndLook,
        player_list::{PlayerListItem17, PlayerListItemAdd},
        scoreboard::{DisplayScoreboard, ScoreboardObjective, TeamPacket, UpdateScore},
    },
};
use coral_server::{
    bounding_box::EntityBounds,
    data_watcher::DataWatcher,
    effects::{ActiveEffect, EffectKind},
    enchantment::{self, effect::worn_epf, level_of},
    entity_tracker::{EntityTracker, TrackedEntity},
    experience::xp_to_level,
    fishing::{catch_experience, catch_pool, catch_stack, pool_for, total_weight, weighted_pick},
    items::{Item, ItemRegistry},
    player::{
        Player,
        registry::{PlayerRegistry, next_entity_id},
    },
    projectile::Projectile,
    scoreboard::{ScoreboardManager, team::TeamManager},
    tile_entities::TileEntityStore,
};
use coral_types::{EquipmentUpdate, GameMode, SoundEffect, ids::EMPTY_SLOT};
use coral_world::{
    blocks::fluid::Fluid,
    playerdata::{MAX_AIR_TICKS, load_player_data},
    spawn::{self, SpawnPos},
    weather::WeatherState,
    world::World,
};
use rand::RngExt;
use tokio::{
    net::TcpStream,
    sync::{RwLock, broadcast::Sender},
};
use tokio_util::codec::Framed;
use uuid::Uuid;

use crate::codec::{
    Codec, send_packet,
    state::{
        play::{open_slots::OpenSlots, send_chunks, send_spawn_player, send_weather},
        preplay::JoinRequest,
    },
};

pub mod play;
pub mod preplay;
pub mod throttle;

pub const ENDER_CHEST_SLOTS: usize = 27;

pub struct PlayerState {
    pub uuid: Uuid,
    pub entity_id: i32,
    pub gamemode: GameMode,
    pub held_item: Arc<dyn Item>,
    pub held_slot: u8,
    pub health: f32,
    pub food: i32,
    pub food_saturation: f32,
    pub food_exhaustion: f32,
    pub regen_timer: i32,
    pub absorption_hp: f32,
    pub active_effects: Vec<ActiveEffect>,
    pub is_dead: bool,
    pub is_sneaking: bool,
    pub is_sprinting: bool,
    pub is_flying: bool,
    pub was_on_ground: bool,
    pub latency_ms: (i32, i32),
    pub name: String,
    pub keep_alive_count: i32,
    pub last_sent_keep_alive: Option<(i32, std::time::Instant)>,
    pub inventory: Inventory,
    pub breaking_block: Option<(i32, i32, i32)>,
    pub breaking_started_tick: i64,
    pub breaking_required_ticks: u32,
    pub current_weather: WeatherState,
    pub client_brand: Option<String>,
    pub skin_parts: u8, // TODO: make enum
    pub tick_count: i64,
    pub chunk_x: i32,
    pub chunk_z: i32,
    pub loaded_chunks: HashSet<(i32, i32)>,
    pub fall_distance: f32,
    pub eating: Option<Instant>,
    pub bow_charging: Option<Instant>,
    pub fishing_hook_eid: Option<i32>,
    pub is_op: bool,
    pub first_position_received: bool,
    pub pending_teleport: Option<(f64, f64, f64)>,
    pub pending_teleport_at: Option<Instant>,
    pub xp_level: i32,
    pub xp_total: i32,
    pub xp_progress: f32, // 0.0 to 1.0
    pub is_sleeping: bool,
    pub bed_spawn: Option<(i32, i32, i32)>,
    pub open_window: Option<WindowType>,
    pub window_id_counter: u8,
    pub cursor_item: Option<ItemStack>,
    pub open_slots: OpenSlots,
    pub open_window_block: u8,
    pub ender_items: Vec<Option<ItemStack>>,
    pub drag: Option<crate::codec::state::play::drag::Drag>,
    pub editing_sign: Option<(i32, i32, i32)>,
    pub last_message_from: Option<String>,
    pub last_position: (f64, f64, f64),
    pub last_position_tick: Instant,
    pub velocity: (f64, f64, f64), // blocks per tick, smoothed
    pub air_ticks: i16,
    pub last_sent_air_tick: i16,
    pub fire_ticks: i16,
    pub arrows_stuck: u8,
    pub arrow_hit_timer: i32,
    pub watcher: DataWatcher,
    pub in_lava: bool,
    pub pending_catch: Option<(f64, f64, f64, ItemStack, i32)>,
}
impl PlayerState {
    pub fn has_chunk_at(&self, x: i32, z: i32) -> bool {
        self.loaded_chunks.contains(&(x >> 4, z >> 4))
    }

    pub fn has_chunk_at_pos(&self, x: f64, z: f64) -> bool {
        self.has_chunk_at(x.floor() as i32, z.floor() as i32)
    }

    pub fn new(uuid: Uuid, name: String, item_registry: &ItemRegistry) -> Self {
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
            open_slots: OpenSlots::default(),
            open_window_block: 0,
            ender_items: vec![None; ENDER_CHEST_SLOTS],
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
            pending_catch: None,
        }
    }

    pub fn await_teleport(&mut self, x: f64, y: f64, z: f64) {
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

    fn unbreaking_spend(slot: &ItemStack, cost: i16) -> i16 {
        let unbreaking =
            coral_server::enchantment::level_of(slot, coral_server::enchantment::UNBREAKING);
        if unbreaking == 0 {
            return cost;
        }
        let mut spent = 0;
        for _ in 0..cost.max(0) {
            let roll = rand::rng().random_range(0..=unbreaking);
            if coral_server::enchantment::effect::unbreaking_spends_durability(unbreaking, roll) {
                spent += 1;
            }
        }
        spent
    }

    fn damage_armor(&mut self, cost: i16, item_registry: &Arc<ItemRegistry>) -> Vec<(usize, bool)> {
        let mut changed = Vec::new();

        for idx in Inventory::ARMOR_SLOTS {
            let Some(slot) = self.inventory.slots[idx].as_mut() else {
                continue;
            };
            let Some(max_dur) = item_registry.max_durability(slot.item_id) else {
                continue;
            };
            let spent = Self::unbreaking_spend(slot, cost);
            if spent == 0 {
                continue;
            }
            slot.metadata += spent;
            let broke = slot.metadata >= max_dur;
            if broke {
                self.inventory.slots[idx] = None;
            }
            changed.push((idx, broke));
        }
        changed
    }

    fn damage_item(&mut self, cost: i16, item_registry: &Arc<ItemRegistry>) -> bool {
        let slot_idx = self.held_slot as usize;
        let Some(slot) = self.inventory.slots[slot_idx].as_mut() else {
            return false;
        };

        let Some(max_dur) = item_registry.max_durability(slot.item_id) else {
            return false;
        };

        let spent = Self::unbreaking_spend(slot, cost);
        if spent == 0 {
            return false;
        }
        slot.metadata += spent;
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

        let worn = [
            self.inventory.slots[Inventory::ARMOR_HELMET].as_ref(),
            self.inventory.slots[Inventory::ARMOR_CHESTPLATE].as_ref(),
            self.inventory.slots[Inventory::ARMOR_LEGGINGS].as_ref(),
            self.inventory.slots[Inventory::ARMOR_BOOTS].as_ref(),
        ];
        let epf = worn_epf(&worn);
        let thorns = worn
            .iter()
            .flatten()
            .map(|stack| level_of(stack, enchantment::THORNS))
            .max()
            .unwrap_or(0);

        player_registry
            .update_armor(&self.uuid, helmet, chest, legs, boots, epf, thorns)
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
        let caught = {
            let mut held = projectiles.write().await;
            let catch = held
                .iter()
                .find(|p| p.entity_id == hook_eid)
                .filter(|p| p.hook().is_some_and(|hook| hook.catchable_ticks > 0))
                .map(|p| {
                    let hook = p.hook().expect("filtered to hooks above");
                    (p.x, p.y, p.z, hook.luck_of_the_sea, hook.lure)
                });
            held.retain(|p| p.entity_id != hook_eid);
            catch
        };
        despawn_tx.send(vec![hook_eid]).ok();
        if let Some((hx, hy, hz, luck, lure)) = caught {
            let pool = catch_pool(rand::rng().random(), luck, lure);
            let table = pool_for(pool);
            let roll = rand::rng().random_range(0..total_weight(table));
            if let Some((item_id, metadata, _)) = weighted_pick(table, roll) {
                self.pending_catch = Some((
                    hx,
                    hy,
                    hz,
                    catch_stack(item_id, metadata),
                    catch_experience(rand::rng().random_range(0..6)),
                ))
            }
        }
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

#[allow(clippy::too_many_arguments)]
pub async fn make_player_join(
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
        for (packet_slot, stack) in &d.inventory {
            if let Some(idx) = Inventory::packet_to_internal(*packet_slot) {
                state.inventory.slots[idx] = Some(stack.clone());
            }
        }

        state.ender_items = d.ender_items.clone();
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
