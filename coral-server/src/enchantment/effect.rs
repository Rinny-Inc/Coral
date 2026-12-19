use coral_protocol::packets::play::inventory::ItemStack;

pub const FLAME_ARROW_BURN_TICKS: u32 = 100;
pub const FLAME_TARGET_BURN_TICKS: u32 = 5 * 20;
pub const THORNS_EXTRA_DURABILITY: i16 = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Harm {
    Generic,
    Projectile,
    Fire,
    Blast,
    Fall,
}
impl Harm {
    pub const fn slot(self) -> usize {
        match self {
            Harm::Generic => 0,
            Harm::Fire => 1,
            Harm::Fall => 2,
            Harm::Blast => 3,
            Harm::Projectile => 4,
        }
    }

    pub const ALL: [Harm; 5] = [
        Harm::Generic,
        Harm::Fire,
        Harm::Fall,
        Harm::Blast,
        Harm::Projectile,
    ];
}

/// Enchantment Protection Factor one worn piece contributes
pub fn piece_epf(enchantment: i16, level: u8, harm: Harm) -> i32 {
    if level == 0 {
        return 0;
    }
    let modifier = match (enchantment, harm) {
        (super::PROTECTION, _) => 0.75,
        (super::FIRE_PROTECTION, Harm::Fire) => 1.25,
        (super::BLAST_PROTECTION, Harm::Blast) => 1.5,
        (super::PROJECTILE_PROTECTION, Harm::Projectile) => 1.5,
        (super::FEATHER_FALLING, Harm::Fall) => 2.5,
        _ => return 0,
    };
    let level = level as f32;
    let base = (6.0 + level * level) / 3.0;
    (base * modifier).floor() as i32
}

pub fn apply_protection(damage: f32, total_epf: i32, roll: f32) -> f32 {
    if total_epf <= 0 {
        return damage;
    }
    let capped = total_epf.min(25) as f32;
    let effective = (capped * (0.5 + 0.5 * roll.clamp(0.0, 1.0))).ceil() as i32;
    let points = effective.min(20) as f32;
    damage * (1.0 - points * 0.04)
}

pub fn worn_epf(pieces: &[Option<&ItemStack>; 4]) -> [i32; 5] {
    let mut totals = [0; 5];
    for harm in Harm::ALL {
        let mut total = 0;
        for piece in pieces.iter().flatten() {
            for (id, level) in super::enchantments_of(piece) {
                total += piece_epf(id, level, harm);
            }
        }
        totals[harm.slot()] = total;
    }
    totals
}

pub fn sharpness_damage(level: u8) -> f32 {
    level as f32 * 1.25
}

pub fn damage_type_bonus(level: u8) -> f32 {
    level as f32 * 2.5
}

pub fn fire_aspect_ticks(level: u8) -> u32 {
    level as u32 * 4 * 20
}

pub fn punch_impulse(strength: u8, vx: f64, vz: f64) -> Option<(f64, f64, f64)> {
    if strength == 0 {
        return None;
    }
    let horizontal = (vx * vx + vz * vz).sqrt();
    if horizontal <= 0.0 {
        return None;
    }
    let scale = strength as f64 * 0.6 / horizontal;
    Some((vx * scale, 0.1, vz * scale))
}

pub fn knockback_impulse(level: u8, dx: f64, dz: f64) -> Option<(f64, f64, f64)> {
    if level == 0 {
        return None;
    }
    let horizontal = (dx * dx + dz * dz).sqrt();
    if horizontal <= 0.0 {
        return None;
    }
    let scale = level as f64 * 0.5 / horizontal;
    Some((dx * scale, 0.1, dz * scale))
}

pub fn efficiency_bonus(level: u8) -> f32 {
    if level == 0 {
        return 0.0;
    }
    (level as f32) * (level as f32) + 1.0
}

pub fn unbreaking_spends_durability(level: u8, roll: u8) -> bool {
    level == 0 || roll == 0
}

pub fn fortune_multiplier(level: u8, roll: u8) -> u8 {
    if level == 0 {
        return 1;
    }
    let drawn = roll as i32 - 1;
    drawn.max(0) as u8 + 1
}

/// Whether Thorns answer this hit
pub fn thorns_procs(level: u8, roll: f32) -> bool {
    level > 0 && roll < 0.15 * level as f32
}

pub fn thorns_damage(level: u8, four_roll: u8) -> f32 {
    if level > 10 {
        (level - 10) as f32
    } else {
        1.0 + (four_roll % 4) as f32
    }
}

pub fn respiration_spend_air(level: u8, roll: u8) -> bool {
    level == 0 || roll.is_multiple_of((level as u16 + 1) as u8)
}

pub fn looting_extra_max(level: u8) -> u8 {
    level
}
