pub const FLAME_ARROW_BURN_TICKS: u32 = 100;
pub const FLAME_TARGET_BURN_TICKS: u32 = 5 * 20;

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

pub fn looting_extra_max(level: u8) -> u8 {
    level
}
