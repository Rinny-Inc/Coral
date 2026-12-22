use coral_protocol::packets::play::inventory::ItemStack;
use coral_types::nbt::NbtTag;

/// One entry of a vanilla `Items` or `Inventory` list
pub fn item_entry(slot: i16, stack: &ItemStack) -> NbtTag {
    let mut fields = vec![
        ("Slot".to_string(), NbtTag::Byte(slot as i8)),
        ("id".to_string(), NbtTag::Int(stack.item_id as i32)),
        ("Count".to_string(), NbtTag::Byte(stack.count as i8)),
        ("Damage".to_string(), NbtTag::Short(stack.metadata)),
    ];
    if let Some(tag) = &stack.nbt {
        fields.push(("tag".to_string(), tag.clone()));
    }
    NbtTag::Compound(fields)
}

/// The slot and the stack an entry describes
///
/// Returns `None` for an entry with no item in it
pub fn read_item_entry(entry: &NbtTag) -> Option<(i16, ItemStack)> {
    let item_id = entry.get("id").and_then(|t| t.as_i32())? as i16;
    if item_id == -1 {
        return None;
    }
    let slot = entry.get("Slot").and_then(|t| t.as_i8()).unwrap_or(0) as i16;
    Some((
        slot,
        ItemStack {
            item_id,
            count: entry.get("Count").and_then(|t| t.as_i8()).unwrap_or(0) as u8,
            metadata: entry
                .get("Damage")
                .and_then(|t| t.as_i16_val())
                .unwrap_or(0),
            durability: 0,
            nbt: entry.get("tag").cloned(),
        },
    ))
}

/// Reads a whole `Items` list into a container of `size` slots
pub fn read_items(list: Option<&Vec<NbtTag>>, size: usize) -> Vec<Option<ItemStack>> {
    let mut items = vec![None; size];
    for entry in list.into_iter().flatten() {
        if let Some((slot, stack)) = read_item_entry(entry)
            && (slot as usize) < size
        {
            items[slot as usize] = Some(stack);
        }
    }
    items
}

/// Writes a container out leaving empty slots out of the list
pub fn write_items(items: &[Option<ItemStack>]) -> Vec<NbtTag> {
    items
        .iter()
        .enumerate()
        .filter_map(|(slot, item)| Some(item_entry(slot as i16, item.as_ref()?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enchanted_sword() -> ItemStack {
        let ench = NbtTag::List(
            10,
            vec![NbtTag::Compound(vec![
                ("id".to_string(), NbtTag::Short(16)),
                ("lvl".to_string(), NbtTag::Short(4)),
            ])],
        );
        ItemStack {
            item_id: 276,
            count: 1,
            metadata: 12,
            durability: 0,
            nbt: Some(NbtTag::Compound(vec![("ench".to_string(), ench)])),
        }
    }

    #[test]
    fn an_enchantment_survives_the_round_trip() {
        let (slot, read) = read_item_entry(&item_entry(7, &enchanted_sword())).expect("an item");

        assert_eq!(slot, 7);
        assert_eq!(read.item_id, 276);
        assert_eq!(read.metadata, 12, "the damage it had taken");

        let ench = read
            .nbt
            .as_ref()
            .and_then(|t| t.get("ench"))
            .and_then(|t| t.as_list())
            .expect("the enchantment list");
        assert_eq!(ench.len(), 1);
        assert_eq!(ench[0].get("id").and_then(|t| t.as_i16_val()), Some(16));
        assert_eq!(ench[0].get("lvl").and_then(|t| t.as_i16_val()), Some(4));
    }

    #[test]
    fn a_plain_item_is_written_without_a_tag() {
        let stone = ItemStack {
            item_id: 1,
            count: 64,
            metadata: 0,
            durability: 0,
            nbt: None,
        };
        let entry = item_entry(0, &stone);
        assert!(entry.get("tag").is_none(), "no empty tag compound");

        let (_, read) = read_item_entry(&entry).expect("an item");
        assert_eq!((read.item_id, read.count), (1, 64));
        assert!(read.nbt.is_none());
    }

    #[test]
    fn an_empty_entry_is_not_an_item() {
        assert!(
            read_item_entry(&NbtTag::Compound(vec![("id".to_string(), NbtTag::Int(-1))])).is_none()
        );
        assert!(read_item_entry(&NbtTag::Compound(vec![])).is_none());
    }

    #[test]
    fn holes_are_left_out_and_slots_put_items_back() {
        let mut items = vec![None; 27];
        items[0] = Some(enchanted_sword());
        items[26] = Some(enchanted_sword());

        let written = write_items(&items);
        assert_eq!(written.len(), 2, "only the two that hold something");

        let read = read_items(Some(&written), 27);
        assert!(read[0].is_some() && read[26].is_some());
        assert_eq!(read.iter().filter(|i| i.is_some()).count(), 2);
        assert!(read[0].as_ref().unwrap().nbt.is_some(), "still enchanted");
    }

    #[test]
    fn a_slot_past_the_end_is_dropped_rather_than_panicking() {
        let written = vec![item_entry(40, &enchanted_sword())];
        let read = read_items(Some(&written), 27);
        assert!(read.iter().all(|i| i.is_none()));
    }
}
