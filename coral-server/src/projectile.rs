use coral_types::{SPLASH_POTION_BIT, ids::items, nbt::NbtTag};

use crate::entity_sync::{
    ARROW_SYNC_TICKS, ENDER_EYE_SYNC_TICKS, FISHING_HOOK_SYNC_TICKS, THROWN_SYNC_TICKS,
};

pub const THROW_SPEED: f64 = 1.5;
pub const POTION_THROW_SPEED: f64 = 0.5;

pub const LOB_PITCH_OFFSET: f32 = -20.0;
const THROW_SPREAD: f64 = 0.007_499_999_832_361_937;

pub const ENDER_EYE_LIFETIME_TICKS: u32 = 80;
pub const ENDER_EYE_DROP_IN_FIVE: u32 = 4;

pub const LARGE_FIREBALL_POWER: f32 = 1.0;
pub const SMALL_FIREBALL_DAMAGE: f32 = 5.0;
pub const LARGE_FIREBALL_DAMAGE: f32 = 6.0;

pub const BALLISTIC_DRAG: f64 = 0.99;
pub const FIREBALL_DRAG: f64 = 0.95;
pub const FIREWORK_SPEEDUP: f64 = 1.15;
pub const FIREWORK_LIFT: f64 = 0.04;
pub const EYE_TURN_RATE: f64 = 0.0025;
pub const EYE_CLIMB_RATE: f64 = 0.014_999_999_664_723_873;

pub const ARROW_GROUND_LIFETIME_TICKS: u32 = 6000;

pub const ARROW_COUNT_INDEX: u8 = 9;
pub const ARROW_STUCK_MAX: u8 = 127;

pub const OWNER_GRACE_TICKS: u32 = 5;
pub const ARROW_SHAKE_TICKS: u32 = 7;

#[derive(Debug, Clone)]
pub struct Projectile {
    pub entity_id: i32,
    pub owner_entity_id: i32,
    pub kind: ProjectileKind,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub vx: f64,
    pub vy: f64,
    pub vz: f64,
    pub ticks_alive: u32,
}
impl Projectile {
    pub fn arrow(&self) -> Option<&Arrow> {
        match &self.kind {
            ProjectileKind::Arrow(arrow) => Some(arrow),
            _ => None,
        }
    }

    pub fn arrow_mut(&mut self) -> Option<&mut Arrow> {
        match &mut self.kind {
            ProjectileKind::Arrow(arrow) => Some(arrow),
            _ => None,
        }
    }

    pub fn hook(&self) -> Option<&Hook> {
        match &self.kind {
            ProjectileKind::FishingHook(hook) => Some(hook),
            _ => None,
        }
    }

    pub fn hook_mut(&mut self) -> Option<&mut Hook> {
        match &mut self.kind {
            ProjectileKind::FishingHook(hook) => Some(hook),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Arrow {
    pub critical: bool,
    pub ticks_in_ground: Option<u32>,
    pub free_shot: bool,
    pub damage_rating: f64,
    pub knockback_strength: u8,
    pub burn_ticks: u32,
}
impl Arrow {
    pub const FLAGS_INDEX: u8 = 16;
    pub const CRITICAL_BIT: u8 = 0x1;
    pub const BASE_DAMAGE: f64 = 2.0;

    pub fn shot(critical: bool) -> Self {
        Arrow {
            critical,
            ticks_in_ground: None,
            free_shot: false,
            damage_rating: Self::BASE_DAMAGE,
            knockback_strength: 0,
            burn_ticks: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Hook {
    pub bite_ticks: i32,
    pub catchable_ticks: i32,
    pub lure: u8,
    pub luck_of_the_sea: u8,
}
impl Hook {
    pub fn cast(lure: u8, luck_of_the_sea: u8) -> Self {
        Self {
            lure,
            luck_of_the_sea,
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ProjectileKind {
    Arrow(Arrow),
    FishingHook(Hook),
    SplashPotion(i16),
    Snowball,
    Egg,
    EnderPearl,
    ExperienceBottle,
    Fireball {
        large: bool,
        acceleration: (f64, f64, f64),
    },
    EnderEye {
        target: (f64, f64, f64),
    },
    Firework {
        lifetime: u32,
    },
}
impl ProjectileKind {
    pub fn entity_id(&self) -> u8 {
        match self {
            Self::Arrow(..) => 60,
            Self::FishingHook(..) => 90,
            Self::SplashPotion(_) => 73,
            Self::Snowball => 61,
            Self::Egg => 62,
            Self::EnderPearl => 65,
            Self::ExperienceBottle => 75,
            Self::Fireball { large: true, .. } => 63,
            Self::Fireball { large: false, .. } => 64,
            Self::EnderEye { .. } => 72,
            Self::Firework { .. } => 76,
        }
    }

    pub fn spawn_metadata(&self) -> Option<(u8, u8)> {
        match self {
            Self::Arrow(Arrow { critical: true, .. }) => {
                Some((Arrow::FLAGS_INDEX, Arrow::CRITICAL_BIT))
            }
            _ => None,
        }
    }

    pub fn is_critical(&self) -> bool {
        matches!(self, Self::Arrow(Arrow { critical: true, .. }))
    }

    pub fn sends_velocity_update(&self) -> bool {
        !matches!(self, Self::Fireball { .. })
    }

    pub fn is_thrown_by_hand(&self) -> bool {
        matches!(
            self,
            Self::SplashPotion(_)
                | Self::Snowball
                | Self::Egg
                | Self::EnderPearl
                | Self::ExperienceBottle
        )
    }

    pub fn from_thrown_item(item_id: i16, metadata: i16) -> Option<Self> {
        Some(match item_id {
            items::SNOWBALL => Self::Snowball,
            items::EGG => Self::Egg,
            items::ENDER_PEARL => Self::EnderPearl,
            items::EXPERIENCE_BOTTLE => Self::ExperienceBottle,
            items::POTION if metadata & SPLASH_POTION_BIT != 0 => Self::SplashPotion(metadata),
            _ => return None,
        })
    }

    pub fn sync_ticks(&self) -> u32 {
        match self {
            Self::Arrow(..) => ARROW_SYNC_TICKS,
            Self::FishingHook(..) => FISHING_HOOK_SYNC_TICKS,
            Self::EnderEye { .. } => ENDER_EYE_SYNC_TICKS,
            _ => THROWN_SYNC_TICKS,
        }
    }

    pub fn expires_after(&self) -> Option<u32> {
        match self {
            Self::EnderEye { .. } => Some(ENDER_EYE_LIFETIME_TICKS),
            Self::Firework { lifetime } => Some(*lifetime),
            _ => None,
        }
    }

    pub fn collides_with_blocks(&self) -> bool {
        !matches!(self, Self::EnderEye { .. } | Self::Firework { .. })
    }

    pub fn collides_with_entities(&self) -> bool {
        !matches!(
            self,
            Self::EnderEye { .. } | Self::Firework { .. } | Self::FishingHook(..)
        )
    }

    pub fn gravity(&self) -> f64 {
        match self {
            Self::Arrow(..) | Self::SplashPotion(_) => 0.05,
            Self::ExperienceBottle => 0.07,
            Self::FishingHook(..) | Self::Snowball | Self::Egg | Self::EnderPearl => 0.03,
            Self::Fireball { .. } | Self::EnderEye { .. } | Self::Firework { .. } => 0.0,
        }
    }

    pub fn spawn_data(&self, owner_entity_id: i32, own_entity_id: i32) -> i32 {
        match self {
            Self::Arrow(..) => {
                if owner_entity_id == 0 {
                    own_entity_id
                } else {
                    owner_entity_id + 1
                }
            }
            Self::FishingHook(..) => {
                if owner_entity_id == 0 {
                    own_entity_id
                } else {
                    owner_entity_id
                }
            }
            Self::SplashPotion(metadata) => *metadata as i32,
            _ => 0,
        }
    }

    pub fn throw_speed(&self) -> f64 {
        match self {
            Self::SplashPotion(_) => POTION_THROW_SPEED,
            _ => THROW_SPEED,
        }
    }

    pub fn throw_pitch_offset(&self) -> f32 {
        match self {
            Self::SplashPotion(_) => LOB_PITCH_OFFSET,
            _ => 0.0,
        }
    }
}

/// What walking into landed arrow does
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrowCollect {
    /// Taken into the inventory & gone from world
    Give,
    /// Gone from world only
    Vanish,
    /// Left standing
    Leave,
}

pub fn arrow_collect(
    ticks_in_ground: Option<u32>,
    creative_shot: bool,
    collector_in_creative: bool,
) -> ArrowCollect {
    match ticks_in_ground {
        Some(ticks) if ticks >= ARROW_SHAKE_TICKS => {
            if !creative_shot {
                ArrowCollect::Give
            } else if collector_in_creative {
                ArrowCollect::Vanish
            } else {
                ArrowCollect::Leave
            }
        }
        _ => ArrowCollect::Leave,
    }
}

pub fn arrow_base_damage(speed: f64) -> i32 {
    arrow_damage(speed, Arrow::BASE_DAMAGE)
}

pub fn arrow_damage(speed: f64, rating: f64) -> i32 {
    (speed * rating).ceil() as i32
}

pub fn power_damage_rating(level: u8) -> f64 {
    if level == 0 {
        return Arrow::BASE_DAMAGE;
    }
    Arrow::BASE_DAMAGE + level as f64 * 0.5 + 0.5
}

pub fn arrow_critical_bonus_range(base_damage: i32) -> i32 {
    base_damage / 2 + 2
}

pub fn rotation(vx: f64, vy: f64, vz: f64) -> (f32, f32) {
    let horizontal = (vx * vx + vz * vz).sqrt();
    let yaw = vx.atan2(vz).to_degrees() as f32;
    let pitch = vy.atan2(horizontal).to_degrees() as f32;
    (yaw, pitch)
}

pub fn launch_velocity(
    aim: (f64, f64, f64),
    owner_velocity: (f64, f64, f64),
    speed: f64,
) -> (f64, f64, f64) {
    (
        aim.0 * speed + owner_velocity.0,
        aim.1 * speed + owner_velocity.1,
        aim.2 * speed + owner_velocity.2,
    )
}

pub fn throw_origin(x: f64, eye_y: f64, z: f64, yaw: f32) -> (f64, f64, f64) {
    let yaw_rad = (yaw as f64).to_radians();
    (
        x - yaw_rad.cos() * 0.16,
        eye_y - 0.1,
        z - yaw_rad.sin() * 0.16,
    )
}

pub fn throw_velocity(
    yaw: f32,
    pitch: f32,
    speed: f64,
    pitch_offset: f32,
    spread: (f64, f64, f64),
) -> (f64, f64, f64) {
    let yaw_rad = (yaw as f64).to_radians();
    let pitch_rad = (pitch as f64).to_radians();
    let lob_rad = ((pitch + pitch_offset) as f64).to_radians();

    let mut vx = -yaw_rad.sin() * pitch_rad.cos();
    let mut vy = -lob_rad.sin();
    let mut vz = yaw_rad.cos() * pitch_rad.cos();

    let length = (vx * vx + vy * vy + vz * vz).sqrt();
    if length > 0.0 {
        vx /= length;
        vy /= length;
        vz /= length;
    }

    vx += spread.0 * THROW_SPREAD;
    vy += spread.1 * THROW_SPREAD;
    vz += spread.2 * THROW_SPREAD;

    (vx * speed, vy * speed, vz * speed)
}

pub fn arrow_stuck_timer(count: u8) -> i32 {
    20 * (30 - i32::from(count))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flight {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub vx: f64,
    pub vy: f64,
    pub vz: f64,
}

pub fn firework_flight_stages(nbt: Option<&NbtTag>) -> u8 {
    fn field<'a>(tag: &'a NbtTag, name: &str) -> Option<&'a NbtTag> {
        match tag {
            NbtTag::Compound(fields) => fields.iter().find(|(key, _)| key == name).map(|(_, v)| v),
            _ => None,
        }
    }

    let Some(fireworks) = nbt.and_then(|tag| field(tag, "Fireworks")) else {
        return 0;
    };
    match field(fireworks, "Flight") {
        Some(NbtTag::Byte(stages)) => (*stages).clamp(0, 4) as u8,
        _ => 0,
    }
}

pub fn advance(kind: &ProjectileKind, flight: Flight) -> Flight {
    let mut next = flight;

    match kind {
        ProjectileKind::Fireball { acceleration, .. } => {
            next.x += next.vx;
            next.y += next.vy;
            next.z += next.vz;

            next.vx = (next.vx + acceleration.0) * FIREBALL_DRAG;
            next.vy = (next.vy + acceleration.1) * FIREBALL_DRAG;
            next.vz = (next.vz + acceleration.2) * FIREBALL_DRAG;
        }
        ProjectileKind::Firework { .. } => {
            next.vx *= FIREWORK_SPEEDUP;
            next.vz *= FIREWORK_SPEEDUP;
            next.vy += FIREWORK_LIFT;

            next.x += next.vx;
            next.y += next.vy;
            next.z += next.vz;
        }

        ProjectileKind::EnderEye { target } => {
            next.x += next.vx;
            next.y += next.vy;
            next.z += next.vz;

            let to_x = target.0 - next.x;
            let to_z = target.2 - next.z;
            let remaining = (to_x * to_x + to_z * to_z).sqrt();
            let bearing = to_z.atan2(to_x);

            let speed = (next.vx * next.vx + next.vz * next.vz).sqrt();
            let mut speed = speed + (remaining - speed * EYE_TURN_RATE);
            if remaining < 1.0 {
                speed *= 0.8;
                next.vy *= 0.8;
            }

            next.vx = bearing.cos() * speed;
            next.vz = bearing.sin() * speed;

            next.vy += if next.y < target.1 {
                (1.0 - next.vy) * EYE_CLIMB_RATE
            } else {
                (-1.0 - next.vy) * EYE_CLIMB_RATE
            };
        }
        other => {
            next.x += next.vx;
            next.y += next.vy;
            next.z += next.vz;

            next.vx *= BALLISTIC_DRAG;
            next.vy *= BALLISTIC_DRAG;
            next.vz *= BALLISTIC_DRAG;
            next.vy -= other.gravity();
        }
    }
    next
}

pub fn fireball_acceleration(aim: (f64, f64, f64)) -> (f64, f64, f64) {
    let length = (aim.0 * aim.0 + aim.1 * aim.1 + aim.2 * aim.2).sqrt();
    if length == 0.0 {
        return (0.0, 0.0, 0.0);
    }
    (
        aim.0 / length * 0.1,
        aim.1 / length * 0.1,
        aim.2 / length * 0.1,
    )
}

pub fn ender_eye_target(from: (f64, f64, f64), stronghold: (f64, f64, f64)) -> (f64, f64, f64) {
    let to_x = stronghold.0 - from.0;
    let to_z = stronghold.2 - from.2;
    let distance = (to_x * to_x + to_z * to_z).sqrt();

    if distance > 12.0 {
        (
            from.0 + to_x / distance * 12.0,
            from.1 + 8.0,
            from.2 + to_z / distance * 12.0,
        )
    } else {
        stronghold
    }
}

pub fn firework_lifetime(flight_stages: u8, rolls: (u32, u32)) -> u32 {
    10 * (1 + flight_stages as u32) + rolls.0.min(5) + rolls.1.min(6)
}

#[cfg(test)]
mod payload_tests {
    use super::*;

    #[test]
    fn a_projectile_is_no_bigger_than_its_shared_state() {
        assert_eq!(size_of::<Projectile>(), 96, "on a 64-bit target");
        assert_eq!(size_of::<ProjectileKind>(), 32);
        assert!(size_of::<Arrow>() <= 24);
        assert!(size_of::<Hook>() <= 16);
    }

    fn at_origin(kind: ProjectileKind) -> Projectile {
        Projectile {
            entity_id: 1,
            owner_entity_id: 2,
            kind,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            vx: 0.0,
            vy: 0.0,
            vz: 0.0,
            ticks_alive: 0,
        }
    }

    #[test]
    fn arrow_and_hook_state_is_reachable_only_from_its_own_kind() {
        let mut arrow = at_origin(ProjectileKind::Arrow(Arrow::shot(true)));
        assert!(arrow.arrow().is_some());
        assert!(arrow.hook().is_none());
        assert!(arrow.hook_mut().is_none());

        let mut hook = at_origin(ProjectileKind::FishingHook(Hook::cast(2, 1)));
        assert!(hook.arrow().is_none());
        assert!(hook.arrow_mut().is_none());
        assert_eq!(hook.hook().map(|h| h.lure), Some(2));

        let mut snowball = at_origin(ProjectileKind::Snowball);
        assert!(snowball.arrow().is_none());
        assert!(snowball.arrow_mut().is_none());
        assert!(snowball.hook().is_none());
        assert!(snowball.hook_mut().is_none());
    }

    #[test]
    fn clearing_critical_on_landing_keeps_the_rest_of_the_arrow() {
        let mut proj = at_origin(ProjectileKind::Arrow(Arrow {
            critical: true,
            burn_ticks: 100,
            knockback_strength: 2,
            damage_rating: 4.0,
            ..Arrow::shot(true)
        }));

        let arrow = proj.arrow_mut().expect("an arrow");
        arrow.ticks_in_ground = Some(0);
        assert!(std::mem::take(&mut arrow.critical), "was critical");

        let arrow = proj.arrow().expect("still an arrow");
        assert!(!arrow.critical, "the trail stops");
        assert_eq!(arrow.ticks_in_ground, Some(0), "and it stays put");
        assert_eq!(arrow.burn_ticks, 100, "Flame survives the landing");
        assert_eq!(arrow.knockback_strength, 2, "and Punch");
        assert_eq!(arrow.damage_rating, 4.0, "and Power");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn magnitude((x, y, z): (f64, f64, f64)) -> f64 {
        (x * x + y * y + z * z).sqrt()
    }

    #[test]
    fn a_standing_player_casts_at_the_configured_speed() {
        let v = launch_velocity((0.0, 0.0, 1.0), (0.0, 0.0, 0.0), 1.5);
        assert_eq!(v, (0.0, 0.0, 1.5));

        let aim = (0.6, -0.8, 0.0);
        assert!((magnitude(launch_velocity(aim, (0.0, 0.0, 0.0), 1.5)) - 1.5).abs() < 1e-9);
    }

    #[test]
    fn owner_motion_is_added_unscaled() {
        let v = launch_velocity((0.0, 0.0, 1.0), (0.3, 0.0, 0.0), 1.5);
        assert_eq!(v, (0.3, 0.0, 1.5));

        let scaled_by_mistake = (0.3 * 1.5, 0.0, 1.0);
        assert_ne!(v, scaled_by_mistake);
    }

    #[test]
    fn aiming_straight_down_sends_it_straight_down() {
        let v = launch_velocity((0.0, -1.0, 0.0), (0.0, 0.0, 0.0), 1.5);
        assert_eq!(v, (0.0, -1.5, 0.0));
    }

    #[test]
    fn heading_south_is_zero_yaw() {
        let (yaw, pitch) = rotation(0.0, 0.0, 1.0);
        assert!(yaw.abs() < 1e-4, "yaw was {yaw}");
        assert!(pitch.abs() < 1e-4, "pitch was {pitch}");
    }

    #[test]
    fn the_cardinal_directions_have_the_expected_yaw() {
        for (vx, vz, expected) in [
            (0.0, 1.0, 0.0),    // south
            (1.0, 0.0, 90.0),   // east
            (0.0, -1.0, 180.0), // north
            (-1.0, 0.0, -90.0), // west
        ] {
            let (yaw, _) = rotation(vx, 0.0, vz);
            assert!(
                (yaw - expected).abs() < 1e-3,
                "({vx}, {vz}) gave yaw {yaw}, expected {expected}"
            );
        }
    }

    #[test]
    fn falling_gives_a_negative_pitch_and_rising_a_positive_one() {
        let (_, falling) = rotation(0.0, -1.0, 1.0);
        let (_, rising) = rotation(0.0, 1.0, 1.0);

        assert!((falling + 45.0).abs() < 1e-3, "falling pitch {falling}");
        assert!((rising - 45.0).abs() < 1e-3, "rising pitch {rising}");
    }

    #[test]
    fn straight_down_is_minus_ninety_degrees_of_pitch() {
        let (_, pitch) = rotation(0.0, -1.0, 0.0);
        assert!((pitch + 90.0).abs() < 1e-3, "pitch {pitch}");

        let (_, up) = rotation(0.0, 1.0, 0.0);
        assert!((up - 90.0).abs() < 1e-3, "pitch {up}");
    }

    #[test]
    fn a_projectile_rotation_negates_the_shooters() {
        fn aim(yaw_deg: f64, pitch_deg: f64) -> (f64, f64, f64) {
            let (yaw, pitch) = (yaw_deg.to_radians(), pitch_deg.to_radians());
            (
                -yaw.sin() * pitch.cos(),
                -pitch.sin(),
                yaw.cos() * pitch.cos(),
            )
        }

        for (yaw, pitch) in [
            (0.0, 0.0),
            (45.0, 30.0),
            (-120.0, -15.0),
            (170.0, 60.0),
            (-30.0, 0.0),
        ] {
            let (vx, vy, vz) = aim(yaw, pitch);
            let (got_yaw, got_pitch) = rotation(vx, vy, vz);

            assert!(
                (got_yaw as f64 + yaw).abs() < 1e-2,
                "shooter yaw {yaw} gave projectile yaw {got_yaw}, expected {}",
                -yaw
            );
            assert!(
                (got_pitch as f64 + pitch).abs() < 1e-2,
                "shooter pitch {pitch} gave projectile pitch {got_pitch}, expected {}",
                -pitch
            );
        }
    }

    #[test]
    fn zero_velocity_gives_a_finite_rotation() {
        let (yaw, pitch) = rotation(0.0, 0.0, 0.0);
        assert!(yaw.is_finite() && pitch.is_finite(), "{yaw}, {pitch}");
        assert_eq!((yaw, pitch), (0.0, 0.0));
    }

    #[test]
    fn rotation_depends_on_direction_not_speed() {
        let fast = rotation(0.6, -0.3, 0.8);
        for scale in [0.5, 0.1, 0.01] {
            let slow = rotation(0.6 * scale, -0.3 * scale, 0.8 * scale);
            assert!(
                (fast.0 - slow.0).abs() < 1e-3 && (fast.1 - slow.1).abs() < 1e-3,
                "scale {scale} moved the rotation from {fast:?} to {slow:?}"
            );
        }
    }

    #[test]
    fn an_arcing_arrow_pitches_down_as_it_falls() {
        let mut vy = 0.0f64;
        let (_, level) = rotation(0.0, vy, 1.0);
        assert!(level.abs() < 1e-4, "it starts level");

        let mut last = level;
        for _ in 0..5 {
            vy -= ProjectileKind::Arrow(Arrow::shot(false)).gravity();
            let (_, pitch) = rotation(0.0, vy, 1.0);
            assert!(
                pitch < last,
                "pitch should keep decreasing as it falls: {pitch} after {last}"
            );
            last = pitch;
        }
    }

    #[test]
    fn the_object_types_are_the_1_8_ids() {
        assert_eq!(ProjectileKind::Arrow(Arrow::shot(false)).entity_id(), 60);
        assert_eq!(ProjectileKind::FishingHook(Hook::default()).entity_id(), 90);
        assert_eq!(ProjectileKind::SplashPotion(0).entity_id(), 73);
    }

    mod throwing {
        use super::*;

        const NO_SPREAD: (f64, f64, f64) = (0.0, 0.0, 0.0);

        fn length(v: (f64, f64, f64)) -> f64 {
            (v.0 * v.0 + v.1 * v.1 + v.2 * v.2).sqrt()
        }

        #[test]
        fn the_launch_speed_is_exactly_the_kinds_speed() {
            for pitch in [-90.0, -45.0, 0.0, 45.0, 90.0] {
                for yaw in [-180.0, -90.0, 0.0, 90.0] {
                    let v = throw_velocity(yaw, pitch, THROW_SPEED, 0.0, NO_SPREAD);
                    assert!(
                        (length(v) - THROW_SPEED).abs() < 1e-9,
                        "yaw {yaw} pitch {pitch} gave speed {}",
                        length(v)
                    );
                }
            }
        }

        #[test]
        fn a_potion_leaves_the_hand_at_a_third_of_the_speed() {
            let snowball = throw_velocity(0.0, 0.0, THROW_SPEED, 0.0, NO_SPREAD);
            let potion = throw_velocity(0.0, 0.0, POTION_THROW_SPEED, 0.0, NO_SPREAD);
            assert!((length(snowball) / length(potion) - 3.0).abs() < 1e-9);
        }

        #[test]
        fn yaw_zero_throws_south() {
            let (vx, _, vz) = throw_velocity(0.0, 0.0, THROW_SPEED, 0.0, NO_SPREAD);
            assert!(vx.abs() < 1e-9, "drifted on x: {vx}");
            assert!(vz > 0.0, "not thrown south: {vz}");
        }

        #[test]
        fn yaw_ninety_throws_west() {
            let (vx, _, vz) = throw_velocity(90.0, 0.0, THROW_SPEED, 0.0, NO_SPREAD);
            assert!(vx < 0.0, "not thrown west: {vx}");
            assert!(vz.abs() < 1e-9, "drifted on z: {vz}");
        }

        #[test]
        fn looking_level_throws_level() {
            let (_, vy, _) = throw_velocity(0.0, 0.0, THROW_SPEED, 0.0, NO_SPREAD);
            assert!(vy.abs() < 1e-9, "level throw rose or fell: {vy}");
        }

        #[test]
        fn looking_down_throws_down() {
            let (_, vy, _) = throw_velocity(0.0, 90.0, THROW_SPEED, 0.0, NO_SPREAD);
            assert!(vy < 0.0, "throw went up while looking down: {vy}");
        }

        #[test]
        fn the_lob_offset_sends_a_level_throw_upward() {
            let flat = throw_velocity(0.0, 0.0, POTION_THROW_SPEED, 0.0, NO_SPREAD);
            let lobbed = throw_velocity(0.0, 0.0, POTION_THROW_SPEED, LOB_PITCH_OFFSET, NO_SPREAD);
            assert!(flat.1.abs() < 1e-9);
            assert!(lobbed.1 > 0.0, "potion was not lobbed: {}", lobbed.1);
            assert!((length(lobbed) - POTION_THROW_SPEED).abs() < 1e-9);
        }

        #[test]
        fn the_lob_offset_is_not_the_same_as_aiming_upward() {
            let lobbed = throw_velocity(0.0, 0.0, POTION_THROW_SPEED, LOB_PITCH_OFFSET, NO_SPREAD);
            let aimed_up =
                throw_velocity(0.0, LOB_PITCH_OFFSET, POTION_THROW_SPEED, 0.0, NO_SPREAD);

            assert!(lobbed.1 > 0.0 && aimed_up.1 > 0.0, "neither went up");
            assert!(
                lobbed.2 > aimed_up.2,
                "lobbing threw no further than aiming up: {} vs {}",
                lobbed.2,
                aimed_up.2
            );
            for v in [lobbed, aimed_up] {
                assert!((length(v) - POTION_THROW_SPEED).abs() < 1e-9);
            }
        }

        #[test]
        fn the_origin_sits_a_tenth_below_the_eyes() {
            let (_, y, _) = throw_origin(10.0, 65.62, -4.0, 0.0);
            assert!((y - 65.52).abs() < 1e-9, "not a tenth below the eyes: {y}");
        }

        #[test]
        fn the_origin_offset_is_sideways_not_backwards() {
            for yaw in [-180.0f32, -90.0, -33.0, 0.0, 45.0, 90.0, 170.0] {
                let (dx, _, dz) = throw_origin(0.0, 0.0, 0.0, yaw);
                let (fx, _, fz) = throw_velocity(yaw, 0.0, 1.0, 0.0, NO_SPREAD);
                let along_facing = dx * fx + dz * fz;
                assert!(
                    along_facing.abs() < 1e-9,
                    "yaw {yaw}: origin is {along_facing} along the throw"
                );
            }
        }

        #[test]
        fn at_yaw_zero_the_offset_is_on_x() {
            let (x, _, z) = throw_origin(10.0, 0.0, -4.0, 0.0);
            assert!((x - 9.84).abs() < 1e-9, "x not shifted: {x}");
            assert!((z - -4.0).abs() < 1e-9, "z should be untouched: {z}");
        }

        #[test]
        fn the_origin_offset_follows_the_yaw() {
            for yaw in [-180.0, -135.0, -90.0, 0.0, 45.0, 90.0, 179.0] {
                let (x, _, z) = throw_origin(0.0, 0.0, 0.0, yaw);
                let offset = (x * x + z * z).sqrt();
                assert!((offset - 0.16).abs() < 1e-9, "yaw {yaw} offset {offset}");
            }
        }

        #[test]
        fn spread_moves_the_throw_but_barely() {
            let straight = throw_velocity(0.0, 0.0, THROW_SPEED, 0.0, NO_SPREAD);
            let spread = throw_velocity(0.0, 0.0, THROW_SPEED, 0.0, (1.0, 1.0, 1.0));
            assert_ne!(straight, spread);
            let drift = (
                spread.0 - straight.0,
                spread.1 - straight.1,
                spread.2 - straight.2,
            );
            assert!(
                length(drift) < 0.02,
                "spread far too wide: {}",
                length(drift)
            );
        }

        #[test]
        fn a_bobber_carries_its_angler_so_the_client_can_build_it() {
            let hook = ProjectileKind::FishingHook(Hook::default());
            assert_eq!(hook.spawn_data(7, 12), 7);
            assert_eq!(hook.spawn_data(0, 12), 12);
        }

        #[test]
        fn an_arrow_carries_its_shooter_plus_one() {
            assert_eq!(
                ProjectileKind::Arrow(Arrow::shot(false)).spawn_data(7, 12),
                8
            );
            assert_eq!(
                ProjectileKind::Arrow(Arrow::shot(false)).spawn_data(0, 12),
                12
            );
        }

        #[test]
        fn only_an_owned_arrow_or_bobber_puts_velocity_on_the_wire() {
            for kind in [
                ProjectileKind::Snowball,
                ProjectileKind::Egg,
                ProjectileKind::EnderPearl,
                ProjectileKind::ExperienceBottle,
            ] {
                assert_eq!(kind.spawn_data(7, 12), 0, "{kind:?}");
                assert!(kind.sends_velocity_update(), "{kind:?} would never move");
            }
            let potion = ProjectileKind::SplashPotion(16389);
            assert!(potion.spawn_data(7, 12) > 0);
            assert!(potion.sends_velocity_update());
        }

        #[test]
        fn a_thrown_potion_carries_which_potion_it_is() {
            let healing = ProjectileKind::SplashPotion(16389);
            assert_eq!(healing.spawn_data(7, 12), 16389);
            for raw in [SPLASH_POTION_BIT, 0x4005, 0x4025, 0x6005] {
                assert!(ProjectileKind::SplashPotion(raw).spawn_data(0, 0) > 0);
            }
            assert_eq!(healing.spawn_data(0, 99), 16389);
        }

        #[test]
        fn a_thrown_potion_carries_no_owner() {
            assert_ne!(ProjectileKind::SplashPotion(16388).spawn_data(7, 12), 7);
            assert_ne!(ProjectileKind::SplashPotion(16388).spawn_data(7, 12), 8);
        }
    }

    mod motion {
        use super::*;

        fn at_rest() -> Flight {
            Flight {
                x: 0.0,
                y: 64.0,
                z: 0.0,
                vx: 0.0,
                vy: 0.0,
                vz: 0.0,
            }
        }

        fn flying(vx: f64, vy: f64, vz: f64) -> Flight {
            Flight {
                x: 0.0,
                y: 64.0,
                z: 0.0,
                vx,
                vy,
                vz,
            }
        }

        fn run(kind: &ProjectileKind, mut f: Flight, ticks: u32) -> Flight {
            for _ in 0..ticks {
                f = advance(kind, f);
            }
            f
        }

        fn fireball(large: bool, aim: (f64, f64, f64)) -> ProjectileKind {
            ProjectileKind::Fireball {
                large,
                acceleration: fireball_acceleration(aim),
            }
        }

        #[test]
        fn a_throwable_moves_before_it_is_slowed() {
            let start = flying(1.5, 0.0, 0.0);
            let after = advance(&ProjectileKind::Snowball, start);
            assert!(
                (after.x - 1.5).abs() < 1e-12,
                "first tick was damped: {}",
                after.x
            );
        }

        #[test]
        fn gravity_is_not_damped_by_the_same_ticks_drag() {
            let after = advance(&ProjectileKind::Snowball, at_rest());
            assert!(
                (after.vy + ProjectileKind::Snowball.gravity()).abs() < 1e-12,
                "gravity was damped: {}",
                after.vy
            );
        }

        #[test]
        fn a_throwable_falls_and_slows_down() {
            let after = run(&ProjectileKind::Snowball, flying(1.5, 0.0, 0.0), 20);
            assert!(after.y < 64.0, "did not fall");
            assert!(
                after.vx < 1.5 && after.vx > 0.0,
                "horizontal speed: {}",
                after.vx
            );
        }

        #[test]
        fn a_bottle_drops_faster_than_a_snowball() {
            let bottle = run(&ProjectileKind::ExperienceBottle, flying(1.5, 0.0, 0.0), 20);
            let snowball = run(&ProjectileKind::Snowball, flying(1.5, 0.0, 0.0), 20);
            assert!(bottle.y < snowball.y, "{} vs {}", bottle.y, snowball.y);
        }

        #[test]
        fn a_fireball_does_not_fall() {
            let kind = fireball(true, (0.0, 0.0, 1.0));
            let after = run(&kind, at_rest(), 100);
            assert!(
                (after.y - 64.0).abs() < 1e-9,
                "fireball fell to {}",
                after.y
            );
            assert!(after.z > 0.0, "fireball did not travel: {}", after.z);
        }

        #[test]
        fn a_fireball_starts_from_rest_and_settles_at_a_steady_speed() {
            let kind = fireball(true, (0.0, 0.0, 1.0));
            let mut f = at_rest();
            assert_eq!(f.vz, 0.0);

            f = run(&kind, f, 400);
            assert!((f.vz - 1.9).abs() < 1e-6, "terminal speed was {}", f.vz);
        }

        #[test]
        fn a_fireballs_aim_decides_only_its_direction() {
            let short = fireball_acceleration((0.0, 0.0, 1.0));
            let long = fireball_acceleration((0.0, 0.0, 1000.0));
            assert_eq!(short, long);

            let length = (short.0 * short.0 + short.1 * short.1 + short.2 * short.2).sqrt();
            assert!((length - 0.1).abs() < 1e-12, "acceleration {length}");
        }

        #[test]
        fn a_zero_aim_does_not_divide_by_zero() {
            assert_eq!(fireball_acceleration((0.0, 0.0, 0.0)), (0.0, 0.0, 0.0));
        }

        #[test]
        fn a_firework_climbs_on_its_very_first_tick() {
            let kind = ProjectileKind::Firework { lifetime: 30 };
            let after = advance(&kind, flying(0.0, 0.05, 0.0));
            assert!(after.y > 64.0, "firework did not leave the ground");
            assert!((after.vy - 0.09).abs() < 1e-12, "lift was {}", after.vy);
        }

        #[test]
        fn a_firework_speeds_up_rather_than_slowing_down() {
            let kind = ProjectileKind::Firework { lifetime: 30 };
            let mut f = flying(0.001, 0.05, 0.0);
            let mut last = 0.0;
            for _ in 0..10 {
                let before = f.y;
                f = advance(&kind, f);
                let climbed = f.y - before;
                assert!(climbed > last, "climb rate fell: {climbed} after {last}");
                last = climbed;
            }
        }

        #[test]
        fn a_firework_lifetime_follows_its_flight_stages() {
            assert_eq!(firework_lifetime(1, (0, 0)), 20);
            assert_eq!(firework_lifetime(2, (0, 0)), 30);
            assert_eq!(firework_lifetime(3, (0, 0)), 40);
            assert_eq!(firework_lifetime(1, (5, 6)), 31);
            assert_eq!(firework_lifetime(1, (99, 99)), 31);
        }

        #[test]
        fn an_eye_of_ender_flies_toward_its_target() {
            let kind = ProjectileKind::EnderEye {
                target: (0.0, 72.0, 12.0),
            };
            let after = run(&kind, flying(0.0, 0.0, 0.5), 40);
            assert!(after.z > 0.5, "eye did not advance: {}", after.z);
            assert!(after.y > 64.0, "eye did not climb toward its target");
        }

        #[test]
        fn an_eye_of_ender_turns_toward_a_target_behind_it() {
            let kind = ProjectileKind::EnderEye {
                target: (0.0, 64.0, 20.0),
            };
            let after = run(&kind, flying(0.0, 0.0, -0.5), 5);
            assert!(after.vz > 0.0, "eye never turned around: {}", after.vz);
        }

        #[test]
        fn an_eye_of_ender_does_not_fall() {
            let kind = ProjectileKind::EnderEye {
                target: (0.0, 64.0, 50.0),
            };
            let after = run(&kind, flying(0.0, 0.0, 0.5), 60);
            assert!(after.y > 60.0, "eye sank to {}", after.y);
        }

        #[test]
        fn a_distant_stronghold_is_only_followed_twelve_blocks() {
            let target = ender_eye_target((0.0, 64.0, 0.0), (0.0, 64.0, 1000.0));
            assert!((target.2 - 12.0).abs() < 1e-9, "flew {} blocks", target.2);
            assert!((target.1 - 72.0).abs() < 1e-9, "did not rise eight blocks");
        }

        #[test]
        fn a_near_stronghold_is_flown_to_directly() {
            let target = ender_eye_target((0.0, 64.0, 0.0), (3.0, 40.0, 4.0));
            assert_eq!(target, (3.0, 40.0, 4.0));
        }

        #[test]
        fn the_twelve_block_cutoff_keeps_the_bearing() {
            for (sx, sz) in [(300.0, 400.0), (-300.0, 400.0), (-1000.0, -20.0)] {
                let target = ender_eye_target((0.0, 64.0, 0.0), (sx, 64.0, sz));
                let full = sz.atan2(sx);
                let short = target.2.atan2(target.0);
                assert!(
                    (full - short).abs() < 1e-9,
                    "bearing drifted for ({sx}, {sz})"
                );
                let reach = (target.0 * target.0 + target.2 * target.2).sqrt();
                assert!((reach - 12.0).abs() < 1e-9, "reach {reach}");
            }
        }

        #[test]
        fn only_the_eye_and_the_firework_pass_through_blocks() {
            assert!(
                !ProjectileKind::EnderEye {
                    target: (0.0, 0.0, 0.0)
                }
                .collides_with_blocks()
            );
            assert!(!ProjectileKind::Firework { lifetime: 30 }.collides_with_blocks());
            for kind in [
                ProjectileKind::Arrow(Arrow::shot(false)),
                ProjectileKind::Snowball,
                ProjectileKind::EnderPearl,
                fireball(true, (0.0, 0.0, 1.0)),
            ] {
                assert!(
                    kind.collides_with_blocks(),
                    "{kind:?} passes through blocks"
                );
            }
        }

        #[test]
        fn only_the_eye_and_the_firework_die_of_old_age() {
            assert_eq!(
                ProjectileKind::EnderEye {
                    target: (0.0, 0.0, 0.0)
                }
                .expires_after(),
                Some(ENDER_EYE_LIFETIME_TICKS)
            );
            assert_eq!(
                ProjectileKind::Firework { lifetime: 37 }.expires_after(),
                Some(37)
            );
            assert_eq!(
                ProjectileKind::Arrow(Arrow::shot(false)).expires_after(),
                None
            );
            assert_eq!(fireball(false, (0.0, 0.0, 1.0)).expires_after(), None);
        }

        #[test]
        fn the_two_fireball_sizes_are_different_entities() {
            assert_eq!(fireball(true, (0.0, 0.0, 1.0)).entity_id(), 63);
            assert_eq!(fireball(false, (0.0, 0.0, 1.0)).entity_id(), 64);
        }

        #[test]
        fn the_new_kinds_carry_no_owner_in_their_spawn_packet() {
            for kind in [
                fireball(true, (0.0, 0.0, 1.0)),
                fireball(false, (0.0, 0.0, 1.0)),
                ProjectileKind::EnderEye {
                    target: (0.0, 0.0, 0.0),
                },
                ProjectileKind::Firework { lifetime: 30 },
            ] {
                assert_eq!(kind.spawn_data(7, 12), 0, "{kind:?}");
            }
        }
    }

    mod firework_nbt {
        use super::*;

        fn tagged(stages: i8) -> NbtTag {
            NbtTag::Compound(vec![(
                "Fireworks".to_string(),
                NbtTag::Compound(vec![("Flight".to_string(), NbtTag::Byte(stages))]),
            )])
        }

        #[test]
        fn a_rocket_with_no_tag_still_flies() {
            assert_eq!(firework_flight_stages(None), 0);
            assert_eq!(firework_lifetime(firework_flight_stages(None), (0, 0)), 10);
        }

        #[test]
        fn the_flight_tag_lengthens_the_fuse() {
            let one = firework_lifetime(firework_flight_stages(Some(&tagged(1))), (0, 0));
            let three = firework_lifetime(firework_flight_stages(Some(&tagged(3))), (0, 0));
            assert_eq!(one, 20);
            assert_eq!(three, 40);
        }

        #[test]
        fn an_absurd_flight_tag_is_clamped() {
            assert_eq!(firework_flight_stages(Some(&tagged(127))), 4);
            assert_eq!(firework_flight_stages(Some(&tagged(-50))), 0);
        }

        #[test]
        fn nbt_that_is_not_a_firework_reads_as_no_tag() {
            assert_eq!(firework_flight_stages(Some(&NbtTag::Byte(3))), 0);
            assert_eq!(
                firework_flight_stages(Some(&NbtTag::Compound(vec![(
                    "Unrelated".to_string(),
                    NbtTag::Byte(3)
                )]))),
                0
            );
            assert_eq!(
                firework_flight_stages(Some(&NbtTag::Compound(vec![(
                    "Fireworks".to_string(),
                    NbtTag::String("nope".to_string())
                )]))),
                0
            );
        }
    }

    mod critical_arrows {
        use super::*;

        #[test]
        fn a_fully_drawn_arrow_carries_the_critical_flag() {
            let crit = ProjectileKind::Arrow(Arrow::shot(true));
            assert_eq!(
                crit.spawn_metadata(),
                Some((Arrow::FLAGS_INDEX, Arrow::CRITICAL_BIT))
            );
            assert!(crit.is_critical());
        }

        #[test]
        fn a_half_drawn_arrow_carries_nothing() {
            let plain = ProjectileKind::Arrow(Arrow::shot(false));
            assert_eq!(plain.spawn_metadata(), None);
            assert!(!plain.is_critical());
        }

        #[test]
        fn the_flag_sits_in_the_index_the_client_reads() {
            assert_eq!(Arrow::FLAGS_INDEX, 16);
            assert_eq!(Arrow::CRITICAL_BIT, 1);
        }

        #[test]
        fn critical_changes_nothing_about_how_the_arrow_flies() {
            let crit = ProjectileKind::Arrow(Arrow::shot(true));
            let plain = ProjectileKind::Arrow(Arrow::shot(false));
            assert_eq!(crit.gravity(), plain.gravity());
            assert_eq!(crit.entity_id(), plain.entity_id());
            assert_eq!(crit.sync_ticks(), plain.sync_ticks());
            assert_eq!(crit.spawn_data(7, 12), plain.spawn_data(7, 12));
            assert_eq!(crit.expires_after(), plain.expires_after());
            assert_eq!(crit.collides_with_blocks(), plain.collides_with_blocks());

            let start = Flight {
                x: 0.0,
                y: 64.0,
                z: 0.0,
                vx: 3.0,
                vy: 0.0,
                vz: 0.0,
            };
            assert_eq!(advance(&crit, start), advance(&plain, start));
        }

        #[test]
        fn damage_is_the_speed_rounded_up() {
            assert_eq!(arrow_base_damage(3.0), 6);
            assert_eq!(arrow_base_damage(1.5), 3);
            assert_eq!(arrow_base_damage(1.56), 4);
            assert_eq!(arrow_base_damage(0.56), 2);
        }

        #[test]
        fn damage_is_always_a_whole_number_of_half_hearts() {
            for step in 1..300 {
                let speed = step as f64 / 100.0;
                let damage = arrow_base_damage(speed);
                assert_eq!(damage as f64, (damage as f64).trunc(), "speed {speed}");
                assert!(damage >= 1, "speed {speed} did no damage");
            }
        }

        #[test]
        fn a_critical_arrow_can_only_ever_hit_harder() {
            for base in 1..40 {
                let range = arrow_critical_bonus_range(base);
                assert!(range >= 2, "base {base} could roll nothing");
                let best = base + range - 1;
                assert!(best > base, "base {base} gained nothing");
                assert!(
                    best <= base + base / 2 + 1,
                    "base {base} gained too much: {best}"
                );
            }
        }

        #[test]
        fn a_full_draw_does_between_six_and_ten() {
            let base = arrow_base_damage(3.0);
            let range = arrow_critical_bonus_range(base);
            assert_eq!(base, 6);
            assert_eq!(base + range - 1, 10);
        }

        #[test]
        fn no_other_projectile_claims_to_be_critical() {
            for kind in [
                ProjectileKind::Snowball,
                ProjectileKind::EnderPearl,
                ProjectileKind::SplashPotion(16389),
                ProjectileKind::Firework { lifetime: 30 },
                ProjectileKind::FishingHook(Hook::default()),
            ] {
                assert!(!kind.is_critical(), "{kind:?}");
                assert_eq!(kind.spawn_metadata(), None, "{kind:?}");
            }
        }
    }
}

#[cfg(test)]
mod arrow_stuck_tests {
    use super::*;

    #[test]
    fn every_thrown_thing_notices_players() {
        for kind in [
            ProjectileKind::Arrow(Arrow::shot(false)),
            ProjectileKind::Snowball,
            ProjectileKind::Egg,
            ProjectileKind::EnderPearl,
            ProjectileKind::ExperienceBottle,
            ProjectileKind::SplashPotion(16389),
            ProjectileKind::Fireball {
                large: true,
                acceleration: (0.0, 0.0, 0.0),
            },
        ] {
            assert!(kind.collides_with_entities(), "{kind:?} should hit players");
        }
    }

    #[test]
    fn three_things_pass_through_everyone() {
        for kind in [
            ProjectileKind::EnderEye {
                target: (0.0, 0.0, 0.0),
            },
            ProjectileKind::Firework { lifetime: 30 },
            ProjectileKind::FishingHook(Hook::default()),
        ] {
            assert!(!kind.collides_with_entities(), "{kind:?} should not");
        }
    }

    #[test]
    fn the_owner_is_safe_for_five_ticks() {
        assert_eq!(OWNER_GRACE_TICKS, 5);
    }

    #[test]
    fn one_arrow_stays_for_twenty_nine_seconds() {
        assert_eq!(arrow_stuck_timer(1), 580);
    }

    #[test]
    fn a_fuller_body_sheds_them_faster() {
        assert!(arrow_stuck_timer(5) < arrow_stuck_timer(1));
        assert_eq!(arrow_stuck_timer(29), 20);
    }

    #[test]
    fn past_thirty_the_clock_is_already_spent() {
        assert!(arrow_stuck_timer(30) <= 0);
        assert!(arrow_stuck_timer(ARROW_STUCK_MAX) <= 0);
    }

    #[test]
    fn the_index_is_the_living_entity_arrow_count() {
        assert_eq!(ARROW_COUNT_INDEX, 9);
    }
}

#[cfg(test)]
mod arrow_collect_tests {
    use super::*;

    #[test]
    fn an_arrow_in_flight_is_never_collectable() {
        assert_eq!(arrow_collect(None, false, false), ArrowCollect::Leave);
        assert_eq!(arrow_collect(None, false, true), ArrowCollect::Leave);
    }

    #[test]
    fn a_landed_arrow_waits_out_the_shake() {
        for ticks in 0..ARROW_SHAKE_TICKS {
            assert_eq!(
                arrow_collect(Some(ticks), false, false),
                ArrowCollect::Leave,
                "collectable after only {ticks} ticks"
            );
        }
        assert_eq!(
            arrow_collect(Some(ARROW_SHAKE_TICKS), false, false),
            ArrowCollect::Give
        );
    }

    #[test]
    fn an_ordinary_arrow_is_given_to_anyone() {
        let settled = Some(ARROW_SHAKE_TICKS);
        assert_eq!(arrow_collect(settled, false, false), ArrowCollect::Give);
        assert_eq!(arrow_collect(settled, false, true), ArrowCollect::Give);
    }

    #[test]
    fn a_creative_shot_arrow_hands_nothing_over() {
        let settled = Some(ARROW_SHAKE_TICKS);
        assert_eq!(arrow_collect(settled, true, true), ArrowCollect::Vanish);
        assert_eq!(arrow_collect(settled, true, false), ArrowCollect::Leave);
    }

    #[test]
    fn an_arrow_at_the_end_of_its_life_is_still_collectable() {
        assert_eq!(
            arrow_collect(Some(ARROW_GROUND_LIFETIME_TICKS - 1), false, false),
            ArrowCollect::Give
        );
    }
}

#[cfg(test)]
mod power_tests {
    use super::*;

    #[test]
    fn no_power_leaves_the_rating_alone() {
        assert_eq!(power_damage_rating(0), Arrow::BASE_DAMAGE);
    }

    #[test]
    fn the_first_level_is_worth_a_whole_point() {
        assert_eq!(power_damage_rating(1), 3.0);
        assert_eq!(power_damage_rating(2), 3.5);
        assert_eq!(power_damage_rating(3), 4.0);
        assert_eq!(power_damage_rating(4), 4.5);
        assert_eq!(power_damage_rating(5), 5.0);
    }

    #[test]
    fn every_level_beats_the_one_below() {
        let mut previous = power_damage_rating(0);
        for level in 1..=5 {
            let rating = power_damage_rating(level);
            assert!(rating > previous, "level {level} is not an improvement");
            previous = rating;
        }
    }

    #[test]
    fn the_rating_scales_with_the_draw() {
        let full =
            arrow_damage(1.0, power_damage_rating(5)) - arrow_damage(1.0, power_damage_rating(0));
        let weak =
            arrow_damage(0.2, power_damage_rating(5)) - arrow_damage(0.2, power_damage_rating(0));
        assert!(full > weak, "full {full} should beat weak {weak}");
    }

    #[test]
    fn base_damage_still_agrees_with_the_rated_form() {
        for speed in [0.1, 0.5, 1.0, 2.0, 3.0] {
            assert_eq!(
                arrow_base_damage(speed),
                arrow_damage(speed, Arrow::BASE_DAMAGE),
                "speed {speed}"
            );
        }
    }

    #[test]
    fn damage_is_always_a_whole_number_of_half_hearts() {
        for speed in [0.01, 0.1, 0.49, 1.0] {
            assert!(
                arrow_damage(speed, power_damage_rating(0)) >= 1,
                "speed {speed}"
            );
        }
    }
}
