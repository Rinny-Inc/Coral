use std::collections::{HashMap, HashSet};

use coral_protocol::packets::play::entity::TileEntity;
use coral_types::nbt::NbtTag;
use coral_world::{anvil::tile_entity_to_nbt, world::World};
use tokio::sync::RwLock;

pub type TilePos = (i32, i32, i32);

pub fn chunk_of(pos: TilePos) -> (i32, i32) {
    (pos.0 >> 4, pos.2 >> 4)
}

#[derive(Debug, Default)]
pub struct TileEntityStore {
    by_chunk: HashMap<(i32, i32), HashMap<TilePos, TileEntity>>,
    // TODO: Would it be better to put every TilePos in a single Set?
    /// Position of `TileEntity::Furnace` entries for the furnace tick
    furnaces: HashSet<TilePos>,
    /// Position of `TileEntity::Brewing` entries for the brewing tick
    brewing_stands: HashSet<TilePos>,
    dirty: HashSet<(i32, i32)>,
    len: usize,
}
impl TileEntityStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Number of chunks holding at least one tile entity
    pub fn chunk_count(&self) -> usize {
        self.by_chunk.len()
    }

    pub fn get(&self, pos: &TilePos) -> Option<&TileEntity> {
        self.by_chunk.get(&chunk_of(*pos))?.get(pos)
    }

    pub fn get_mut(&mut self, pos: &TilePos) -> Option<&mut TileEntity> {
        let tile = self.by_chunk.get_mut(&chunk_of(*pos))?.get_mut(pos)?;
        self.dirty.insert(chunk_of(*pos));
        Some(tile)
    }

    pub fn contains(&self, pos: &TilePos) -> bool {
        self.get(pos).is_some()
    }

    pub fn insert(&mut self, pos: TilePos, tile: TileEntity) -> Option<TileEntity> {
        if matches!(tile, TileEntity::Furnace { .. }) {
            self.furnaces.insert(pos);
        } else {
            self.furnaces.remove(&pos);
        }
        if matches!(tile, TileEntity::Brewing { .. }) {
            self.brewing_stands.insert(pos);
        } else {
            self.brewing_stands.remove(&pos);
        }

        let previous = self
            .by_chunk
            .entry(chunk_of(pos))
            .or_default()
            .insert(pos, tile);

        if previous.is_none() {
            self.len += 1;
        }
        self.dirty.insert(chunk_of(pos));
        previous
    }

    pub fn remove(&mut self, pos: &TilePos) -> Option<TileEntity> {
        let chunk_key = chunk_of(*pos);
        let chunk = self.by_chunk.get_mut(&chunk_key)?;
        let removed = chunk.remove(pos);

        if removed.is_some() {
            self.len -= 1;
            self.furnaces.remove(pos);
            self.brewing_stands.remove(pos);
            if chunk.is_empty() {
                self.by_chunk.remove(&chunk_key);
            }
            self.dirty.insert(chunk_key);
        }
        removed
    }

    pub fn forget_chunk(&mut self, chunk: (i32, i32)) -> usize {
        let Some(tiles) = self.by_chunk.remove(&chunk) else {
            return 0;
        };
        for pos in tiles.keys() {
            self.furnaces.remove(pos);
            self.brewing_stands.remove(pos);
        }
        self.len -= tiles.len();
        tiles.len()
    }

    pub fn is_chunk_dirty(&self, chunk: &(i32, i32)) -> bool {
        self.dirty.contains(chunk)
    }

    pub fn loaded_chunks(&self) -> Vec<(i32, i32)> {
        self.by_chunk.keys().copied().collect()
    }

    pub fn get_or_insert(&mut self, pos: TilePos, default: TileEntity) -> &mut TileEntity {
        if !self.contains(&pos) {
            self.insert(pos, default);
        }
        self.get_mut(&pos).expect("just inserted")
    }

    pub fn in_chunk(&self, cx: i32, cz: i32) -> impl Iterator<Item = (&TilePos, &TileEntity)> {
        self.by_chunk
            .get(&(cx, cz))
            .into_iter()
            .flat_map(|chunk| chunk.iter())
    }

    pub fn iter(&self) -> impl Iterator<Item = (&TilePos, &TileEntity)> {
        self.by_chunk.values().flat_map(|chunk| chunk.iter())
    }

    pub fn chunks(&self) -> impl Iterator<Item = (&(i32, i32), &HashMap<TilePos, TileEntity>)> {
        self.by_chunk.iter()
    }

    pub fn furnace_positions(&self) -> impl Iterator<Item = TilePos> {
        self.furnaces.iter().copied()
    }
    pub fn brewing_positions(&self) -> impl Iterator<Item = TilePos> {
        self.brewing_stands.iter().copied()
    }

    pub fn furnace_count(&self) -> usize {
        self.furnaces.len()
    }

    pub fn take_dirty(&mut self) -> Vec<(i32, i32)> {
        self.dirty.drain().collect()
    }

    pub fn dirty_chunks(&self) -> impl Iterator<Item = (i32, i32)> {
        self.dirty.iter().copied()
    }
}

pub fn nbt_by_chunk(
    store: &TileEntityStore,
    wanted: &HashSet<(i32, i32)>,
) -> HashMap<(i32, i32), Vec<NbtTag>> {
    store
        .chunks()
        .filter(|(chunk, _)| wanted.contains(chunk))
        .map(|(chunk, tiles)| {
            let nbt = tiles
                .iter()
                .filter_map(|((x, y, z), tile)| tile_entity_to_nbt(*x, *y, *z, tile))
                .collect();
            (*chunk, nbt)
        })
        .collect()
}

pub async fn prepare_save(
    world: &World,
    tile_entities: &RwLock<TileEntityStore>,
) -> HashMap<(i32, i32), Vec<NbtTag>> {
    let mut wanted: HashSet<(i32, i32)> = world.blocks.dirty_chunks.read().await.clone();

    let (by_chunk, changed) = {
        let mut all_tiles = tile_entities.write().await;
        let changed = all_tiles.take_dirty();
        wanted.extend(changed.iter().copied());
        let by_chunk = nbt_by_chunk(&all_tiles, &wanted);
        (by_chunk, changed)
    };
    for (cx, cz) in changed {
        world.blocks.mark_chunk_dirty(cx, cz).await;
    }
    by_chunk
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sign(text: &str) -> TileEntity {
        TileEntity::Sign {
            lines: [
                text.to_string(),
                String::new(),
                String::new(),
                String::new(),
            ],
        }
    }

    fn furnace() -> TileEntity {
        TileEntity::Furnace {
            input: None,
            fuel: None,
            output: None,
            burn_ticks: 0,
            burn_ticks_total: 0,
            cook_ticks: 0,
            viewers: 0,
        }
    }

    #[test]
    fn negative_coordinates_floor_into_the_right_chunk() {
        assert_eq!(chunk_of((0, 64, 0)), (0, 0));
        assert_eq!(chunk_of((15, 64, 15)), (0, 0));
        assert_eq!(chunk_of((16, 64, 16)), (1, 1));
        assert_eq!(chunk_of((-1, 64, -1)), (-1, -1));
        assert_eq!(chunk_of((-16, 64, -16)), (-1, -1));
        assert_eq!(chunk_of((-17, 64, -17)), (-2, -2));
    }

    #[test]
    fn a_tile_is_found_by_position_and_by_chunk() {
        let mut store = TileEntityStore::new();
        store.insert((20, 64, -3), sign("hello"));

        assert!(store.get(&(20, 64, -3)).is_some());
        assert_eq!(store.in_chunk(1, -1).count(), 1);
        assert_eq!(store.in_chunk(0, 0).count(), 0, "wrong chunk");
        assert_eq!(store.len(), 1);
    }

    #[test]
    fn in_chunk_returns_only_that_chunks_tiles() {
        let mut store = TileEntityStore::new();
        store.insert((1, 64, 1), sign("a"));
        store.insert((2, 70, 3), sign("b"));
        store.insert((20, 64, 1), sign("c"));
        store.insert((-1, 64, -1), sign("d"));

        let mut origin: Vec<&TilePos> = store.in_chunk(0, 0).map(|(pos, _)| pos).collect();
        origin.sort();
        assert_eq!(origin, vec![&(1, 64, 1), &(2, 70, 3)]);

        assert_eq!(store.in_chunk(1, 0).count(), 1);
        assert_eq!(store.in_chunk(-1, -1).count(), 1);
        assert_eq!(store.len(), 4);
    }

    #[test]
    fn removing_the_last_tile_drops_the_chunk() {
        let mut store = TileEntityStore::new();
        store.insert((100, 64, 100), sign("x"));
        store.insert((101, 64, 100), sign("y"));
        assert_eq!(store.chunk_count(), 1);

        store.remove(&(100, 64, 100));
        assert_eq!(store.chunk_count(), 1, "one tile still there");

        store.remove(&(101, 64, 100));
        assert_eq!(store.chunk_count(), 0, "empty chunk map left behind");
        assert!(store.is_empty());
    }

    #[test]
    fn replacing_a_tile_does_not_double_count_it() {
        let mut store = TileEntityStore::new();
        store.insert((5, 64, 5), sign("first"));
        let previous = store.insert((5, 64, 5), sign("second"));

        assert!(previous.is_some(), "the old tile should be handed back");
        assert_eq!(store.len(), 1);
        assert_eq!(store.in_chunk(0, 0).count(), 1);
    }

    #[test]
    fn removing_something_that_is_not_there_changes_nothing() {
        let mut store = TileEntityStore::new();
        store.insert((5, 64, 5), sign("x"));

        assert!(store.remove(&(6, 64, 5)).is_none(), "same chunk, no tile");
        assert!(store.remove(&(600, 64, 500)).is_none(), "no such chunk");
        assert_eq!(store.len(), 1);
    }

    #[test]
    fn the_furnace_index_tracks_inserts_and_removes() {
        let mut store = TileEntityStore::new();
        store.insert((0, 64, 0), furnace());
        store.insert((1, 64, 0), sign("not a furnace"));
        store.insert((2, 64, 0), furnace());

        let mut found: Vec<TilePos> = store.furnace_positions().collect();
        found.sort();
        assert_eq!(found, vec![(0, 64, 0), (2, 64, 0)]);

        store.remove(&(0, 64, 0));
        assert_eq!(store.furnace_count(), 1);

        store.insert((2, 64, 0), sign("replaced"));
        assert_eq!(store.furnace_count(), 0);
    }

    #[test]
    fn the_furnace_index_survives_mutation_through_get_mut() {
        let mut store = TileEntityStore::new();
        store.insert((0, 64, 0), furnace());

        if let Some(TileEntity::Furnace { burn_ticks, .. }) = store.get_mut(&(0, 64, 0)) {
            *burn_ticks = 200;
        } else {
            panic!("expected a furnace");
        }

        assert_eq!(store.furnace_count(), 1);
        assert!(matches!(
            store.get(&(0, 64, 0)),
            Some(TileEntity::Furnace {
                burn_ticks: 200,
                ..
            })
        ));
    }

    #[test]
    fn get_or_insert_only_inserts_when_absent() {
        let mut store = TileEntityStore::new();

        store.get_or_insert((7, 64, 7), sign("created"));
        assert_eq!(store.len(), 1);

        store.get_or_insert((7, 64, 7), sign("should not replace"));
        assert_eq!(store.len(), 1);
        match store.get(&(7, 64, 7)) {
            Some(TileEntity::Sign { lines }) => assert_eq!(lines[0], "created"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn iter_and_chunks_agree_with_len() {
        let mut store = TileEntityStore::new();
        for i in 0..50i32 {
            store.insert((i * 7, 64, i * 13), sign("x"));
        }

        assert_eq!(store.iter().count(), store.len());
        let via_chunks: usize = store.chunks().map(|(_, tiles)| tiles.len()).sum();
        assert_eq!(via_chunks, store.len());
    }

    #[test]
    fn a_chunk_lookup_does_not_grow_with_the_rest_of_the_world() {
        let mut store = TileEntityStore::new();
        store.insert((0, 64, 0), sign("target"));

        for i in 1..20_000i32 {
            store.insert((i * 16, 64, i * 16), sign("elsewhere"));
        }

        assert_eq!(store.len(), 20_000);
        assert_eq!(
            store.in_chunk(0, 0).count(),
            1,
            "the origin chunk still holds exactly one tile"
        );
        assert_eq!(store.chunk_count(), 20_000);
    }

    #[test]
    fn an_insert_flags_the_chunk() {
        let mut store = TileEntityStore::new();
        store.insert((3, 64, 5), sign("hello"));
        assert_eq!(store.take_dirty(), vec![(0, 0)]);
    }

    #[test]
    fn a_mutable_borrow_flags_the_chunk() {
        let mut store = TileEntityStore::new();
        store.insert((20, 64, 36), sign("hello"));
        store.take_dirty();

        assert!(store.get_mut(&(20, 64, 36)).is_some());
        assert_eq!(store.take_dirty(), vec![(1, 2)]);
    }

    #[test]
    fn a_read_does_not_flag_the_chunk() {
        let mut store = TileEntityStore::new();
        store.insert((3, 64, 5), sign("hello"));
        store.take_dirty();

        assert!(store.get(&(3, 64, 5)).is_some());
        assert!(store.contains(&(3, 64, 5)));
        assert_eq!(store.in_chunk(0, 0).count(), 1);
        assert_eq!(store.iter().count(), 1);
        assert!(store.take_dirty().is_empty());
    }

    #[test]
    fn a_borrow_of_a_missing_tile_flags_nothing() {
        let mut store = TileEntityStore::new();

        assert!(store.get_mut(&(3, 64, 5)).is_none());
        assert!(store.take_dirty().is_empty());
    }

    #[test]
    fn a_removal_flags_the_chunk_it_emptied() {
        let mut store = TileEntityStore::new();
        store.insert((3, 64, 5), sign("hello"));
        store.take_dirty();

        assert!(store.remove(&(3, 64, 5)).is_some());
        assert_eq!(store.chunk_count(), 0);
        assert_eq!(store.take_dirty(), vec![(0, 0)]);
    }

    #[test]
    fn a_removal_that_removed_nothing_flags_nothing() {
        let mut store = TileEntityStore::new();
        store.insert((3, 64, 5), sign("hello"));
        store.take_dirty();

        assert!(store.remove(&(3, 64, 9)).is_none());
        assert!(store.remove(&(300, 64, 900)).is_none());
        assert!(store.take_dirty().is_empty());
    }

    #[test]
    fn get_or_insert_flags_the_chunk_either_way() {
        let mut store = TileEntityStore::new();

        store.get_or_insert((3, 64, 5), sign("fresh"));
        assert_eq!(store.take_dirty(), vec![(0, 0)]);

        store.get_or_insert((3, 64, 5), sign("ignored"));
        assert_eq!(store.take_dirty(), vec![(0, 0)]);
    }

    #[test]
    fn changed_chunks_accumulate_until_taken() {
        let mut store = TileEntityStore::new();
        store.insert((3, 64, 5), sign("a"));
        store.insert((-1, 64, -1), sign("b"));
        store.insert((20, 64, 5), sign("c"));

        let mut dirty = store.take_dirty();
        dirty.sort_unstable();
        assert_eq!(dirty, vec![(-1, -1), (0, 0), (1, 0)]);

        assert!(store.take_dirty().is_empty());
    }

    #[test]
    fn taking_does_not_lose_a_change_made_after_it() {
        let mut store = TileEntityStore::new();
        store.insert((3, 64, 5), sign("a"));
        assert_eq!(store.take_dirty(), vec![(0, 0)]);

        store.insert((4, 64, 5), sign("b"));
        assert_eq!(store.dirty_chunks().collect::<Vec<_>>(), vec![(0, 0)]);
    }
}

#[cfg(test)]
mod eviction_tests {
    use super::*;
    use coral_protocol::packets::play::entity::TileEntity;

    fn sign(n: &str) -> TileEntity {
        TileEntity::Sign {
            lines: [n.to_string(), String::new(), String::new(), String::new()],
        }
    }

    #[test]
    fn forgetting_a_chunk_drops_its_entries_and_its_count() {
        let mut store = TileEntityStore::new();
        store.insert((1, 64, 1), sign("a"));
        store.insert((2, 64, 2), sign("b"));
        store.insert((100, 64, 100), sign("far"));
        assert_eq!(store.len(), 3);

        let dropped = store.forget_chunk((0, 0));

        assert_eq!(dropped, 2, "both tiles in chunk 0,0");
        assert_eq!(store.len(), 1);
        assert!(store.get(&(1, 64, 1)).is_none());
        assert!(
            store.get(&(100, 64, 100)).is_some(),
            "other chunks untouched"
        );
        assert_eq!(store.chunk_count(), 1);
    }

    #[test]
    fn forgetting_a_chunk_does_not_mark_it_dirty() {
        let mut store = TileEntityStore::new();
        store.insert((1, 64, 1), sign("a"));
        store.take_dirty();
        assert!(!store.is_chunk_dirty(&(0, 0)));

        store.forget_chunk((0, 0));

        assert!(
            !store.is_chunk_dirty(&(0, 0)),
            "a forgotten chunk must not be queued for rewriting"
        );
        assert!(store.take_dirty().is_empty());
    }

    #[test]
    fn a_changed_chunk_reports_itself_dirty_so_it_is_not_evicted() {
        let mut store = TileEntityStore::new();
        store.take_dirty();
        store.insert((5, 64, 5), sign("new"));

        assert!(store.is_chunk_dirty(&(0, 0)));
    }

    #[test]
    fn forgetting_a_chunk_that_holds_nothing_is_a_no_op() {
        let mut store = TileEntityStore::new();
        store.insert((1, 64, 1), sign("a"));

        assert_eq!(store.forget_chunk((9, 9)), 0);
        assert_eq!(store.len(), 1);
    }

    #[test]
    fn a_forgotten_furnace_leaves_the_tick_list() {
        let mut store = TileEntityStore::new();
        store.insert(
            (3, 64, 3),
            TileEntity::Furnace {
                input: None,
                fuel: None,
                output: None,
                burn_ticks: 0,
                burn_ticks_total: 0,
                cook_ticks: 0,
                viewers: 0,
            },
        );
        assert_eq!(store.furnace_count(), 1);

        store.forget_chunk((0, 0));

        assert_eq!(
            store.furnace_count(),
            0,
            "a forgotten furnace is not ticked"
        );
    }
}
