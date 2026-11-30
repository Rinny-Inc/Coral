pub mod armor;
pub mod drop_physics;
pub mod drops;
pub mod food;
pub mod physics;
pub mod potions;
pub mod registry;
pub mod swords;
pub mod tools;

use coral_types::ToolMaterial;
pub use registry::ItemRegistry;

use crate::items::armor::ArmorSlot;

pub trait Item: Send + Sync {
    fn id(&self) -> i16;

    fn attack_damage(&self) -> f32 {
        1.0
    }

    fn food_value(&self) -> Option<(i32, f32)> {
        None
    }

    fn max_stack_size(&self) -> u8 {
        64
    }

    fn max_durability(&self) -> Option<i16> {
        None
    }

    fn durability_cost_on_break(&self) -> i16 {
        1
    }

    fn durability_cost_on_attack(&self) -> i16 {
        2
    }

    fn mining_speed(&self, _block_id: u8) -> f32 {
        1.0
    }

    fn on_use(&self) -> Option<UseAction> {
        if self.food_value().is_some() {
            Some(UseAction::Eat)
        } else {
            None
        }
    }

    fn tool_material(&self) -> Option<ToolMaterial> {
        None
    }

    fn armor_defense(&self) -> Option<i32> {
        None
    }
    fn armor_slot(&self) -> Option<ArmorSlot> {
        None
    }
}

pub struct UnknownItem(pub i16);
impl Item for UnknownItem {
    fn id(&self) -> i16 {
        self.0
    }
}

pub struct EmptyHand;
impl Item for EmptyHand {
    fn id(&self) -> i16 {
        -1
    }
    fn max_stack_size(&self) -> u8 {
        1
    }
    fn attack_damage(&self) -> f32 {
        1.0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum UseAction {
    Eat,
    Bow,
    Block,
}
