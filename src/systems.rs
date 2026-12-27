//! Aircraft Flight Systems (v0.6.1):
//!
//! Engine-level aircraft systems for GTA VI (Scarlett 1.0.2.1), all verified against
//! `game_scarlett_master.exe` and cleanly restored on disable / mod unload:
//!
//! 1. **Root Flight Ceiling Patch** (`g_PlayerFlightCeilingZ` at `RVA 0x0616_2460`).
//! 2. **2-Stage Fighter Afterburner Switch** (Dry MIL vs Wet AB: `VehicleVfx_UpdateThrottleEngineFx`
//!    `0x0339_2FD0`, `PlaneAero_EngineThrust` `0x002C_AC40`, `Engine_Update` `0x0533_4D40`).
//! 3. **Mach Shock Vapor Cone & Sonic Boom** (`PlaneVfx_UpdateCondensation` `0x0339_3640`,
//!    `PlaneVfx_ApplyCondensationCmd` `0x0339_3E60`, `Audio_TriggerPlaneCondensation` `0x0453_5110`).
//! 4. **Dedicated Animated Airbrake** (`VehicleControl_SetAirbrake` `0x03D1_F4B0` + `FlightInput`).
//! 5. **Flaps (0% / 33% / 66% / 100% + Analog Axis)** (`PlaneAero_ComputeAirfoils` `0x002C_B1A0`
//!    + low-speed lift & flap drag).
//! 6. **Multi-Engine Split Throttle, Individual Engine Shutoffs (`+0x10C`) & Airliner Thrust
//!    Reversers (`+0x10D`)** (`Comp18` `0x0505_72A0`, `Engine_Update` `0x0533_4D40`).
//! 7. **F-18 G-Limiter Override (Stick Paddle)**: clears `Comp20 + 0x2A8` (`aero + 0x288`) and
//!    `Comp19 + 0x10` bit `0x04` while active, restoring original values on release/exit.
//! 8. **Live G-Load ($n_z$) & Optional Over-G Structural Breakup**: reads `aero + 0x5C`
//!    (`Comp20 + 0x7C`), tracks sustained over-G, and detaches a wing/control surface via
//!    `Vehicle_DetachBoneFragment` (`0x0528_A840`) + `Plane_OnControlSurfaceDetached` (`0x020F_D9A0`).
//! 9. **Helicopter Rotor RPM / Governor & Tail-Rotor Controls**: hooks `Heli_FlightPhysicsSolver`
//!    (`0x038E_5D50`) and `Heli_EngineUpdate` (`0x00A8_3150`) for manual RPM / governor override,
//!    tunable tail-rotor authority, and tail-rotor failure/spinout practice.
//! 10. **Military Countermeasures (IR Flares & Chaff + RWR Warning)**: hooks
//!     `CProjectileRocket_UpdateHoming` (`0x01A8_1CB0`) and `Vehicle_NotifyIncomingHomingMissile`
//!     (`0x03D6_C800`) to detect inbound missiles, break lock with Chaff (`CProjectile_SetHomingTarget`
//!     `0x01B9_7BA0`), and seduce homing missiles onto falling IR flare trajectories + PTFX bursts.
//! 11. **DualSense Options `v0.3.9` Haptics Bridge**: streams live turbulence (`|Comp20 + 0x170|`),
//!     G-load (`Comp20 + 0x7C`), Afterburner, and Mach buffet to `viper-dualsense-options::aircraft_haptics`.

use alloc::format;
use alloc::string::String;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU16, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering::*};

use viper::{EffectOptions, ParticleEffect};
use viper::{Game, Vec3, Vehicle};

const NONE_F32: u32 = u32::MAX;
const VANILLA_CEILING_Z: f32 = 700.0;
const REMOVED_CEILING_Z: f32 = 100_000.0;
const MACH_BOOM_COOLDOWN_MS: u64 = 4_000;
const RWR_HOLD_MS: u64 = 1_400;
const FLARE_ACTIVE_MS: u64 = 3_500;
const CHAFF_ACTIVE_MS: u64 = 3_000;
const CM_SALVO_INTERVAL_MS: u64 = 150;
const HASH_SHAKE_GAMEPLAY_CAM: u64 = 0xFD55E49555E017CF; // CAM::SHAKE_GAMEPLAY_CAM(const char*, float)
const HASH_ADD_EXPLOSION: u64 = 0x6256DACF8290A709; // FIRE::ADD_EXPLOSION(vec3, int, float, bool, bool, float)
const MACH_VAPOR_BURST_MS: u64 = 900;

/// Runtime configuration synced from `fly::Config`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SysConfig {
    pub afterburner_switch: bool,
    pub hotas_enabled: bool,
    pub afterburner_hold: bool,
    pub afterburner_boost_pct: u8,
    pub mach_cone: bool,
    pub mach_speed_ms: u16,
    pub airbrake_hold: bool,
    pub rev_thrust_hold: bool,
    // v0.6.1 Phase 2
    pub glim_hold: bool,
    pub overg_break: bool,
    /// Over-G threshold in tenths of G (`60..=140` = `6.0..=14.0 G`, default `90` = `9.0 G`).
    pub overg_limit_tenths: u8,
    /// Sustained duration before structural breakup in tenths of a second (`5..=50` = `0.5..=5.0 s`).
    pub overg_secs_tenths: u8,
    pub heli_gov_off: bool,
    /// Tail-rotor authority percentage (`0..=200`, default `100`).
    pub heli_tail_auth_pct: u8,
    pub cm_all_aircraft: bool,
    pub cm_salvo: u8,
    pub cm_cooldown_ms: u16,
    pub ds_haptics: bool,
    pub cold_start: bool,
    pub no_wpn_zoom: bool,
}

impl Default for SysConfig {
    fn default() -> Self {
        Self {
            afterburner_switch: false,
            hotas_enabled: false,
            afterburner_hold: false,
            afterburner_boost_pct: 145,
            mach_cone: true,
            mach_speed_ms: 80,
            airbrake_hold: false,
            rev_thrust_hold: false,
            glim_hold: true,
            overg_break: false,
            overg_limit_tenths: 90,
            overg_secs_tenths: 20,
            heli_gov_off: false,
            heli_tail_auth_pct: 100,
            cm_all_aircraft: true,
            cm_salvo: 3,
            cm_cooldown_ms: 1500,
            ds_haptics: true,
            cold_start: false,
            no_wpn_zoom: true,
        }
    }
}

/// Snapshot of live aircraft systems state for HUD, menus, and diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SysStatus {
    pub hooks_installed: bool,
    pub root_ceiling_patched: bool,
    pub ceiling_z_live: f32,
    pub is_plane: bool,
    pub is_heli: bool,
    pub is_jet: bool,
    pub num_engines: u8,
    pub engine_side_mask: u8,
    pub engine_off_mask: u8,
    pub ab_switch_on: bool,
    pub ab_wet_active: bool,
    pub mach_active: bool,
    pub mach_intensity: f32,
    pub mach_booms: u32,
    pub airbrake: f32,
    pub flaps: f32,
    pub flaps_stage: u8,
    pub rev_thrust_on: bool,
    pub taxi_rev_on: bool,
    pub split_active: bool,
    pub speed_ms: f32,
    // v0.6.1 Phase 2
    pub glim_override: bool,
    pub g_load: f32,
    pub turbulence: f32,
    pub overg_warn: bool,
    pub overg_sheared: bool,
    pub heli_gov_off: bool,
    pub heli_rpm_target: f32,
    pub heli_tail_cut: bool,
    pub rwr_active: bool,
    pub flares_active: bool,
    pub chaff_active: bool,
    pub flares_deployed: u32,
    pub chaff_deployed: u32,
    pub cm_defeated: u32,
    pub engine_master_off: bool,
}

// --- Shared atomics (config) --------------------------------------------------------------------

static CFG_AB_SWITCH: AtomicBool = AtomicBool::new(false);
static CFG_HOTAS_ENABLED: AtomicBool = AtomicBool::new(false);
static CFG_AB_HOLD: AtomicBool = AtomicBool::new(false);
static CFG_AB_BOOST: AtomicU8 = AtomicU8::new(145);
static CFG_MACH_CONE: AtomicBool = AtomicBool::new(true);
static CFG_MACH_SPEED: AtomicU16 = AtomicU16::new(80);
static CFG_AIRBRAKE_HOLD: AtomicBool = AtomicBool::new(false);
static CFG_REV_HOLD: AtomicBool = AtomicBool::new(false);

static CFG_GLIM_HOLD: AtomicBool = AtomicBool::new(true);
static CFG_OVERG_BREAK: AtomicBool = AtomicBool::new(false);
static CFG_OVERG_LIMIT_TENTHS: AtomicU8 = AtomicU8::new(90);
static CFG_OVERG_SECS_TENTHS: AtomicU8 = AtomicU8::new(20);
static CFG_HELI_GOV_OFF: AtomicBool = AtomicBool::new(false);
static CFG_HELI_TAIL_AUTH: AtomicU8 = AtomicU8::new(100);
static CFG_CM_ALL_AIRCRAFT: AtomicBool = AtomicBool::new(true);
static CFG_CM_SALVO: AtomicU8 = AtomicU8::new(3);
static CFG_CM_COOLDOWN_MS: AtomicU16 = AtomicU16::new(1500);
static CFG_DS_HAPTICS: AtomicBool = AtomicBool::new(true);
static CFG_COLD_START: AtomicBool = AtomicBool::new(false);
static CFG_NO_WPN_ZOOM: AtomicBool = AtomicBool::new(true);
static BASE_CAM_FOV_BITS: AtomicU32 = AtomicU32::new(NONE_F32);

// --- Shared atomics (live pilot state) ----------------------------------------------------------

static PLAYER_VEH: AtomicUsize = AtomicUsize::new(0); // plane CVehicle*
static PLAYER_HELI: AtomicUsize = AtomicUsize::new(0); // heli CVehicle*
static PLAYER_VEH_POOL_ID: AtomicU32 = AtomicU32::new(0);
static PLAYER_PED_POOL_ID: AtomicU32 = AtomicU32::new(0);
static PLAYER_COMP20: AtomicUsize = AtomicUsize::new(0); // plane CAeroSolver* (Comp20 + 0x20)
static PLAYER_COMP18: AtomicUsize = AtomicUsize::new(0);
static IS_JET: AtomicBool = AtomicBool::new(false);
static NUM_ENGINES: AtomicU8 = AtomicU8::new(0);
static ENGINE_SIDE_MASK: AtomicU8 = AtomicU8::new(0);
static ENGINE_SIDES_KNOWN: AtomicU8 = AtomicU8::new(0);

static AB_SWITCH_ON: AtomicBool = AtomicBool::new(false);
static AB_WET_ACTIVE: AtomicBool = AtomicBool::new(false);
static AIRBRAKE_BTN: AtomicBool = AtomicBool::new(false);
static AIRBRAKE_AXIS: AtomicU32 = AtomicU32::new(NONE_F32);
static AIRBRAKE_LAST_AXIS: AtomicU32 = AtomicU32::new(NONE_F32);
static AIRBRAKE_USE_AXIS: AtomicBool = AtomicBool::new(false);
static FLAPS_STAGE: AtomicU8 = AtomicU8::new(0);
static FLAPS_AXIS: AtomicU32 = AtomicU32::new(NONE_F32);
static FLAPS_LAST_AXIS: AtomicU32 = AtomicU32::new(NONE_F32);
static FLAPS_USE_AXIS: AtomicBool = AtomicBool::new(false);
static REV_THRUST_ON: AtomicBool = AtomicBool::new(false);
static TAXI_REV_ON: AtomicBool = AtomicBool::new(false);
static ENG_OFF_MASK: AtomicU8 = AtomicU8::new(0);
static ENG_RESTART_MASK: AtomicU8 = AtomicU8::new(0);
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
static ENG_SPIN_OMEGA: [AtomicU32; 8] = [const { AtomicU32::new(NONE_F32) }; 8];
static TAKEOFF_LOGGED: AtomicBool = AtomicBool::new(false);
static TAKEOFF_SLOW_MS: AtomicU64 = AtomicU64::new(0);
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
static WING_DUMP_DONE: AtomicBool = AtomicBool::new(false);
#[allow(dead_code)]
static MACH_PTFX_HASH_SEEN: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static SURF_DEFLECT_HITS: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static SURF_VIS_APPLIED: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static SURF_LAST_FLAP_RAD: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static SURF_LAST_BRK_RAD: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static PROP_SPIN_HITS: AtomicU32 = AtomicU32::new(0);

static SPLIT_THROTTLE: AtomicBool = AtomicBool::new(false);
static HOTAS_THROTTLE: AtomicU32 = AtomicU32::new(NONE_F32);
static THR_LEFT: AtomicU32 = AtomicU32::new(NONE_F32);
static THR_RIGHT: AtomicU32 = AtomicU32::new(NONE_F32);
static LAST_THROTTLE: AtomicU32 = AtomicU32::new(0);

static SPEED_MS: AtomicU32 = AtomicU32::new(0);
static PREV_SPEED_MS: AtomicU32 = AtomicU32::new(0);
static MACH_ACTIVE: AtomicBool = AtomicBool::new(false);
static MACH_INTENSITY: AtomicU32 = AtomicU32::new(0);
static MACH_BOOMS: AtomicU32 = AtomicU32::new(0);
static MACH_BOOM_PENDING: AtomicBool = AtomicBool::new(false);
static MACH_BOOM_ARMED: AtomicBool = AtomicBool::new(true);
static MACH_LAST_BOOM_MS: AtomicU64 = AtomicU64::new(0);
static MACH_VAPOR_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static BONE_DUMP_DONE: AtomicBool = AtomicBool::new(false);
static SKEL_APPLY_LOGGED: AtomicBool = AtomicBool::new(false);
static CLIMB_BOOST_MULT: AtomicU32 = AtomicU32::new(0x3F80_0000); // 1.0f
static PLAYER_PLANE_SKEL: AtomicUsize = AtomicUsize::new(0);
static CACHED_AB_BONES: [AtomicI32; 3] = [const { AtomicI32::new(-1) }; 3];
static CACHED_FLAP_BONES: [AtomicI32; 4] = [const { AtomicI32::new(-1) }; 4];
static CACHED_AIL_BONES: [AtomicI32; 2] = [const { AtomicI32::new(-1) }; 2];
static CACHED_AB_COUNT: AtomicU8 = AtomicU8::new(0);
static CACHED_FLAP_COUNT: AtomicU8 = AtomicU8::new(0);
static NOW_MS: AtomicU64 = AtomicU64::new(0);
static ROOT_CEILING_PATCHED: AtomicBool = AtomicBool::new(false);

// Phase 2 live state: G-Limiter, Over-G, Turbulence
static GLIM_OVERRIDE: AtomicBool = AtomicBool::new(false);
static GLIM_APPLIED: AtomicBool = AtomicBool::new(false);
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
static GLIM_SAVED_FBW: AtomicU8 = AtomicU8::new(1);
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
static GLIM_SAVED_C19_BIT: AtomicBool = AtomicBool::new(true);

static G_LOAD_BITS: AtomicU32 = AtomicU32::new(0x3F80_0000); // 1.0f
static TURB_BITS: AtomicU32 = AtomicU32::new(0);
static OVERG_ACCUM_MS: AtomicU32 = AtomicU32::new(0);
static OVERG_LAST_TICK_MS: AtomicU64 = AtomicU64::new(0);
static OVERG_WARN: AtomicBool = AtomicBool::new(false);
static OVERG_SHEARED: AtomicBool = AtomicBool::new(false);
static OVERG_LAST_SHAKE_MS: AtomicU64 = AtomicU64::new(0);
static OVERG_FORCE_TEST: AtomicBool = AtomicBool::new(false);

// Phase 2 live state: Helicopter Rotor RPM / Governor & Tail Rotor, Engine Master & Plane Taxi Yaw
static HELI_GOV_OFF_LIVE: AtomicBool = AtomicBool::new(false);
static HELI_RPM_AXIS: AtomicU32 = AtomicU32::new(NONE_F32);
static HELI_RPM_PRESET_PCT: AtomicU8 = AtomicU8::new(100);
static HELI_TAIL_CUT: AtomicBool = AtomicBool::new(false);
static ENGINE_MASTER_OFF: AtomicBool = AtomicBool::new(false);
static ENGINE_MASTER_SYNC: AtomicBool = AtomicBool::new(false);
static ENGINE_MASTER_INSTANT: AtomicBool = AtomicBool::new(false);
static TAXI_YAW_BITS: AtomicU32 = AtomicU32::new(NONE_F32);
static TAXI_REV_CUR_SPD: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static TAXI_STEER_CALLS: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static CEILING_HOOK_HITS: AtomicU32 = AtomicU32::new(0);

// Phase 2 live state: Countermeasures (IR Flares & Chaff + RWR)
static RWR_LAST_MS: AtomicU64 = AtomicU64::new(0);
static FLARE_ACTIVE_UNTIL: AtomicU64 = AtomicU64::new(0);
static CHAFF_ACTIVE_UNTIL: AtomicU64 = AtomicU64::new(0);
static FLARE_LAST_DEPLOY_MS: AtomicU64 = AtomicU64::new(0);
static CHAFF_LAST_DEPLOY_MS: AtomicU64 = AtomicU64::new(0);
static FLARE_SALVO_LEFT: AtomicU8 = AtomicU8::new(0);
static FLARE_NEXT_BURST_MS: AtomicU64 = AtomicU64::new(0);
static CHAFF_SALVO_LEFT: AtomicU8 = AtomicU8::new(0);
static CHAFF_NEXT_BURST_MS: AtomicU64 = AtomicU64::new(0);
static FLARE_POS: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];
static FLARE_VEL: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];
static FLARES_DEPLOYED: AtomicU32 = AtomicU32::new(0);
static CHAFF_DEPLOYED: AtomicU32 = AtomicU32::new(0);
static CM_DEFEATED_FLARE: AtomicU32 = AtomicU32::new(0);
static CM_DEFEATED_CHAFF: AtomicU32 = AtomicU32::new(0);

// Phase 2 live state: DualSense Haptics Bridge
static DS_RETRY_AFTER_MS: AtomicU64 = AtomicU64::new(0);
static DS_LAST_SENT_MS: AtomicU64 = AtomicU64::new(0);
static DS_CALLS: AtomicU32 = AtomicU32::new(0);
static DS_LAST_TURB: AtomicU32 = AtomicU32::new(0);
static DS_LAST_GLOAD: AtomicI32 = AtomicI32::new(100);

// Diagnostic counters
#[allow(dead_code)]
static SOLVER_HITS: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static THRUST_HITS: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static ENGINE_HITS: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static AB_VFX_HITS: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static AB_VFX_SUPPRESSED: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static AB_VFX_FORCED: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static MACH_VFX_HITS: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static FLAP_SURF_HITS: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static AIRBRAKE_CALLS: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static HELI_SOLVER_HITS: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static HELI_ENGINE_HITS: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static HOMING_HITS: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static RWR_HITS: AtomicU32 = AtomicU32::new(0);
#[allow(dead_code)]
static PTFX_SPAWNED: AtomicU32 = AtomicU32::new(0);

// --- Pure math helpers (unit-tested on host) ----------------------------------------------------

/// Computes transonic shock-cone intensity (`0.0` outside band, bell curve peaking at `1.0` at
/// `mach_speed`). Band is `[0.88 * mach, 1.18 * mach]`.
pub fn mach_cone_intensity(speed_ms: f32, mach_speed: f32) -> f32 {
    if !speed_ms.is_finite() || !mach_speed.is_finite() || mach_speed < 40.0 {
        return 0.0;
    }
    let lo = mach_speed * 0.88;
    let hi = mach_speed * 1.18;
    if speed_ms < lo || speed_ms > hi {
        return 0.0;
    }
    let half = if speed_ms < mach_speed {
        mach_speed - lo
    } else {
        hi - mach_speed
    };
    let d = (speed_ms - mach_speed) / half.max(1.0);
    (1.0 - d * d).clamp(0.18, 1.0)
}

/// True on a rising crossing through `mach_speed` (with cooldown).
#[allow(dead_code)]
pub fn should_trigger_mach_boom(prev_speed: f32, speed: f32, mach_speed: f32, now_ms: u64, last_boom_ms: u64) -> bool {
    if !speed.is_finite() || !prev_speed.is_finite() || mach_speed < 40.0 {
        return false;
    }
    let crossed = prev_speed < mach_speed && speed >= mach_speed;
    crossed && now_ms.saturating_sub(last_boom_ms) >= MACH_BOOM_COOLDOWN_MS
}

/// Hysteresis-guarded Mach 1 boom trigger: fires once when `speed >= mach_speed` while armed
/// (and past cooldown), then disarms until `speed < mach_speed * 0.92` so hovering around Mach 1
/// never spams the sonic boom. Returns `(next_armed, should_fire)`.
pub fn step_mach_boom_hysteresis(
    armed: bool,
    speed: f32,
    mach_speed: f32,
    now_ms: u64,
    last_boom_ms: u64,
) -> (bool, bool) {
    if !speed.is_finite() || !mach_speed.is_finite() || mach_speed < 40.0 {
        return (armed, false);
    }
    let rearm_speed = mach_speed * 0.92;
    if speed < rearm_speed {
        return (true, false);
    }
    if armed && speed >= mach_speed && now_ms.saturating_sub(last_boom_ms) >= MACH_BOOM_COOLDOWN_MS {
        return (false, true);
    }
    (armed, false)
}

/// Pure F/A-18 G-Limiter pitch/roll/yaw input scale:
/// - Normal (FBW ON): smoothly attenuates pitch authority above `6.0 G` toward `0.50x` at `7.5 G+`
///   to simulate an authentic 7.5 G fly-by-wire limiter.
/// - Override (Stick Paddle held): removes the G-cap completely and boosts authority to `1.60x`.
pub fn glim_pitch_scale(g_load: f32, override_active: bool) -> f32 {
    if override_active {
        return 1.60;
    }
    let g = if g_load.is_finite() { g_load.abs() } else { 1.0 };
    if g <= 5.5 {
        1.0
    } else {
        let t = ((g - 5.5) / 2.0).clamp(0.0, 1.0);
        1.0 - 0.50 * t
    }
}

/// Fast `#![no_std]` sine approximation (Bhaskara / parabolic wrap, accurate to ~0.001).
#[inline]
#[allow(dead_code)]
fn fast_sin(mut x: f32) -> f32 {
    const PI: f32 = core::f32::consts::PI;
    const TWO_PI: f32 = 2.0 * PI;
    let k = (x / TWO_PI) as i32;
    x -= (k as f32) * TWO_PI;
    if x > PI {
        x -= TWO_PI;
    } else if x < -PI {
        x += TWO_PI;
    }
    let y = (4.0 / PI) * x - (4.0 / (PI * PI)) * x * x.abs();
    0.225 * (y * y.abs() - y) + y
}

/// Exact `#![no_std]` IEEE-754 `sqrt(x)` using bit-seeded Newton-Raphson (full 24-bit mantissa
/// precision across all finite positive floats; fixes the 6-iteration `r = x` under-convergence bug
/// that misread `90 m/s` as `147 m/s` and shut off Wet AB at Mach 1.3!).
#[inline]
pub fn fast_sqrt(x: f32) -> f32 {
    if !x.is_finite() || x <= 0.0 {
        return 0.0;
    }
    let mut r = f32::from_bits((x.to_bits() >> 1) + 0x1FC0_0000);
    r = 0.5 * (r + x / r);
    r = 0.5 * (r + x / r);
    r = 0.5 * (r + x / r);
    r
}

/// Fast `#![no_std]` cosine approximation.
#[inline]
#[allow(dead_code)]
fn fast_cos(x: f32) -> f32 {
    fast_sin(x + core::f32::consts::FRAC_PI_2)
}

/// Pure Over-G accumulator step: returns `(new_accum_ms, warning, should_break)`.
pub fn step_overg_timer(
    g_load: f32,
    limit_g: f32,
    duration_ms: u32,
    accum_ms: u32,
    dt_ms: u32,
) -> (u32, bool, bool) {
    if !g_load.is_finite() || limit_g < 2.0 {
        return (0, false, false);
    }
    let mag = g_load.abs();
    if mag >= limit_g {
        let next = accum_ms.saturating_add(dt_ms);
        (next, true, next >= duration_ms.max(200))
    } else if mag >= limit_g * 0.85 {
        (accum_ms.saturating_sub(dt_ms / 2), true, false)
    } else {
        (accum_ms.saturating_sub(dt_ms.saturating_mul(2)), false, false)
    }
}

/// Converts live aircraft telemetry to the exact 4-argument DualSense Options `v0.3.9` payload:
/// `(turbulence_milli 0..=1000, g_load_centi i32, afterburner_on 0|1, mach_buffet_milli 0..=1000)`.
pub fn pack_dualsense_haptics(turbulence: f32, g_load: f32, ab_wet: bool, mach_intensity: f32) -> (u32, i32, u32, u32) {
    let t = if turbulence.is_finite() {
        (turbulence.clamp(0.0, 1.0) * 1000.0) as u32
    } else {
        0
    };
    let g = if g_load.is_finite() {
        (g_load.clamp(-20.0, 20.0) * 100.0) as i32
    } else {
        100
    };
    let ab = if ab_wet { 1u32 } else { 0u32 };
    let m = if mach_intensity.is_finite() {
        (mach_intensity.clamp(0.0, 1.0) * 1000.0) as u32
    } else {
        0
    };
    (t, g, ab, m)
}

/// Evaluates whether a countermeasure should defeat a homing missile targeting `target_id`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CountermeasureAction {
    None,
    BreakLockChaff,
    SeduceFlare,
}

pub fn decide_countermeasure(
    target_id: u32,
    player_veh_id: u32,
    player_ped_id: u32,
    now_ms: u64,
    chaff_until: u64,
    flare_until: u64,
) -> (bool, CountermeasureAction) {
    if target_id == 0 || target_id == 0x1FFFF {
        return (false, CountermeasureAction::None);
    }
    let hits_player = (player_veh_id != 0 && target_id == player_veh_id)
        || (player_ped_id != 0 && target_id == player_ped_id);
    if !hits_player {
        return (false, CountermeasureAction::None);
    }
    if now_ms < chaff_until {
        (true, CountermeasureAction::BreakLockChaff)
    } else if now_ms < flare_until {
        (true, CountermeasureAction::SeduceFlare)
    } else {
        (true, CountermeasureAction::None)
    }
}

/// Effective throttle for one engine given pilot state.
/// Returns `None` when engine is shut off.
pub fn compute_engine_throttle(
    base_throttle: f32,
    eng_idx: usize,
    num_engines: u8,
    is_right_side: bool,
    eng_off_mask: u8,
    split_active: bool,
    thr_left: Option<f32>,
    thr_right: Option<f32>,
    rev_thrust_on: bool,
    ab_switch_enabled: bool,
    is_jet: bool,
    ab_on: bool,
    ab_boost_pct: u8,
) -> Option<f32> {
    if eng_idx < 8 && (eng_off_mask & (1u8 << eng_idx)) != 0 {
        return None;
    }
    let mut thr = base_throttle;
    if split_active && num_engines >= 2 {
        let side_val = if is_right_side { thr_right } else { thr_left };
        if let Some(v) = side_val {
            thr = v.clamp(0.0, 1.0);
        }
    }
    if rev_thrust_on {
        return Some(-(thr.abs().max(0.70)).clamp(0.35, 1.0));
    }
    if ab_switch_enabled && is_jet {
        if ab_on && thr > 0.50 {
            let mult = (ab_boost_pct.clamp(115, 165) as f32) / 100.0;
            thr = (thr * mult).clamp(0.0, 1.80);
        } else {
            thr = thr.min(0.78);
        }
    }
    Some(thr)
}

/// Effective airbrake command `0.0..=1.0` from button + optional analog axis.
/// Just like flaps, an untouched rotary dial (e.g. X-56 center-detent Throttle Z sitting at 50%)
/// stays dormant until moved past 6%, and returns cleanly to button control on button toggle.
pub fn effective_airbrake() -> f32 {
    if AIRBRAKE_BTN.load(Relaxed) {
        return 1.0;
    }
    if AIRBRAKE_USE_AXIS.load(Relaxed) {
        let bits = AIRBRAKE_AXIS.load(Relaxed);
        if bits != NONE_F32 {
            let v = f32::from_bits(bits);
            if v.is_finite() {
                return if v < 0.05 { 0.0 } else { v.clamp(0.0, 1.0) };
            }
        }
    }
    0.0
}

/// Effective flaps deployment `0.0..=1.0`.
/// Switches to the analog axis only when that axis moves past 6%, and returns to staged buttons
/// whenever `Flaps Down`/`Flaps Up` is pressed — so binding both a center-detent rotary dial
/// (e.g. X-56 Throttle Rz) and staged buttons never lets an untouched dial hijack flaps.
pub fn effective_flaps() -> f32 {
    if FLAPS_USE_AXIS.load(Relaxed) {
        let bits = FLAPS_AXIS.load(Relaxed);
        if bits != NONE_F32 {
            let v = f32::from_bits(bits);
            if v.is_finite() {
                return if v < 0.05 { 0.0 } else { v.clamp(0.0, 1.0) };
            }
        }
    }
    flaps_stage_fraction(FLAPS_STAGE.load(Relaxed))
}

/// Effective target helicopter rotor RPM fraction `0.0..=1.15` when governor is OFF.
pub fn effective_heli_rpm() -> f32 {
    let bits = HELI_RPM_AXIS.load(Relaxed);
    if bits != NONE_F32 {
        let v = f32::from_bits(bits);
        if v.is_finite() {
            return v.clamp(0.0, 1.15);
        }
    }
    (HELI_RPM_PRESET_PCT.load(Relaxed).min(115) as f32) / 100.0
}

pub fn flaps_stage_fraction(stage: u8) -> f32 {
    match stage {
        0 => 0.0,
        1 => 1.0 / 3.0,
        2 => 2.0 / 3.0,
        _ => 1.0,
    }
}

pub fn flaps_stage_label(stage: u8) -> &'static str {
    match stage {
        0 => "0% (UP)",
        1 => "33% (TO)",
        2 => "66% (APP)",
        _ => "100% (LDG)",
    }
}

#[allow(dead_code)]
fn is_engine_right(eng_idx: usize, num_engines: u8) -> bool {
    if eng_idx >= 8 {
        return false;
    }
    let known = ENGINE_SIDES_KNOWN.load(Relaxed);
    if (known & (1u8 << eng_idx)) != 0 {
        return (ENGINE_SIDE_MASK.load(Relaxed) & (1u8 << eng_idx)) != 0;
    }
    num_engines >= 2 && (eng_idx % 2 == 1)
}

// --- Public API (called by flight.rs, flyloop.rs, menu.rs, lib.rs) ------------------------------

pub fn apply_config(cfg: SysConfig) {
    CFG_AB_SWITCH.store(cfg.afterburner_switch, Relaxed);
    CFG_HOTAS_ENABLED.store(cfg.hotas_enabled, Relaxed);
    CFG_AB_HOLD.store(cfg.afterburner_hold, Relaxed);
    CFG_AB_BOOST.store(cfg.afterburner_boost_pct.clamp(115, 165), Relaxed);
    CFG_MACH_CONE.store(cfg.mach_cone, Relaxed);
    CFG_MACH_SPEED.store(cfg.mach_speed_ms.clamp(55, 340), Relaxed);
    CFG_AIRBRAKE_HOLD.store(cfg.airbrake_hold, Relaxed);
    CFG_REV_HOLD.store(cfg.rev_thrust_hold, Relaxed);

    CFG_GLIM_HOLD.store(cfg.glim_hold, Relaxed);
    CFG_OVERG_BREAK.store(cfg.overg_break, Relaxed);
    CFG_OVERG_LIMIT_TENTHS.store(cfg.overg_limit_tenths.clamp(60, 140), Relaxed);
    CFG_OVERG_SECS_TENTHS.store(cfg.overg_secs_tenths.clamp(5, 50), Relaxed);
    let prev_gov = CFG_HELI_GOV_OFF.swap(cfg.heli_gov_off, Relaxed);
    if prev_gov != cfg.heli_gov_off {
        HELI_GOV_OFF_LIVE.store(cfg.heli_gov_off, Relaxed);
    }
    CFG_HELI_TAIL_AUTH.store(cfg.heli_tail_auth_pct.min(200), Relaxed);
    CFG_CM_ALL_AIRCRAFT.store(cfg.cm_all_aircraft, Relaxed);
    CFG_CM_SALVO.store(cfg.cm_salvo.clamp(1, 6), Relaxed);
    CFG_CM_COOLDOWN_MS.store(cfg.cm_cooldown_ms.clamp(500, 5000), Relaxed);
    CFG_DS_HAPTICS.store(cfg.ds_haptics, Relaxed);
    CFG_COLD_START.store(cfg.cold_start, Relaxed);
    CFG_NO_WPN_ZOOM.store(cfg.no_wpn_zoom, Relaxed);

    if !cfg.afterburner_switch {
        AB_WET_ACTIVE.store(false, Relaxed);
    }
    if !cfg.overg_break {
        OVERG_ACCUM_MS.store(0, Relaxed);
        OVERG_LAST_TICK_MS.store(0, Relaxed);
        OVERG_WARN.store(false, Relaxed);
    }
}

/// Computes continuous forward acceleration (`m/s²`) for Wet Afterburner inside GTA VI's
/// 60/120 Hz `Plane_AeroPhysicsSolver` (`Plane_ApplyLinearForce`), overcoming quadratic
/// aerodynamic drag so jets surge smoothly past Mach 1.3 (`104 m/s`) to **Mach 1.6–1.85+**
/// (`130–148 m/s` at default `145%`, up to `170 m/s` at `165%`).
///
/// Ramps from `0.0` at `<= 60 m/s` so takeoff and low-speed climb acceleration stay 100%
/// realistic / vanilla!
pub fn wet_ab_accel_mps2(speed_ms: f32, boost_pct: u8) -> f32 {
    if !speed_ms.is_finite() || speed_ms <= 60.0 {
        return 0.0;
    }
    let bp = boost_pct.clamp(115, 165);
    let target_top = 115.0 + ((bp - 115) as f32) * 1.1; // 115% -> 115 m/s, 145% -> 148 m/s, 165% -> 170 m/s
    if speed_ms >= target_top {
        return 0.0;
    }
    let v = speed_ms;
    let speed_ramp = ((v - 60.0) / 25.0).clamp(0.0, 1.0);
    let boost_scale = ((bp.saturating_sub(100)) as f32 / 45.0).clamp(0.45, 1.55);
    let headroom = ((target_top - v) / 28.0).clamp(0.0, 1.0);
    // Progressive supersonic thrust (`<= 95 m/s^2`, zero effect below 60 m/s takeoff speed).
    ((24.0 + 0.0055 * v * v) * speed_ramp * boost_scale * headroom).clamp(0.0, 95.0)
}

/// Computes continuous Dry MIL subsonic governor deceleration (`m/s²`) inside `solver_hook`
/// when 2-stage Afterburner Switch is active and Wet AB is OFF: caps cleanly around
/// `~75 m/s` (`0.94 * mach` at `mach=80`) so jets cannot break Mach 1 without Wet Afterburner.
pub fn dry_mil_decel_mps2(speed_ms: f32, mach_speed: f32) -> f32 {
    if !speed_ms.is_finite() || !mach_speed.is_finite() || mach_speed < 40.0 {
        return 0.0;
    }
    let cap = mach_speed * 0.94;
    if speed_ms <= cap {
        return 0.0;
    }
    let excess = speed_ms - cap;
    (excess * 2.5 + 3.0).min(60.0)
}

/// Computes optional `ClimbBoost` (`2x`/`3x`) forward acceleration (`m/s²`) above `1,000 m`.
/// At `climb_mult <= 1.0` (Normal), returns `(0.0, 0.0)` because patching `Aero_GetAirDensityAtAltitude`
/// (`0x0651_C2B4` `0.0f -> 1.0f`) restores 100% native GTA VI air density, lift, and pitch/roll/yaw
/// control authority all the way to `100,000 m` without any artificial forces!
pub fn high_alt_force_accel(
    alt_z: f32,
    speed_ms: f32,
    throttle: f32,
    fwd_z: f32,
    _up_z: f32,
    climb_mult: f32,
) -> (f32, f32) {
    if !alt_z.is_finite() || !speed_ms.is_finite() || !throttle.is_finite() || alt_z < 1_000.0 {
        return (0.0, 0.0);
    }
    let extra = (climb_mult - 1.0).max(0.0);
    if extra <= 0.01 || throttle <= 0.15 || fwd_z <= -0.15 {
        return (0.0, 0.0);
    }
    let alt_factor = ((alt_z - 1_000.0) / 700.0).clamp(0.0, 1.0);
    let headroom = (1.0 - (speed_ms.max(0.0) / 215.0).clamp(0.0, 1.0)).max(0.18);
    let thr = throttle.clamp(0.0, 1.0);
    let fwd_accel = (14.0 * extra * alt_factor * thr * headroom).min(40.0);
    (fwd_accel, 0.0)
}

/// Syncs `ClimbBoost` multiplier (`1.0 / 2.0 / 3.0`) to the 60 Hz physics solver hook.
pub fn set_climb_boost_mult(mult: f32) {
    if mult.is_finite() {
        CLIMB_BOOST_MULT.store(mult.clamp(1.0, 3.0).to_bits(), Relaxed);
    }
}

/// True while Wet Afterburner is actively firing on the player's jet.
pub fn wet_ab_active() -> bool {
    AB_WET_ACTIVE.load(Relaxed)
}

/// True when the player is piloting a jet aircraft.
pub fn is_jet_active() -> bool {
    PLAYER_VEH.load(Relaxed) != 0 && IS_JET.load(Relaxed)
}

/// Live pilot throttle (`0.0..=1.0`) from HOTAS lever or last `Plane_AeroPhysicsSolver` frame.
#[allow(dead_code)]
pub fn pilot_throttle() -> f32 {
    let ht = HOTAS_THROTTLE.load(Relaxed);
    if ht != NONE_F32 {
        let v = f32::from_bits(ht);
        if v.is_finite() {
            return v.clamp(0.0, 1.0);
        }
    }
    let last = f32::from_bits(LAST_THROTTLE.load(Relaxed));
    if last.is_finite() {
        last.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

pub fn set_analog_axes(
    split_enabled: bool,
    hotas_thr: Option<f32>,
    thr_left: Option<f32>,
    thr_right: Option<f32>,
    airbrake: Option<f32>,
    flaps: Option<f32>,
    rotor_rpm: Option<f32>,
) {
    SPLIT_THROTTLE.store(split_enabled, Relaxed);
    let pack = |v: Option<f32>| v.filter(|x| x.is_finite()).map(|x| x.clamp(0.0, 1.0).to_bits()).unwrap_or(NONE_F32);
    HOTAS_THROTTLE.store(pack(hotas_thr), Relaxed);
    THR_LEFT.store(pack(thr_left), Relaxed);
    THR_RIGHT.store(pack(thr_right), Relaxed);
    let brk_packed = pack(airbrake);
    AIRBRAKE_AXIS.store(brk_packed, Relaxed);
    if brk_packed != NONE_F32 {
        let cur = f32::from_bits(brk_packed);
        let prev_bits = AIRBRAKE_LAST_AXIS.load(Relaxed);
        if prev_bits == NONE_F32 {
            AIRBRAKE_LAST_AXIS.store(brk_packed, Relaxed);
        } else {
            let prev = f32::from_bits(prev_bits);
            if (cur - prev).abs() > 0.06 {
                AIRBRAKE_LAST_AXIS.store(brk_packed, Relaxed);
                AIRBRAKE_USE_AXIS.store(true, Relaxed);
            }
        }
    } else {
        AIRBRAKE_LAST_AXIS.store(NONE_F32, Relaxed);
        AIRBRAKE_USE_AXIS.store(false, Relaxed);
    }
    let flp_packed = pack(flaps);
    FLAPS_AXIS.store(flp_packed, Relaxed);
    if flp_packed != NONE_F32 {
        let cur = f32::from_bits(flp_packed);
        let prev_bits = FLAPS_LAST_AXIS.load(Relaxed);
        if prev_bits == NONE_F32 {
            FLAPS_LAST_AXIS.store(flp_packed, Relaxed);
        } else {
            let prev = f32::from_bits(prev_bits);
            if (cur - prev).abs() > 0.06 {
                FLAPS_LAST_AXIS.store(flp_packed, Relaxed);
                FLAPS_USE_AXIS.store(true, Relaxed);
            }
        }
    } else {
        FLAPS_LAST_AXIS.store(NONE_F32, Relaxed);
        FLAPS_USE_AXIS.store(false, Relaxed);
    }
    HELI_RPM_AXIS.store(pack(rotor_rpm), Relaxed);
}

/// Sets plane ground-taxi yaw steering (`-1..=1`, `+` = left, `-` = right, `None` = unbound).
pub fn set_taxi_yaw(yaw: Option<f32>) {
    let bits = yaw
        .filter(|x| x.is_finite())
        .map(|x| x.clamp(-1.0, 1.0).to_bits())
        .unwrap_or(NONE_F32);
    TAXI_YAW_BITS.store(bits, Relaxed);
}

pub fn engine_master_off() -> bool {
    ENGINE_MASTER_OFF.load(Relaxed)
}

pub fn set_engine_master_off(off: bool, instant: bool) {
    let was_off = ENGINE_MASTER_OFF.swap(off, AcqRel);
    ENGINE_MASTER_INSTANT.store(instant, Relaxed);
    ENGINE_MASTER_SYNC.store(true, Release);
    if was_off && !off {
        let active_mask = !ENG_OFF_MASK.load(Relaxed);
        ENG_RESTART_MASK.fetch_or(active_mask, Relaxed);
    }
}

pub fn toggle_engine_master() -> bool {
    let now_off = !ENGINE_MASTER_OFF.load(Relaxed);
    set_engine_master_off(now_off, false);
    !now_off // returns true when engines are now ON
}

pub fn set_afterburner_on(on: bool) {
    AB_SWITCH_ON.store(on, Relaxed);
}

pub fn toggle_afterburner() -> bool {
    let next = !AB_SWITCH_ON.load(Relaxed);
    AB_SWITCH_ON.store(next, Relaxed);
    next
}

pub fn set_airbrake_btn(on: bool) {
    AIRBRAKE_BTN.store(on, Relaxed);
    AIRBRAKE_USE_AXIS.store(false, Relaxed);
}

pub fn toggle_airbrake() -> bool {
    let next = !AIRBRAKE_BTN.load(Relaxed);
    AIRBRAKE_BTN.store(next, Relaxed);
    AIRBRAKE_USE_AXIS.store(false, Relaxed);
    next
}

#[allow(dead_code)]
pub fn set_flaps_stage(stage: u8) -> u8 {
    let s = stage.min(3);
    FLAPS_STAGE.store(s, Relaxed);
    FLAPS_USE_AXIS.store(false, Relaxed);
    s
}

pub fn flaps_down() -> u8 {
    let next = (FLAPS_STAGE.load(Relaxed) + 1).min(3);
    FLAPS_STAGE.store(next, Relaxed);
    FLAPS_USE_AXIS.store(false, Relaxed);
    next
}

pub fn flaps_up() -> u8 {
    let next = FLAPS_STAGE.load(Relaxed).saturating_sub(1);
    FLAPS_STAGE.store(next, Relaxed);
    FLAPS_USE_AXIS.store(false, Relaxed);
    next
}

pub fn cycle_flaps() -> u8 {
    let next = (FLAPS_STAGE.load(Relaxed) + 1) % 4;
    FLAPS_STAGE.store(next, Relaxed);
    FLAPS_USE_AXIS.store(false, Relaxed);
    next
}

pub fn set_rev_thrust(on: bool) {
    REV_THRUST_ON.store(on, Relaxed);
}

pub fn toggle_rev_thrust() -> bool {
    let next = !REV_THRUST_ON.load(Relaxed);
    REV_THRUST_ON.store(next, Relaxed);
    next
}

pub fn taxi_rev_on() -> bool {
    TAXI_REV_ON.load(Relaxed)
}

pub fn set_taxi_rev(on: bool) {
    TAXI_REV_ON.store(on, Relaxed);
}

pub fn toggle_taxi_rev() -> bool {
    let next = !TAXI_REV_ON.load(Relaxed);
    TAXI_REV_ON.store(next, Relaxed);
    next
}

pub fn set_engine_off(idx: usize, off: bool) {
    if idx < 8 {
        let bit = 1u8 << idx;
        if off {
            ENG_OFF_MASK.fetch_or(bit, Relaxed);
            ENG_RESTART_MASK.fetch_and(!bit, Relaxed);
        } else {
            ENG_OFF_MASK.fetch_and(!bit, Relaxed);
            ENG_RESTART_MASK.fetch_or(bit, Relaxed);
        }
    }
}

pub fn toggle_engine_off(idx: usize) -> bool {
    if idx >= 8 {
        return false;
    }
    let bit = 1u8 << idx;
    let prev = ENG_OFF_MASK.fetch_xor(bit, Relaxed);
    let now_off = (prev & bit) == 0;
    if now_off {
        ENG_RESTART_MASK.fetch_and(!bit, Relaxed);
    } else {
        ENG_RESTART_MASK.fetch_or(bit, Relaxed);
    }
    now_off
}

/// Live per-engine HUD telemetry from `Comp18->engines[0..4]`:
/// returns `([(pct 0..=150, state 0=off|1=norm|2=wet|3=rev); 4], count)`.
pub fn engine_hud_telemetry() -> ([(u8, u8); 4], u8) {
    imp::engine_hud_telemetry()
}

pub fn is_engine_off(idx: usize) -> bool {
    idx < 8 && (ENG_OFF_MASK.load(Relaxed) & (1u8 << idx)) != 0
}

// --- Phase 2 Controls (G-Limiter, Heli Rotor/Tail, Countermeasures) -----------------------------

pub fn set_glim_override(on: bool) {
    GLIM_OVERRIDE.store(on, Relaxed);
}

pub fn toggle_glim_override() -> bool {
    let next = !GLIM_OVERRIDE.load(Relaxed);
    GLIM_OVERRIDE.store(next, Relaxed);
    next
}

pub fn set_heli_gov_off(off: bool) {
    HELI_GOV_OFF_LIVE.store(off, Relaxed);
}

pub fn toggle_heli_gov_off() -> bool {
    let next = !HELI_GOV_OFF_LIVE.load(Relaxed);
    HELI_GOV_OFF_LIVE.store(next, Relaxed);
    next
}

pub fn set_heli_rpm_pct(pct: u8) -> u8 {
    let clamped = pct.min(115);
    HELI_RPM_PRESET_PCT.store(clamped, Relaxed);
    clamped
}

pub fn cycle_heli_rpm_pct() -> u8 {
    const STEPS: [u8; 6] = [100, 80, 60, 40, 20, 0];
    let cur = HELI_RPM_PRESET_PCT.load(Relaxed);
    let idx = STEPS.iter().position(|&s| s == cur).map(|i| (i + 1) % STEPS.len()).unwrap_or(0);
    set_heli_rpm_pct(STEPS[idx])
}

pub fn set_heli_tail_cut(cut: bool) {
    HELI_TAIL_CUT.store(cut, Relaxed);
}

pub fn heli_tail_cut() -> bool {
    HELI_TAIL_CUT.load(Relaxed)
}

pub fn heli_tail_auth_scale() -> f32 {
    (CFG_HELI_TAIL_AUTH.load(Relaxed) as f32) / 100.0
}

pub fn toggle_heli_tail_cut() -> bool {
    let next = !HELI_TAIL_CUT.load(Relaxed);
    HELI_TAIL_CUT.store(next, Relaxed);
    next
}

#[allow(dead_code)]
pub fn force_overg_test(on: bool) {
    OVERG_FORCE_TEST.store(on, Relaxed);
}

/// Checks if the current aircraft is allowed to dispense countermeasures.
fn cm_allowed() -> bool {
    let in_air = PLAYER_VEH.load(Relaxed) != 0 || PLAYER_HELI.load(Relaxed) != 0;
    if !in_air {
        return false;
    }
    CFG_CM_ALL_AIRCRAFT.load(Relaxed) || IS_JET.load(Relaxed)
}

/// Triggers an IR Flares salvo (honoring cooldown). Returns true if deployed.
pub fn deploy_flares(now_ms: u64) -> bool {
    if !cm_allowed() {
        return false;
    }
    let cd = CFG_CM_COOLDOWN_MS.load(Relaxed) as u64;
    let last = FLARE_LAST_DEPLOY_MS.load(Relaxed);
    if now_ms.saturating_sub(last) < cd && last != 0 {
        return false;
    }
    FLARE_LAST_DEPLOY_MS.store(now_ms, Relaxed);
    FLARE_ACTIVE_UNTIL.store(now_ms + FLARE_ACTIVE_MS, Release);
    FLARE_SALVO_LEFT.store(CFG_CM_SALVO.load(Relaxed).clamp(1, 6), Relaxed);
    FLARE_NEXT_BURST_MS.store(now_ms, Relaxed);
    FLARES_DEPLOYED.fetch_add(1, Relaxed);
    true
}

/// Triggers a Chaff salvo (honoring cooldown). Returns true if deployed.
pub fn deploy_chaff(now_ms: u64) -> bool {
    if !cm_allowed() {
        return false;
    }
    let cd = CFG_CM_COOLDOWN_MS.load(Relaxed) as u64;
    let last = CHAFF_LAST_DEPLOY_MS.load(Relaxed);
    if now_ms.saturating_sub(last) < cd && last != 0 {
        return false;
    }
    CHAFF_LAST_DEPLOY_MS.store(now_ms, Relaxed);
    CHAFF_ACTIVE_UNTIL.store(now_ms + CHAFF_ACTIVE_MS, Release);
    CHAFF_SALVO_LEFT.store(CFG_CM_SALVO.load(Relaxed).clamp(1, 6), Relaxed);
    CHAFF_NEXT_BURST_MS.store(now_ms, Relaxed);
    CHAFF_DEPLOYED.fetch_add(1, Relaxed);
    true
}

pub fn status() -> SysStatus {
    let num_engines = NUM_ENGINES.load(Relaxed);
    let split_active = SPLIT_THROTTLE.load(Relaxed) && num_engines >= 2;
    let now = NOW_MS.load(Relaxed);
    let rwr_last = RWR_LAST_MS.load(Relaxed);
    SysStatus {
        hooks_installed: imp::installed(),
        root_ceiling_patched: ROOT_CEILING_PATCHED.load(Relaxed),
        ceiling_z_live: imp::read_ceiling_z().unwrap_or(VANILLA_CEILING_Z),
        is_plane: PLAYER_VEH.load(Relaxed) != 0,
        is_heli: PLAYER_HELI.load(Relaxed) != 0,
        is_jet: IS_JET.load(Relaxed),
        num_engines,
        engine_side_mask: ENGINE_SIDE_MASK.load(Relaxed),
        engine_off_mask: ENG_OFF_MASK.load(Relaxed),
        ab_switch_on: AB_SWITCH_ON.load(Relaxed),
        ab_wet_active: AB_WET_ACTIVE.load(Relaxed),
        mach_active: MACH_ACTIVE.load(Relaxed),
        mach_intensity: f32::from_bits(MACH_INTENSITY.load(Relaxed)),
        mach_booms: MACH_BOOMS.load(Relaxed),
        airbrake: effective_airbrake(),
        flaps: effective_flaps(),
        flaps_stage: FLAPS_STAGE.load(Relaxed),
        rev_thrust_on: REV_THRUST_ON.load(Relaxed),
        taxi_rev_on: TAXI_REV_ON.load(Relaxed),
        split_active,
        speed_ms: f32::from_bits(SPEED_MS.load(Relaxed)),
        glim_override: GLIM_OVERRIDE.load(Relaxed),
        g_load: f32::from_bits(G_LOAD_BITS.load(Relaxed)),
        turbulence: f32::from_bits(TURB_BITS.load(Relaxed)),
        overg_warn: OVERG_WARN.load(Relaxed),
        overg_sheared: OVERG_SHEARED.load(Relaxed),
        heli_gov_off: HELI_GOV_OFF_LIVE.load(Relaxed),
        heli_rpm_target: effective_heli_rpm(),
        heli_tail_cut: HELI_TAIL_CUT.load(Relaxed),
        rwr_active: rwr_last != 0 && now.saturating_sub(rwr_last) <= RWR_HOLD_MS,
        flares_active: now < FLARE_ACTIVE_UNTIL.load(Relaxed),
        chaff_active: now < CHAFF_ACTIVE_UNTIL.load(Relaxed),
        flares_deployed: FLARES_DEPLOYED.load(Relaxed),
        chaff_deployed: CHAFF_DEPLOYED.load(Relaxed),
        cm_defeated: CM_DEFEATED_FLARE.load(Relaxed) + CM_DEFEATED_CHAFF.load(Relaxed),
        engine_master_off: ENGINE_MASTER_OFF.load(Relaxed),
    }
}

/// Short HUD tag suffix for active flight systems.
#[allow(dead_code)]
pub fn hud_tags() -> String {
    let is_plane = PLAYER_VEH.load(Relaxed) != 0;
    let is_heli = PLAYER_HELI.load(Relaxed) != 0;
    if !is_plane && !is_heli {
        return String::new();
    }
    let mut s = String::new();
    let now = NOW_MS.load(Relaxed);

    if is_plane {
        let g_load = f32::from_bits(G_LOAD_BITS.load(Relaxed));
        if g_load.is_finite() {
            s.push_str(&format!(" | {g_load:.1}G"));
        }
        if OVERG_WARN.load(Relaxed) {
            s.push_str(" OVER-G!");
        }
        if GLIM_OVERRIDE.load(Relaxed) {
            s.push_str(" | GLIM-OVR");
        }
        if CFG_AB_SWITCH.load(Relaxed) && IS_JET.load(Relaxed) {
            if AB_WET_ACTIVE.load(Relaxed) {
                s.push_str(" | AB:WET");
            } else if AB_SWITCH_ON.load(Relaxed) {
                s.push_str(" | AB:ARM");
            } else {
                s.push_str(" | AB:MIL");
            }
        }
        if MACH_ACTIVE.load(Relaxed) {
            s.push_str(" | MACH");
        }
        let brk = effective_airbrake();
        if brk > 0.05 {
            s.push_str(&format!(" | BRK {:.0}%", brk * 100.0));
        }
        let flp = effective_flaps();
        if flp > 0.05 {
            s.push_str(&format!(" | FLP {:.0}%", flp * 100.0));
        }
        if REV_THRUST_ON.load(Relaxed) {
            s.push_str(" | REV");
        }
        if TAXI_REV_ON.load(Relaxed) {
            s.push_str(" | TAXI-REV");
        }
        let off = ENG_OFF_MASK.load(Relaxed);
        let n = NUM_ENGINES.load(Relaxed);
        if off != 0 && n > 0 {
            let off_count = (0..n.min(4)).filter(|&i| (off & (1 << i)) != 0).count();
            if off_count > 0 {
                s.push_str(&format!(" | ENG {}/{}", n as usize - off_count, n));
            }
        }
    }
    if is_heli {
        if HELI_GOV_OFF_LIVE.load(Relaxed) {
            s.push_str(&format!(" | RPM {:.0}%", effective_heli_rpm() * 100.0));
        }
        if HELI_TAIL_CUT.load(Relaxed) {
            s.push_str(" | TAIL-OUT");
        }
    }
    let rwr_last = RWR_LAST_MS.load(Relaxed);
    if ENGINE_MASTER_OFF.load(Relaxed) {
        s.push_str(" | ENG-OFF");
    }
    if rwr_last != 0 && now.saturating_sub(rwr_last) <= RWR_HOLD_MS {
        s.push_str(" | RWR!");
    }
    if now < FLARE_ACTIVE_UNTIL.load(Relaxed) {
        s.push_str(" | FLARE");
    }
    if now < CHAFF_ACTIVE_UNTIL.load(Relaxed) {
        s.push_str(" | CHAFF");
    }
    s
}

/// Installs all aircraft systems detours (idempotent).
pub fn install() -> String {
    imp::install()
}

/// Applies or reverts the root flight ceiling constant (`g_PlayerFlightCeilingZ`, `RVA 0x0616_2460`).
pub fn set_root_ceiling(removed: bool) -> bool {
    imp::set_root_ceiling(removed)
}

/// True when the root engine flight-ceiling detours (`ceil_dens` & `ceil_z`) are installed and enabled.
pub fn root_ceiling_active() -> bool {
    ROOT_CEILING_PATCHED.load(Relaxed) && imp::ceil_hooks_installed()
}

/// Called on mod unload: restores FBW/Comp19 flags, root ceiling (`700.0f`), and unhooks all detours.
pub fn shutdown() {
    imp::restore_glim_if_needed();
    PLAYER_VEH.store(0, Release);
    PLAYER_HELI.store(0, Release);
    PLAYER_VEH_POOL_ID.store(0, Release);
    PLAYER_PED_POOL_ID.store(0, Release);
    PLAYER_COMP20.store(0, Release);
    PLAYER_COMP18.store(0, Release);
    IS_JET.store(false, Relaxed);
    NUM_ENGINES.store(0, Relaxed);
    AB_WET_ACTIVE.store(false, Relaxed);
    MACH_ACTIVE.store(false, Relaxed);
    GLIM_OVERRIDE.store(false, Relaxed);
    HELI_TAIL_CUT.store(false, Relaxed);
    ENGINE_MASTER_OFF.store(false, Relaxed);
    ENGINE_MASTER_SYNC.store(false, Relaxed);
    TAXI_YAW_BITS.store(NONE_F32, Relaxed);
    imp::set_root_ceiling(false);
    imp::uninstall();
}

/// Updates the current piloted aircraft (plane or heli) & ped metadata (called every 100 ms).
pub fn update_player_aircraft(g: &Game<'_>, plane_addr: Option<usize>, heli_addr: Option<usize>, ped_addr: Option<usize>) {
    NOW_MS.store(g.now_ms(), Relaxed);
    let target_p = plane_addr.unwrap_or(0);
    let target_h = heli_addr.unwrap_or(0);
    let prev_p = PLAYER_VEH.load(Acquire);
    let prev_h = PLAYER_HELI.load(Acquire);

    if target_p != prev_p {
        if prev_p != 0 {
            imp::restore_glim_if_needed();
        }
        PLAYER_VEH.store(target_p, Release);
        PLAYER_COMP20.store(0, Release);
        PLAYER_COMP18.store(0, Release);
        ENGINE_SIDE_MASK.store(0, Relaxed);
        ENGINE_SIDES_KNOWN.store(0, Relaxed);
        AB_WET_ACTIVE.store(false, Relaxed);
        MACH_ACTIVE.store(false, Relaxed);
        MACH_INTENSITY.store(0, Relaxed);
        PREV_SPEED_MS.store(0, Relaxed);
        SPEED_MS.store(0, Relaxed);
        G_LOAD_BITS.store(1.0f32.to_bits(), Relaxed);
        TURB_BITS.store(0, Relaxed);
        OVERG_ACCUM_MS.store(0, Relaxed);
        OVERG_LAST_TICK_MS.store(0, Relaxed);
        OVERG_WARN.store(false, Relaxed);
        OVERG_SHEARED.store(false, Relaxed);
        GLIM_OVERRIDE.store(false, Relaxed);
        GLIM_APPLIED.store(false, Relaxed);
        AIRBRAKE_USE_AXIS.store(false, Relaxed);
        AIRBRAKE_LAST_AXIS.store(NONE_F32, Relaxed);
        FLAPS_USE_AXIS.store(false, Relaxed);
        FLAPS_LAST_AXIS.store(NONE_F32, Relaxed);
        TAKEOFF_LOGGED.store(false, Relaxed);
        TAKEOFF_SLOW_MS.store(0, Relaxed);
        WING_DUMP_DONE.store(false, Relaxed);
        BONE_DUMP_DONE.store(false, Relaxed);
        SKEL_APPLY_LOGGED.store(false, Relaxed);
        BASE_CAM_FOV_BITS.store(NONE_F32, Relaxed);
        PLAYER_PLANE_SKEL.store(0, Release);
        CACHED_AB_COUNT.store(0, Relaxed);
        CACHED_FLAP_COUNT.store(0, Relaxed);
        for b in &CACHED_AB_BONES { b.store(-1, Relaxed); }
        for b in &CACHED_FLAP_BONES { b.store(-1, Relaxed); }
        for b in &CACHED_AIL_BONES { b.store(-1, Relaxed); }
        MACH_BOOM_ARMED.store(true, Relaxed);
        MACH_VAPOR_UNTIL_MS.store(0, Relaxed);
        TAXI_REV_CUR_SPD.store(0, Relaxed);
        for slot in &ENG_SPIN_OMEGA {
            slot.store(NONE_F32, Relaxed);
        }
        if target_p == 0 {
            IS_JET.store(false, Relaxed);
            NUM_ENGINES.store(0, Relaxed);
            ENG_OFF_MASK.store(0, Relaxed);
            ENG_RESTART_MASK.store(0, Relaxed);
            REV_THRUST_ON.store(false, Relaxed);
            TAXI_REV_ON.store(false, Relaxed);
            AIRBRAKE_BTN.store(false, Relaxed);
            FLAPS_STAGE.store(0, Relaxed);
            if target_h == 0 {
                ENGINE_MASTER_OFF.store(false, Relaxed);
                ENGINE_MASTER_SYNC.store(false, Relaxed);
            }
        } else {
            ENG_OFF_MASK.store(0, Relaxed);
            ENG_RESTART_MASK.store(0, Relaxed);
            REV_THRUST_ON.store(false, Relaxed);
            TAXI_REV_ON.store(false, Relaxed);
            AIRBRAKE_BTN.store(false, Relaxed);
            FLAPS_STAGE.store(0, Relaxed);
            let cold = CFG_COLD_START.load(Relaxed);
            ENGINE_MASTER_OFF.store(cold, Release);
            ENGINE_MASTER_INSTANT.store(cold, Relaxed);
            ENGINE_MASTER_SYNC.store(cold, Release);
            let (is_jet, num_eng) = imp::probe_plane(target_p);
            IS_JET.store(is_jet, Relaxed);
            NUM_ENGINES.store(num_eng, Relaxed);
            viper::log!(
                "aircraft-tools: Flight Systems attached to plane {:#x}: jet={} engines={} cold_start={}",
                target_p,
                is_jet,
                num_eng,
                cold
            );
        }
    }

    if target_h != prev_h {
        PLAYER_HELI.store(target_h, Release);
        HELI_TAIL_CUT.store(false, Relaxed);
        if target_h == 0 {
            if target_p == 0 {
                ENGINE_MASTER_OFF.store(false, Relaxed);
                ENGINE_MASTER_SYNC.store(false, Relaxed);
            }
        } else {
            let num_eng = imp::probe_heli(target_h);
            NUM_ENGINES.store(num_eng, Relaxed);
            IS_JET.store(false, Relaxed);
            HELI_GOV_OFF_LIVE.store(CFG_HELI_GOV_OFF.load(Relaxed), Relaxed);
            let cold = CFG_COLD_START.load(Relaxed);
            ENGINE_MASTER_OFF.store(cold, Release);
            ENGINE_MASTER_INSTANT.store(cold, Relaxed);
            ENGINE_MASTER_SYNC.store(cold, Release);
            viper::log!(
                "aircraft-tools: Flight Systems attached to heli {:#x}: engines={} cold_start={}",
                target_h,
                num_eng,
                cold
            );
        }
    }

    // Update entity pool IDs for incoming homing missile RWR / Flares / Chaff matching.
    let active_veh = if target_p != 0 { target_p } else { target_h };
    PLAYER_VEH_POOL_ID.store(imp::entity_pool_id_of(active_veh).unwrap_or(0), Release);
    PLAYER_PED_POOL_ID.store(
        if active_veh != 0 {
            ped_addr.and_then(imp::entity_pool_id_of).unwrap_or(0)
        } else {
            0
        },
        Release,
    );

    if MACH_BOOM_PENDING.swap(false, AcqRel) {
        let mut a = viper::commands::Args::new();
        a.ptr(c"SMALL_EXPLOSION_SHAKE".as_ptr()).f32(0.45);
        // SAFETY: CAM::SHAKE_GAMEPLAY_CAM(const char* shakeName, float intensity)
        let _ = unsafe { g.call_by_hash(HASH_SHAKE_GAMEPLAY_CAM, &a, 0) };
    }
}

/// Spawns one PTFX burst from a prioritized list of loaded core GTA VI effects.
fn spawn_cm_ptfx(g: &Game<'_>, pos: Vec3, is_flare: bool) {
    const FLARE_FX: &[&str] = &[
        "exp_grd_flare",
        "proj_flare_trail",
        "weap_heist_flare_trail",
        "veh_backfire",
        "veh_exhaust_afterburner",
        "ent_sht_electrical_box",
        "exp_grd_petrol_pump_sparks",
    ];
    const CHAFF_FX: &[&str] = &[
        "ent_sht_electrical_box",
        "ent_brk_sparking_wires",
        "veh_respray_smoke",
        "ent_sht_steam",
        "veh_backfire",
    ];
    let list = if is_flare { FLARE_FX } else { CHAFF_FX };
    let opts = if is_flare {
        EffectOptions {
            rotation: Vec3::ZERO,
            scale: 1.8,
            colour: Some([1.0, 0.58, 0.14, 1.0]),
        }
    } else {
        EffectOptions {
            rotation: Vec3::ZERO,
            scale: 1.4,
            colour: Some([0.92, 0.96, 1.0, 0.85]),
        }
    };
    for &name in list {
        let eff = ParticleEffect::from_name(name);
        if g.is_particle_effect_loaded(eff) {
            if g.play_particle_effect(eff, pos, opts).is_ok() {
                PTFX_SPAWNED.fetch_add(1, Relaxed);
                return;
            }
        }
    }
    // Fallback: use the first loaded core particle effect tinted orange (flare) or silver (chaff).
    if let Some(&eff) = g.particle_effects().first() {
        if g.play_particle_effect(eff, pos, opts).is_ok() {
            PTFX_SPAWNED.fetch_add(1, Relaxed);
        }
    }
}

/// Streams live aircraft haptics to DualSense Options `v0.3.9` (`viper-dualsense-options::aircraft_haptics`).
fn push_dualsense_haptics(g: &Game<'_>, now: u64) {
    if !CFG_DS_HAPTICS.load(Relaxed) {
        return;
    }
    if now < DS_RETRY_AFTER_MS.load(Relaxed) || now.saturating_sub(DS_LAST_SENT_MS.load(Relaxed)) < 28 {
        return;
    }
    DS_LAST_SENT_MS.store(now, Relaxed);
    let turb = f32::from_bits(TURB_BITS.load(Relaxed));
    let g_load = f32::from_bits(G_LOAD_BITS.load(Relaxed));
    let ab_wet = AB_WET_ACTIVE.load(Relaxed);
    let mach_i = f32::from_bits(MACH_INTENSITY.load(Relaxed));
    let (turb_milli, g_centi, ab_u32, mach_milli) = pack_dualsense_haptics(turb, g_load, ab_wet, mach_i);
    DS_LAST_TURB.store(turb_milli, Relaxed);
    DS_LAST_GLOAD.store(g_centi, Relaxed);

    let args = viper::Args::new()
        .with(turb_milli)
        .with(g_centi)
        .with(ab_u32)
        .with(mach_milli);
    match g.call_export("viper-dualsense-options", "aircraft_haptics", &args) {
        Ok(_) => {
            DS_CALLS.fetch_add(1, Relaxed);
        }
        Err(_) => {
            // Back off cleanly for 5 s when DualSense Options isn't installed.
            DS_RETRY_AFTER_MS.store(now + 5_000, Relaxed);
        }
    }
}

/// High-frequency (16 ms) aerodynamic, propulsion, over-G, countermeasure & DualSense haptics tick.
pub fn physics_step(g: &Game<'_>, veh: &Vehicle<'_>) {
    let addr = veh.entity().address();
    if addr == 0 {
        return;
    }
    let is_plane = addr == PLAYER_VEH.load(Acquire);
    let is_heli = addr == PLAYER_HELI.load(Acquire);
    if !is_plane && !is_heli {
        return;
    }

    // Engine Master Switch & Cold Start sync via SET_VEHICLE_ENGINE_ON (stay_off prevents auto-start!).
    let master_off = ENGINE_MASTER_OFF.load(Acquire);
    let need_sync = ENGINE_MASTER_SYNC.swap(false, AcqRel);
    if need_sync {
        let instant = ENGINE_MASTER_INSTANT.swap(false, Relaxed);
        let _ = veh.set_engine_on(!master_off, instant, master_off);
    } else if master_off && veh.is_engine_on().unwrap_or(false) {
        let _ = veh.set_engine_on(false, true, true);
    }

    let now = g.now_ms();
    NOW_MS.store(now, Relaxed);
    let dt = 0.016f32;

    // 0. Stream DualSense haptics for both planes and helicopters.
    push_dualsense_haptics(g, now);

    let Ok(pos) = veh.position() else { return };
    let Ok(mut vel) = veh.velocity() else { return };
    let Ok([right, fwd, up]) = veh.basis() else { return };

    // 1. Countermeasure salvo bursts + falling IR flare trajectory simulation.
    let fl_left = FLARE_SALVO_LEFT.load(Relaxed);
    if fl_left > 0 && now >= FLARE_NEXT_BURST_MS.load(Relaxed) {
        FLARE_SALVO_LEFT.store(fl_left - 1, Relaxed);
        FLARE_NEXT_BURST_MS.store(now + CM_SALVO_INTERVAL_MS, Relaxed);
        let eject = Vec3::new(
            pos.x - fwd.x * 4.5 - up.x * 1.2,
            pos.y - fwd.y * 4.5 - up.y * 1.2,
            pos.z - fwd.z * 4.5 - up.z * 1.2,
        );
        let fvel = Vec3::new(
            vel.x - fwd.x * 14.0 - up.x * 7.0,
            vel.y - fwd.y * 14.0 - up.y * 7.0,
            vel.z - fwd.z * 14.0 - up.z * 7.0,
        );
        FLARE_POS[0].store(eject.x.to_bits(), Relaxed);
        FLARE_POS[1].store(eject.y.to_bits(), Relaxed);
        FLARE_POS[2].store(eject.z.to_bits(), Relaxed);
        FLARE_VEL[0].store(fvel.x.to_bits(), Relaxed);
        FLARE_VEL[1].store(fvel.y.to_bits(), Relaxed);
        FLARE_VEL[2].store(fvel.z.to_bits(), Relaxed);
        spawn_cm_ptfx(g, eject, true);
    } else if now < FLARE_ACTIVE_UNTIL.load(Relaxed) {
        // Advance simulated falling flare coordinates for live IR missile seduction.
        let fx = f32::from_bits(FLARE_POS[0].load(Relaxed));
        let fy = f32::from_bits(FLARE_POS[1].load(Relaxed));
        let fz = f32::from_bits(FLARE_POS[2].load(Relaxed));
        let vx = f32::from_bits(FLARE_VEL[0].load(Relaxed)) * (1.0 - 0.65 * dt);
        let vy = f32::from_bits(FLARE_VEL[1].load(Relaxed)) * (1.0 - 0.65 * dt);
        let vz = f32::from_bits(FLARE_VEL[2].load(Relaxed)) * (1.0 - 0.65 * dt) - 9.8 * dt;
        FLARE_POS[0].store((fx + vx * dt).to_bits(), Relaxed);
        FLARE_POS[1].store((fy + vy * dt).to_bits(), Relaxed);
        FLARE_POS[2].store((fz + vz * dt).to_bits(), Relaxed);
        FLARE_VEL[0].store(vx.to_bits(), Relaxed);
        FLARE_VEL[1].store(vy.to_bits(), Relaxed);
        FLARE_VEL[2].store(vz.to_bits(), Relaxed);
    }

    let ch_left = CHAFF_SALVO_LEFT.load(Relaxed);
    if ch_left > 0 && now >= CHAFF_NEXT_BURST_MS.load(Relaxed) {
        CHAFF_SALVO_LEFT.store(ch_left - 1, Relaxed);
        CHAFF_NEXT_BURST_MS.store(now + CM_SALVO_INTERVAL_MS, Relaxed);
        let eject = Vec3::new(
            pos.x - fwd.x * 5.0,
            pos.y - fwd.y * 5.0,
            pos.z - fwd.z * 5.0,
        );
        spawn_cm_ptfx(g, eject, false);
    }

    let speed = vel.length();
    let prev_speed = f32::from_bits(SPEED_MS.swap(speed.to_bits(), Relaxed));
    PREV_SPEED_MS.store(prev_speed.to_bits(), Relaxed);

    if is_heli {
        return;
    }

    // 2. Optional Airframe Over-G Structural Breakup (planes only).
    if CFG_OVERG_BREAK.load(Relaxed) && !OVERG_SHEARED.load(Relaxed) {
        let g_load = if OVERG_FORCE_TEST.load(Relaxed) {
            12.5f32
        } else {
            f32::from_bits(G_LOAD_BITS.load(Relaxed))
        };
        let prev_tick = OVERG_LAST_TICK_MS.swap(now, Relaxed);
        let dt_ms = if prev_tick == 0 {
            16
        } else {
            now.saturating_sub(prev_tick).clamp(8, 120) as u32
        };
        let limit_g = (CFG_OVERG_LIMIT_TENTHS.load(Relaxed) as f32) / 10.0;
        let dur_ms = (CFG_OVERG_SECS_TENTHS.load(Relaxed) as u32) * 100;
        let (next_acc, warn, should_break) =
            step_overg_timer(g_load, limit_g, dur_ms, OVERG_ACCUM_MS.load(Relaxed), dt_ms);
        OVERG_ACCUM_MS.store(next_acc, Relaxed);
        OVERG_WARN.store(warn, Relaxed);
        if warn && now.saturating_sub(OVERG_LAST_SHAKE_MS.load(Relaxed)) >= 450 {
            OVERG_LAST_SHAKE_MS.store(now, Relaxed);
            let mut a = viper::commands::Args::new();
            a.ptr(c"SMALL_EXPLOSION_SHAKE".as_ptr()).f32(0.18);
            let _ = unsafe { g.call_by_hash(HASH_SHAKE_GAMEPLAY_CAM, &a, 0) };
        }
        if should_break {
            OVERG_SHEARED.store(true, Release);
            OVERG_WARN.store(false, Relaxed);
            OVERG_ACCUM_MS.store(0, Relaxed);
            OVERG_FORCE_TEST.store(false, Relaxed);
            if let Some(bone_name) = imp::detach_overg_surface(addr) {
                viper::log!("aircraft-tools: OVER-G structural failure ({g_load:.1}G > {limit_g:.1}G): sheared {bone_name}");
                let _ = g.notify(&format!("OVER-G FAILURE ({g_load:.1}G): {bone_name} sheared off!"));
            } else {
                viper::log!("aircraft-tools: OVER-G threshold reached ({g_load:.1}G), no detachable surface bone found");
            }
        }
    }

    // 3. Mach cone / boom state:
    //    - Hysteresis-guarded Mach 1 crossing fires GTA VI's real native `FIRE::ADD_EXPLOSION`
    //      (type=4, damageScale=0.0, audible=true, invisible=true, shake=0.45, 22m behind tail)
    //      for an unmistakable, thunderous in-game sonic boom with zero damage or fireball!
    //    - Opens a short 380 ms `MACH_VAPOR_UNTIL_MS` window so `cond_vfx_hook` spawns 3 symmetric
    //      fuselage/wing-root condensation puffs that expand and dissipate (never trailing!).
    let is_jet = IS_JET.load(Relaxed);
    if CFG_MACH_CONE.load(Relaxed) && is_jet {
        let mach = CFG_MACH_SPEED.load(Relaxed) as f32;
        let inten = mach_cone_intensity(speed, mach);
        MACH_ACTIVE.store(inten > 0.0, Relaxed);
        MACH_INTENSITY.store(inten.to_bits(), Relaxed);
        let armed = MACH_BOOM_ARMED.load(Relaxed);
        let (next_armed, fired) = step_mach_boom_hysteresis(
            armed,
            speed,
            mach,
            now,
            MACH_LAST_BOOM_MS.load(Relaxed),
        );
        MACH_BOOM_ARMED.store(next_armed, Relaxed);
        if fired {
            MACH_LAST_BOOM_MS.store(now, Relaxed);
            MACH_VAPOR_UNTIL_MS.store(now + MACH_VAPOR_BURST_MS, Release);
            MACH_BOOMS.fetch_add(1, Relaxed);
            MACH_BOOM_PENDING.store(true, Release);
            let boom_pos = Vec3::new(
                pos.x - fwd.x * 22.0,
                pos.y - fwd.y * 22.0,
                pos.z - fwd.z * 22.0,
            );
            let mut a = viper::commands::Args::new();
            a.vec3(boom_pos)
                .i32(4) // EXP_TAG_ROCKET: deep, punchy sonic boom blast
                .f32(0.0) // damageScale = 0.0 (zero damage!)
                .bool(true) // isAudible = true (real in-game explosion sound!)
                .bool(true) // isInvisible = true (no fireball VFX!)
                .f32(0.45); // cameraShake
            // SAFETY: verified FIRE::ADD_EXPLOSION(vec3, i32, f32, bool, bool, f32) at 0x03C0_4930.
            let _ = unsafe { g.call_by_hash(HASH_ADD_EXPLOSION, &a, 0) };
            imp::trigger_condensation_audio(addr, 1.0, 1.0);
        }
    } else {
        MACH_ACTIVE.store(false, Relaxed);
        MACH_INTENSITY.store(0, Relaxed);
        MACH_VAPOR_UNTIL_MS.store(0, Relaxed);
    }

    // 3b. Refresh cached `crSkeleton*` & control-surface bone indices so our post-skeleton hook
    // (`crSkeleton::PoseAndUpdateFused`, Hook #15) rotates 3D flaps/airbrakes right before draw!
    imp::refresh_plane_surface_bones(addr);
    let _ = right;

    let mut changed = false;
    let fwd_speed = vel.x * fwd.x + vel.y * fwd.y + vel.z * fwd.z;

    // 4. Wet Afterburner & Dry MIL propulsion forces now run at exact 60/120 Hz physics rate
    // inside `solver_hook` via GTA VI's native `Plane_ApplyLinearForce` (`0x002C_9260`), so
    // script-timer rate never throttles supersonic acceleration or high-altitude climb!
    let num_eng = NUM_ENGINES.load(Relaxed);
    let off_mask = ENG_OFF_MASK.load(Relaxed);
    let active_engines = if num_eng == 0 {
        1
    } else {
        (0..num_eng.min(8)).filter(|&i| (off_mask & (1 << i)) == 0).count()
    };
    let rev_on = REV_THRUST_ON.load(Relaxed);
    let taxi_rev = TAXI_REV_ON.load(Relaxed);

    // 5. Airbrake aerodynamic drag.
    let abrk = effective_airbrake();
    if abrk > 0.02 && speed > 2.5 {
        let decel = (abrk * (4.5 + 0.22 * speed) * dt).min(speed * 0.45);
        let inv = 1.0 / speed;
        vel.x -= vel.x * inv * decel;
        vel.y -= vel.y * inv * decel;
        vel.z -= vel.z * inv * decel;
        changed = true;
    }

    // 6. Flaps: extra low-speed lift + induced flap drag.
    let flp = effective_flaps();
    if flp > 0.02 && speed > 8.0 {
        let speed_gain = ((speed - 8.0) / 35.0).clamp(0.0, 1.0) * (1.0 - ((speed - 65.0) / 60.0).clamp(0.0, 0.75));
        let lift = flp * 5.2 * speed_gain * dt;
        vel.x += up.x * lift;
        vel.y += up.y * lift;
        vel.z += up.z * lift;
        let flap_drag = (flp * (1.4 + 0.065 * speed) * dt).min(speed * 0.25);
        let inv = 1.0 / speed;
        vel.x -= vel.x * inv * flap_drag;
        vel.y -= vel.y * inv * flap_drag;
        vel.z -= vel.z * inv * flap_drag;
        changed = true;
    }

    // 7. Airliner / Jet Thrust Reversers & Plane Taxi Reverse Gear (zero forward creep).
    // Note: GTA VI's static landing-gear tyre friction absorbs small per-tick delta velocity
    // nudges back to 0.0 m/s, so during ground reverse pushback we ramp `TAXI_REV_CUR_SPD`
    // smoothly and apply it directly along horizontal `-fwd` (keeping `vel.z` grounded while
    // HOTAS yaw steers the nosewheel).
    if (rev_on || taxi_rev) && active_engines > 0 && !master_off {
        let eng_ratio = if num_eng > 0 {
            (active_engines as f32) / (num_eng as f32)
        } else {
            1.0
        };
        let tl_bits = THR_LEFT.load(Relaxed);
        let lever_thr = if tl_bits != NONE_F32 {
            f32::from_bits(tl_bits).clamp(0.0, 1.0)
        } else {
            f32::from_bits(LAST_THROTTLE.load(Relaxed)).abs().clamp(0.0, 1.0)
        };
        let thr_cmd = lever_thr.max(0.75).clamp(0.5, 1.0);
        if rev_on && fwd_speed > 0.8 {
            // Active landing rollout braking: strong reverse deceleration along -fwd.
            TAXI_REV_CUR_SPD.store(0, Relaxed);
            let rev_accel = ((22.0 + 0.20 * fwd_speed) * thr_cmd * eng_ratio * dt).min(fwd_speed + 0.5);
            vel.x -= fwd.x * rev_accel;
            vel.y -= fwd.y * rev_accel;
            vel.z -= fwd.z * rev_accel;
            changed = true;
        } else if !taxi_rev || speed < 15.0 {
            // Smooth breakaway reverse pushback / powerback (4.2 m/s idle -> 7.0 m/s full lever).
            let prev = f32::from_bits(TAXI_REV_CUR_SPD.load(Relaxed));
            let tgt = if rev_on {
                (4.5 + 3.5 * lever_thr) * eng_ratio
            } else {
                (4.2 + 2.8 * lever_thr) * eng_ratio
            };
            let next = step_taxi_reverse_speed(prev, tgt, dt);
            TAXI_REV_CUR_SPD.store(next.to_bits(), Relaxed);
            let hlen2 = fwd.x * fwd.x + fwd.y * fwd.y;
            let (fx, fy) = if hlen2 > 1e-4 {
                let mut r = hlen2;
                let mut k = 0;
                while k < 6 {
                    r = 0.5 * (r + hlen2 / r);
                    k += 1;
                }
                (fwd.x / r, fwd.y / r)
            } else {
                (fwd.x, fwd.y)
            };
            vel.x = -fx * next;
            vel.y = -fy * next;
            if fwd.z < -0.02 {
                // Assist smooth pushback up slight tarmac inclines without lifting wheels off ground.
                vel.z = vel.z.max((-fwd.z * next).min(2.5));
            }
            changed = true;
        }
    } else {
        TAXI_REV_CUR_SPD.store(0, Relaxed);
    }

    // 8. One-shot diagnostic takeoff telemetry log (helps diagnose airbrake/flaps/thrust issues).
    let raw_thr_now = f32::from_bits(LAST_THROTTLE.load(Relaxed));
    if !TAKEOFF_LOGGED.load(Relaxed) && speed >= 15.0 {
        TAKEOFF_LOGGED.store(true, Relaxed);
        let (engs, ecnt) = imp::engine_hud_telemetry();
        viper::log!(
            "aircraft-tools: takeoff telemetry: spd={:.1}m/s thr={:.2} brk={:.2} flp={:.2} ab={}/wet={} rev={} taxiRev={} split={} offMask={:#x} engs={:?}/{}",
            speed,
            raw_thr_now,
            abrk,
            flp,
            AB_SWITCH_ON.load(Relaxed),
            AB_WET_ACTIVE.load(Relaxed),
            rev_on,
            taxi_rev,
            SPLIT_THROTTLE.load(Relaxed),
            off_mask,
            &engs[..ecnt.min(4) as usize],
            ecnt
        );
    } else if raw_thr_now > 0.65 && speed < 12.0 && !rev_on && !taxi_rev && !master_off {
        let start = TAKEOFF_SLOW_MS.load(Relaxed);
        if start == 0 {
            TAKEOFF_SLOW_MS.store(now, Relaxed);
        } else if now.saturating_sub(start) >= 4_000 {
            TAKEOFF_SLOW_MS.store(now + 26_000, Relaxed);
            let (engs, ecnt) = imp::engine_hud_telemetry();
            viper::log!(
                "aircraft-tools: slow-roll telemetry: spd={:.1}m/s thr={:.2} brk={:.2} flp={:.2} offMask={:#x} split={} engs={:?}/{}",
                speed,
                raw_thr_now,
                abrk,
                flp,
                off_mask,
                SPLIT_THROTTLE.load(Relaxed),
                &engs[..ecnt.min(4) as usize],
                ecnt
            );
        }
    } else if speed < 3.0 && raw_thr_now < 0.2 {
        TAKEOFF_LOGGED.store(false, Relaxed);
        TAKEOFF_SLOW_MS.store(0, Relaxed);
    }

    if changed && vel.x.is_finite() && vel.y.is_finite() && vel.z.is_finite() {
        let len = vel.length();
        if len > 285.0 {
            let s = 285.0 / len;
            vel = Vec3::new(vel.x * s, vel.y * s, vel.z * s);
        }
        let _ = veh.set_velocity(vel);
    }
}

/// Diagnostic line for `test-hook` telemetry.
#[cfg(feature = "test-hook")]
pub fn diag_line() -> String {
    let st = status();
    let (rpms, off_bytes, rev_bytes, fbw_byte, c19_flags, prop_vis) = imp::read_live_internals();
    let (hud_ok, hud_vis, hud_pushes) = crate::hud_panel::diag_stats();
    format!(
        "sys[hooks={} ceil={:.0}(h={}) jet={} heli={} engs={} engOff={} taxiS={} glim={}(fbw={},c19={:#x}) G={:.2} turb={:.3} overg(w={},sh={}) ab={}/wet={} mach={}/booms={}(vfx={},h={:#x}) brk={:.2}(rad={:.2}) flp={:.2}(rad={:.2}) surf(h={},v={}) rev={} taxiRev={} split={} hud(ok={},vis={},n={}) hGov={} hRpm={:.2} tailCut={} rwr={} cm(fl={},ch={},def={}) ptfx={} ds(calls={},t={},g={}) | hits:solv={} eng={} pSpin={} hSolv={} hEng={} hom={} rwrH={} | rpms={:?} offB={:?} revB={:?} propVis={:?}]",
        st.hooks_installed,
        st.ceiling_z_live,
        CEILING_HOOK_HITS.load(Relaxed),
        st.is_jet,
        st.is_heli,
        st.num_engines,
        st.engine_master_off,
        TAXI_STEER_CALLS.load(Relaxed),
        st.glim_override,
        fbw_byte,
        c19_flags,
        st.g_load,
        st.turbulence,
        st.overg_warn,
        st.overg_sheared,
        st.ab_switch_on,
        st.ab_wet_active,
        st.mach_active,
        st.mach_booms,
        MACH_VFX_HITS.load(Relaxed),
        MACH_PTFX_HASH_SEEN.load(Relaxed),
        st.airbrake,
        f32::from_bits(SURF_LAST_BRK_RAD.load(Relaxed)),
        st.flaps,
        f32::from_bits(SURF_LAST_FLAP_RAD.load(Relaxed)),
        SURF_DEFLECT_HITS.load(Relaxed),
        SURF_VIS_APPLIED.load(Relaxed),
        st.rev_thrust_on,
        st.taxi_rev_on,
        st.split_active,
        hud_ok,
        hud_vis,
        hud_pushes,
        st.heli_gov_off,
        st.heli_rpm_target,
        st.heli_tail_cut,
        st.rwr_active,
        st.flares_deployed,
        st.chaff_deployed,
        st.cm_defeated,
        PTFX_SPAWNED.load(Relaxed),
        DS_CALLS.load(Relaxed),
        DS_LAST_TURB.load(Relaxed),
        DS_LAST_GLOAD.load(Relaxed),
        SOLVER_HITS.load(Relaxed),
        ENGINE_HITS.load(Relaxed),
        PROP_SPIN_HITS.load(Relaxed),
        HELI_SOLVER_HITS.load(Relaxed),
        HELI_ENGINE_HITS.load(Relaxed),
        HOMING_HITS.load(Relaxed),
        RWR_HITS.load(Relaxed),
        rpms,
        off_bytes,
        rev_bytes,
        prop_vis,
    )
}

/// Smoothly ramps plane ground reverse pushback speed (`m/s`, positive magnitude along `-fwd`)
/// so landing gear cleanly breaks static tyre friction and caps smoothly at `target`.
pub fn step_taxi_reverse_speed(prev: f32, target: f32, dt: f32) -> f32 {
    let cur = if prev.is_finite() { prev.max(0.0) } else { 0.0 };
    let tgt = if target.is_finite() { target.clamp(0.0, 10.0) } else { 0.0 };
    let step = (3.8 * dt.clamp(0.004, 0.1)).max(0.02);
    if cur < tgt {
        (cur + step).min(tgt)
    } else {
        (cur - step * 1.5).max(tgt)
    }
}

// --- Windows x86_64 Engine Implementation -------------------------------------------------------

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod imp {
    use super::*;
    use alloc::vec::Vec;
    use viper::hooks;

    // Verified RVAs (Scarlett 1.0.2.1, ImageBase 0x140000000):
    const CEILING_Z_RVA: u32 = 0x0616_2460; // g_PlayerFlightCeilingZ (700.0f)
    // `Aero_GetAirDensityAtAltitude` (`0x0523_ED70`) lookup table:
    //   alt[0..3] @ `0x0651_C2A0` = `[0.0, 800.0, 2000.0]`
    //   rho[0..3] @ `0x0651_C2AC` = `[1.0, 1.0, 0.0]`
    // Patching `rho[2]` (`0x0651_C2B4`) from `0.0f` -> `1.0f` eliminates the 1,900–2,000 m
    // aerodynamic vacuum across all 6 callers so native lift & pitch/roll/yaw controls work at any altitude!
    const AIR_DENSITY_TOP_RVA: u32 = 0x0651_C2B4;

    // Phase 1 detours:
    const SOLVER_RVA: u32 = 0x002C_8C70; // Plane_AeroPhysicsSolver
    const SOLVER_PROLOGUE: [u8; 18] = [
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x53, 0x48, 0x81, 0xec, 0x50, 0x02, 0x00, 0x00,
    ];

    const AIRFOILS_RVA: u32 = 0x002C_B1A0; // PlaneAero_ComputeAirfoils
    const AIRFOILS_PROLOGUE: [u8; 18] = [
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x53, 0x48, 0x81, 0xec, 0xc0, 0x00, 0x00, 0x00,
    ];

    const ENGINE_THRUST_RVA: u32 = 0x002C_AC40; // PlaneAero_EngineThrust
    const ENGINE_THRUST_PROLOGUE: [u8; 19] = [
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xec, 0xe8, 0x00, 0x00, 0x00,
    ];

    const ENGINE_UPDATE_RVA: u32 = 0x0533_4D40; // Engine_Update
    const ENGINE_UPDATE_PROLOGUE: [u8; 19] = [
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xec, 0x08, 0x01, 0x00, 0x00,
    ];

    const AB_VFX_RVA: u32 = 0x0339_2FD0; // VehicleVfx_UpdateThrottleEngineFx
    const AB_VFX_PROLOGUE: [u8; 22] = [
        0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xec, 0xf0, 0x00, 0x00, 0x00,
        0xc5, 0xf8, 0x29, 0xbc, 0x24, 0xe0, 0x00, 0x00, 0x00,
    ];

    const COND_VFX_RVA: u32 = 0x0339_3640; // PlaneVfx_UpdateCondensation
    const COND_VFX_PROLOGUE: [u8; 19] = [
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xec, 0xc8, 0x02, 0x00, 0x00,
    ];

    // Phase 2 detours (all verified in game_scarlett_master.exe):
    const HELI_SOLVER_RVA: u32 = 0x038E_6E40; // CHeli_FlightPhysicsSolver (helicopters: Buzzard, Volatus, etc.)
    const HELI_SOLVER_PROLOGUE: [u8; 19] = [
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xec, 0x98, 0x03, 0x00, 0x00,
    ];

    const VTOL_SOLVER_RVA: u32 = 0x038E_5D50; // Aircraft_VtolHoverSolver (VTOL planes in hover mode)
    const VTOL_SOLVER_PROLOGUE: [u8; 18] = [
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x53, 0x48, 0x81, 0xec, 0x80, 0x03, 0x00, 0x00,
    ];

    const HELI_ENGINE_RVA: u32 = 0x00A8_3150; // Heli_EngineUpdate
    const HELI_ENGINE_PROLOGUE: [u8; 19] = [
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xec, 0xd8, 0x00, 0x00, 0x00,
    ];

    const HOMING_UPDATE_RVA: u32 = 0x01A8_1CB0; // CProjectileRocket_UpdateHoming
    const HOMING_UPDATE_PROLOGUE: [u8; 17] = [
        0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xec, 0x70, 0x01, 0x00, 0x00,
    ];

    const RWR_NOTIFY_RVA: u32 = 0x03D6_C800; // Vehicle_NotifyIncomingHomingMissile
    const RWR_NOTIFY_PROLOGUE: [u8; 20] = [
        0x56, 0x48, 0x83, 0xec, 0x20, 0xc5, 0xfa, 0x10, 0x81, 0x08, 0x01, 0x00, 0x00,
        0x83, 0xb9, 0x04, 0x01, 0x00, 0x00, 0x00,
    ];

    // Root flight ceiling detours (bypasses 700m player ceiling, 2450m NPC ceiling & zone ceilings
    // for the player's aircraft cleanly without modifying shared .rdata constants):
    const AIR_DENSITY_CEIL_RVA: u32 = 0x0018_F670; // Aircraft_AirDensityCeiling(veh, z) -> f32
    const AIR_DENSITY_CEIL_PROLOGUE: [u8; 18] = [
        0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x60, 0xc5, 0xf8, 0x29, 0x74, 0x24, 0x50,
        0x48, 0x8d, 0x7c, 0x24, 0x28,
    ];

    const GET_CEILING_Z_RVA: u32 = 0x00B8_4C90; // GetFlightCeilingZ(veh) -> f32
    const GET_CEILING_Z_PROLOGUE: [u8; 17] = [
        0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x50, 0x48, 0x8d, 0x7c, 0x24, 0x28,
        0x48, 0x8d, 0x5c, 0x24, 0x40,
    ];

    // Visual 3D control-surface bone deflection update (`PlaneAero_UpdateControlSurfaceDeflections`):
    // writes `[wing + 0x30] + j*8 + 0/+4` (aero & visual bone radians) consumed by the skeleton animator.
    const SURF_DEFLECT_RVA: u32 = 0x002C_A680;
    const SURF_DEFLECT_PROLOGUE: [u8; 19] = [
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53,
        0x48, 0x81, 0xec, 0xb8, 0x00, 0x00, 0x00,
    ];

    // Hook 14: `PropUnit_UpdateSpin` (`RVA 0x0505_6C20`) — updates each Comp39 propulsion unit's
    // visual turbine/propeller blade rotation `[unit + 0x0C]` omega, `[unit + 0x10]` angle, and
    // `[unit + 0x4C8]` blur disc blend. Hooking this lets individually shut-off engines on multi-
    // engine aircraft (`jet2`, etc.) visibly spool down and stop spinning completely!
    const PROP_SPIN_RVA: u32 = 0x0505_6C20;
    const PROP_SPIN_PROLOGUE: [u8; 19] = [
        0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x60, 0xc5, 0x78, 0x29, 0x44, 0x24, 0x50,
        0xc5, 0xf8, 0x29, 0x7c, 0x24, 0x40,
    ];

    // Hook 15 & 16: Uncontested callers of `crSkeleton::PoseAndUpdateFused` (`0x04DA_5740`).
    // `0x0032_9710` (`skel_veh`, vehicle skeleton pose wrapper where `skel = [rcx + 0x00]`) and
    // `0x04DA_5670` (`skel_sync`, sync wrapper) are 100% uncontested alongside ped/body mods
    // (replacing `0x048A_B3F0` which conflicted with ped mods as `skel_job:busy`).
    const SKEL_VEH_RVA: u32 = 0x0032_9710;
    const SKEL_VEH_PROLOGUE: [u8; 14] = [
        0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x30, 0x48, 0x8b, 0x79, 0x08, 0x48, 0x89, 0xce,
    ];
    const SKEL_SYNC_RVA: u32 = 0x04DA_5670;
    const SKEL_SYNC_PROLOGUE: [u8; 19] = [
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53,
        0x48, 0x83, 0xec, 0x38, 0x48, 0x89, 0xd6,
    ];

    // Hook 17: `CeilingLimitAction` (`RVA 0x00B8_5580`) — called by GTA VI's height-boundary
    // controller when `pos.z > ceiling_z + 175` OR when vehicle/zone flag `0x452 & 2` overrides
    // `GetFlightCeilingZ` with a hard ceiling. Forcing `above = 0` prevents control lockout!
    const CEIL_ACT_RVA: u32 = 0x00B8_5580;
    const CEIL_ACT_PROLOGUE: [u8; 14] = [
        0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x78, 0xc5, 0xf8, 0x29, 0x74, 0x24, 0x60,
    ];

    // Hook 18: Main per-frame skeleton pose worker (`0x02BB_4390`, calls `PoseAndUpdateFused`
    // at `0x02BB_4564` every rendered frame for vehicles!).
    const SKEL_MAIN_RVA: u32 = 0x02BB_4390;
    const SKEL_MAIN_PROLOGUE: [u8; 16] = [
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x48,
    ];

    // Hook 19: Render camera frame -> viewport projection builder (`0x04A2_47E0`, 15-byte prologue,
    // 100% uncontested). `rcx` = `camFrame*` where `+0x50` is the final rendered FOV (`f32`) right
    // before GPU upload — locks out aircraft weapon-aim FOV zoom-in cleanly!
    const CAM_PROJ_RVA: u32 = 0x04A2_47E0;
    const CAM_PROJ_PROLOGUE: [u8; 15] = [
        0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x48, 0xc5, 0xf8, 0x29, 0x74, 0x24, 0x30,
    ];

    // Helper game function RVAs (called, not hooked):
    const APPLY_LINEAR_FORCE_RVA: usize = 0x002C_9260;  // Plane_ApplyLinearForce(force_vec4*, veh*)
    const SET_ENTITY_MAX_SPEED_RVA: usize = 0x0275_1180; // SetEntityMaxSpeed(model_info*, [veh+0x38], max_speed)
    const LOOKUP_COND_VFX_INFO_RVA: usize = 0x0405_AD30; // LookupPlaneCondVfxInfo(id) -> info* (hash at +0x00)
    const APPLY_COND_CMD_RVA: usize = 0x0339_3E60;       // PlaneVfx_ApplyCondensationCmd(cmd*) (sets both speed & angle evo!)
    const GET_POS_RVA: usize = 0x04DC_3790;            // DecodeQuantizedPos(in_q16*, out_vec4*)
    const COMP13_PHYS_GET_RVA: usize = 0x050B_B780;    // Physics component getter (comp_id -> comp13*)
    const GET_MASS_RVA: usize = 0x04DD_13D0;           // phInst_GetMass([comp13 + 8] -> f32)
    const GET_VEL_RVA: usize = 0x04E4_0A00;            // Comp13_GetVelocity(comp13*, out_vec4*)
    const COMP12_GET_RVA: usize = 0x04EC_2D10;
    const COMP13_OBJ_GET_RVA: usize = 0x0536_ABF0;
    const COMP18_GET_RVA: usize = 0x0505_72A0;
    const COMP19_GET_RVA: usize = 0x0529_9740;
    const COMP39_GET_RVA: usize = 0x04EB_BF10;
    const COMP39_GET_ENGINE_RVA: usize = 0x0505_7230;
    const COMP46_GET_RVA: usize = 0x0502_B780;
    const PROP_UNIT_STRIDE: usize = 0x540;
    const SET_STEERING_RVA: usize = 0x03D1_F2B0;
    const SET_AIRBRAKE_RVA: usize = 0x03D1_F4B0;
    const SET_BONE_ANGLE_RVA: usize = 0x00B3_8AE0;
    const COND_AUDIO_RVA: usize = 0x0453_5110;
    const ENTITY_POOLS_RVA: usize = 0x0ABB_E7C0;
    const SET_HOMING_TARGET_RVA: usize = 0x01B9_7BA0;
    const GET_SKELETON_RVA: usize = 0x04E2_58A0;
    const BONE_HASH_LOOKUP_RVA: usize = 0x0007_46E0;
    const DETACH_BONE_FRAG_RVA: usize = 0x0528_A840;
    const ON_SURFACE_DETACHED_RVA: usize = 0x020F_D9A0;

    const ENGINE_STRIDE: usize = 0x120;
    const AIRFOIL_STRIDE: usize = 0x90;

    static GAME_BASE: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_SOLVER: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_AIRFOILS: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_ENG_THRUST: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_ENG_UPDATE: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_AB_VFX: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_COND_VFX: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_HELI_SOLVER: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_VTOL_SOLVER: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_HELI_ENG: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_HOMING: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_RWR: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_AIR_DENSITY_CEIL: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_GET_CEILING_Z: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_SURF_DEFLECT: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_PROP_SPIN: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_SKEL_VEH: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_SKEL_SYNC: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_CEIL_ACT: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_SKEL_MAIN: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_CAM_PROJ: AtomicUsize = AtomicUsize::new(0);
    static OURS: AtomicU32 = AtomicU32::new(0);

    type SolverFn = unsafe extern "system" fn(*mut u8, *mut u8, *mut u8, *mut u8);
    type SurfDeflectFn = unsafe extern "system" fn(*mut u8, *mut u8, *mut u8);
    type PropSpinFn = unsafe extern "system" fn(*mut u8, *mut u8, f32, f32, u8);
    type SkelVehFn = unsafe extern "system" fn(*mut u8);
    type SkelSyncFn = unsafe extern "system" fn(*mut u8, *mut u8, *mut u8);
    type SkelMainFn = unsafe extern "system" fn(*mut u8) -> u8;
    type CamProjFn = unsafe extern "system" fn(*mut u8, *mut u8, *mut u8);
    type CeilActFn = unsafe extern "system" fn(*mut u8, u32, u8, f32, f32);
    type ApplyLinearForceFn = unsafe extern "system" fn(*const [f32; 4], *mut u8);
    type SetEntityMaxSpeedFn = unsafe extern "system" fn(*const u8, *const u8, f32);
    type LookupCondVfxInfoFn = unsafe extern "system" fn(u32) -> *const u8;
    type ApplyCondCmdFn = unsafe extern "system" fn(*const u8);
    type GetPosFn = unsafe extern "system" fn(*const u8, *mut [f32; 4]);
    type GetMassFn = unsafe extern "system" fn(*const u8) -> f32;
    type GetVelFn = unsafe extern "system" fn(*const u8, *mut [f32; 4]);
    type Comp39GetEngFn = unsafe extern "system" fn(*mut u8, i32) -> *mut u8;
    type SetBoneAngleFn = unsafe extern "system" fn(*mut u8, i32, f32, u8);
    type AirfoilsFn = unsafe extern "system" fn(i32, *mut u8, *const u8, *const u8);
    type EngThrustFn = unsafe extern "system" fn(*mut u8, *mut u8, *mut u8, *mut u8, *const u8, *const u8, u8) -> f32;
    type EngUpdateFn = unsafe extern "system" fn(*mut u8, *const u8, f32, f32, f32);
    type VfxFn = unsafe extern "system" fn(*const u8, *const u8);
    type HeliSolverFn = unsafe extern "system" fn(*mut u8, *mut u8, *mut u8, f32, u8, f32);
    type VtolSolverFn = unsafe extern "system" fn(*mut u8, *mut u8, *mut u8, f32, f32, f32);
    type HeliEngFn = unsafe extern "system" fn(*mut u8, *mut u8, f32, f32, f32, u8);
    type HomingFn = unsafe extern "system" fn(*mut u8);
    type RwrFn = unsafe extern "system" fn(*mut u8, f32);
    type AirDensityCeilFn = unsafe extern "system" fn(*mut u8, f32) -> f32;
    type GetCeilingZFn = unsafe extern "system" fn(*mut u8) -> f32;

    type CompGetFn = unsafe extern "system" fn(u32) -> *mut u8;
    type SetSteeringFn = unsafe extern "system" fn(*mut u8, f32);
    type SetAirbrakeFn = unsafe extern "system" fn(*mut u8, f32, u32);
    type CondAudioFn = unsafe extern "system" fn(*const u8, f32, f32);
    type SetHomingTargetFn = unsafe extern "system" fn(*mut u8, *const u8);
    type GetSkelFn = unsafe extern "system" fn(*const u8) -> *const u8;
    type BoneLookupFn = unsafe extern "system" fn(*const u8, u32, *mut i32) -> u8;
    type DetachBoneFn = unsafe extern "system" fn(*mut u8, i32, i32, f32, u8, usize, u8);
    type OnSurfDetachedFn = unsafe extern "system" fn(*mut u8, u32, f32);

    fn base() -> usize {
        let b = GAME_BASE.load(Acquire);
        if b != 0 {
            return b;
        }
        let b = hooks::game_base();
        if b != 0 {
            GAME_BASE.store(b, Release);
        }
        b
    }

    unsafe fn veh_comp_id(veh: *const u8) -> u32 {
        if veh.is_null() {
            return 0;
        }
        veh.add(0x9C).cast::<u32>().read_unaligned()
    }

    unsafe fn detect_jet(veh: *const u8) -> bool {
        if veh.is_null() {
            return false;
        }
        let model_info = veh.add(0x20).cast::<usize>().read_unaligned();
        if model_info < 0x10000 {
            return false;
        }
        let skeleton_ptr = (model_info as *const u8).add(0xF8).cast::<usize>().read_unaligned();
        if skeleton_ptr < 0x10000 {
            return false;
        }
        let bones = (skeleton_ptr as *const usize).read_unaligned();
        if bones < 0x10000 {
            return false;
        }
        let bone_idx = (bones as *const u8).add(0x34A).cast::<i16>().read_unaligned();
        bone_idx != -1
    }

    unsafe fn get_comp(rva: usize, comp_id: u32) -> *mut u8 {
        let b = base();
        if b == 0 || comp_id == 0 {
            return core::ptr::null_mut();
        }
        core::mem::transmute::<usize, CompGetFn>(b + rva)(comp_id)
    }

    unsafe fn compute_entity_pool_id(ent: *const u8) -> Option<u32> {
        let b = base();
        if b == 0 || ent.is_null() {
            return None;
        }
        let pool_idx = ent.add(0x30).read() as usize;
        if pool_idx >= 32 {
            return None;
        }
        let pool = ((b + ENTITY_POOLS_RVA) as *const usize).add(pool_idx).read_unaligned();
        if pool < 0x10000 {
            return None;
        }
        let items = (pool as *const usize).read_unaligned();
        let stride = (pool as *const u8).add(8).cast::<u32>().read_unaligned() as usize;
        let gens = (pool as *const u8).add(0x28).cast::<usize>().read_unaligned();
        if items < 0x10000 || stride == 0 || gens < 0x10000 || (ent as usize) < items {
            return None;
        }
        let slot = ((ent as usize) - items) / stride;
        let slot_masked = (slot as u32) & 0x1_FFFF;
        let gen = (gens as *const u32).add(slot_masked as usize).read_unaligned();
        Some(((pool_idx as u32 & 0x1F) << 17) | slot_masked | ((gen << 5) & 0xFFC0_0000))
    }

    pub fn entity_pool_id_of(addr: usize) -> Option<u32> {
        if addr == 0 {
            return None;
        }
        // SAFETY: `addr` is a live entity pointer from `viper::Game`.
        unsafe { compute_entity_pool_id(addr as *const u8) }
    }

    unsafe fn engine_index(engine: *const u8) -> Option<(usize, u8)> {
        let comp18 = PLAYER_COMP18.load(Acquire);
        if comp18 == 0 || engine.is_null() {
            return None;
        }
        let count = (comp18 as *const u8).add(0xEC).cast::<i32>().read_unaligned();
        if count <= 0 || count > 16 {
            return None;
        }
        let arr = (comp18 as *const u8).add(0xF0).cast::<usize>().read_unaligned();
        if arr < 0x10000 || (engine as usize) < arr {
            return None;
        }
        let diff = (engine as usize) - arr;
        if diff % ENGINE_STRIDE != 0 {
            return None;
        }
        let idx = diff / ENGINE_STRIDE;
        if idx < count as usize {
            Some((idx, count as u8))
        } else {
            None
        }
    }

    pub fn engine_hud_telemetry() -> ([(u8, u8); 4], u8) {
        let mut out = [(0u8, 0u8); 4];
        let c18 = PLAYER_COMP18.load(Acquire);
        if c18 < 0x10000 {
            let n = NUM_ENGINES.load(Relaxed).min(4);
            return (out, n);
        }
        let master_off = ENGINE_MASTER_OFF.load(Relaxed);
        let off_mask = ENG_OFF_MASK.load(Relaxed);
        let wet = AB_WET_ACTIVE.load(Relaxed);
        let rev = REV_THRUST_ON.load(Relaxed);
        unsafe {
            let count = (c18 as *const u8).add(0xEC).cast::<i32>().read_unaligned().clamp(0, 4) as usize;
            let arr = (c18 as *const u8).add(0xF0).cast::<usize>().read_unaligned();
            if arr < 0x10000 {
                return (out, count as u8);
            }
            for i in 0..count {
                let e = (arr as *const u8).add(i * ENGINE_STRIDE);
                let omega = e.add(0x34).cast::<f32>().read_unaligned();
                let max_omega = e.add(0x70).cast::<f32>().read_unaligned();
                let shut = e.add(0x10C).read() != 0;
                let rev_b = e.add(0x10D).read() != 0;
                let is_off = master_off || shut || (off_mask & (1u8 << i)) != 0;
                let pct = if is_off || !omega.is_finite() || !max_omega.is_finite() || max_omega <= 0.01 {
                    0u8
                } else {
                    ((omega / max_omega).clamp(0.0, 1.5) * 100.0 + 0.5) as u8
                };
                let state = if is_off {
                    0u8
                } else if rev || rev_b {
                    3u8
                } else if wet {
                    2u8
                } else {
                    1u8
                };
                out[i] = (pct, state);
            }
            (out, count as u8)
        }
    }

    /// Computes multi-engine left-minus-right thrust differential (`-1..=1`) from active engines
    /// (individual shutoffs + split throttle) to induce authentic asymmetric yaw torque.
    fn asymmetric_yaw_bias(base_thr: f32) -> f32 {
        let n = NUM_ENGINES.load(Relaxed);
        if n < 2 || ENGINE_MASTER_OFF.load(Relaxed) || REV_THRUST_ON.load(Relaxed) || TAXI_REV_ON.load(Relaxed) {
            return 0.0;
        }
        let off_mask = ENG_OFF_MASK.load(Relaxed);
        let split = SPLIT_THROTTLE.load(Relaxed);
        let tl_bits = THR_LEFT.load(Relaxed);
        let tr_bits = THR_RIGHT.load(Relaxed);
        let thr_l = (tl_bits != NONE_F32).then(|| f32::from_bits(tl_bits));
        let thr_r = (tr_bits != NONE_F32).then(|| f32::from_bits(tr_bits));
        let mut l_sum = 0.0f32;
        let mut r_sum = 0.0f32;
        let mut l_cnt = 0.0f32;
        let mut r_cnt = 0.0f32;
        let eff_base = base_thr.abs().max(0.35).clamp(0.0, 1.0);
        for i in 0..(n.min(8) as usize) {
            let right = is_engine_right(i, n);
            let is_off = (off_mask & (1u8 << i)) != 0;
            let pwr = if is_off {
                0.0
            } else if split {
                let sv = if right { thr_r } else { thr_l };
                sv.unwrap_or(eff_base).clamp(0.0, 1.0)
            } else {
                eff_base
            };
            if right {
                r_sum += pwr;
                r_cnt += 1.0;
            } else {
                l_sum += pwr;
                l_cnt += 1.0;
            }
        }
        if l_cnt <= 0.0 || r_cnt <= 0.0 {
            return 0.0;
        }
        let diff = (l_sum / l_cnt) - (r_sum / r_cnt); // + = left stronger -> yaws right
        if diff.abs() < 0.08 {
            0.0
        } else {
            (diff * 0.55).clamp(-0.65, 0.65)
        }
    }

    pub fn probe_plane(veh_addr: usize) -> (bool, u8) {
        if veh_addr == 0 {
            return (false, 0);
        }
        unsafe {
            let veh = veh_addr as *const u8;
            let is_jet = detect_jet(veh);
            let comp_id = veh_comp_id(veh);
            let comp18 = get_comp(COMP18_GET_RVA, comp_id);
            let mut num_eng = 0u8;
            if !comp18.is_null() {
                PLAYER_COMP18.store(comp18 as usize, Release);
                let c = comp18.add(0xEC).cast::<i32>().read_unaligned();
                if c > 0 && c <= 16 {
                    num_eng = c as u8;
                }
            }
            (is_jet, num_eng)
        }
    }

    pub fn probe_heli(veh_addr: usize) -> u8 {
        if veh_addr == 0 {
            return 0;
        }
        unsafe {
            let comp_id = veh_comp_id(veh_addr as *const u8);
            let comp18 = get_comp(COMP18_GET_RVA, comp_id);
            if !comp18.is_null() {
                PLAYER_COMP18.store(comp18 as usize, Release);
                let c = comp18.add(0xEC).cast::<i32>().read_unaligned();
                if c > 0 && c <= 16 {
                    return c as u8;
                }
            }
            0
        }
    }

    /// Restores `Comp20 + 0x2A8` (`aero + 0x288`) and `Comp19 + 0x10` bit `0x04` if G-Limiter
    /// Override was active on the player's plane.
    pub fn restore_glim_if_needed() {
        if !GLIM_APPLIED.swap(false, AcqRel) {
            return;
        }
        let aero = PLAYER_COMP20.load(Acquire);
        let pveh = PLAYER_VEH.load(Acquire);
        unsafe {
            if aero >= 0x10000 {
                (aero as *mut u8).add(0x288).write(GLIM_SAVED_FBW.load(Relaxed));
            }
            if pveh >= 0x10000 {
                let comp_id = veh_comp_id(pveh as *const u8);
                let c19 = get_comp(COMP19_GET_RVA, comp_id);
                if !c19.is_null() {
                    let cur = c19.add(0x10).cast::<u32>().read_unaligned();
                    let restored = if GLIM_SAVED_C19_BIT.load(Relaxed) { cur | 0x04 } else { cur & !0x04 };
                    c19.add(0x10).cast::<u32>().write_unaligned(restored);
                }
            }
        }
    }

    /// Shears a wing or control surface cleanly via `Vehicle_DetachBoneFragment` (`0x0528_A840`)
    /// + `Plane_OnControlSurfaceDetached` (`0x020F_D9A0`).
    pub fn detach_overg_surface(veh_addr: usize) -> Option<&'static str> {
        let b = base();
        if b == 0 || veh_addr == 0 {
            return None;
        }
        const CANDIDATES: [(&str, u32, i32); 6] = [
            ("left wing", 0x15C4_CA9B, 2),      // wing_l
            ("right wing", 0x3241_8394, 2),     // wing_r
            ("left aileron", 0x5D3A_982F, 2),   // aileron_l
            ("right aileron", 0xCBF1_F588, 2),  // aileron_r
            ("left elevator", 0x72D1_E9FB, 1),  // elevator_l
            ("tail section", 0x7CBE_434C, 0),   // tail
        ];
        unsafe {
            let veh = veh_addr as *mut u8;
            let skel = core::mem::transmute::<usize, GetSkelFn>(b + GET_SKELETON_RVA)(veh);
            if skel.is_null() {
                return None;
            }
            let lookup = core::mem::transmute::<usize, BoneLookupFn>(b + BONE_HASH_LOOKUP_RVA);
            let detach = core::mem::transmute::<usize, DetachBoneFn>(b + DETACH_BONE_FRAG_RVA);
            let on_det = core::mem::transmute::<usize, OnSurfDetachedFn>(b + ON_SURFACE_DETACHED_RVA);
            for (name, hash, group) in CANDIDATES {
                let mut bone_idx: i32 = -1;
                if lookup(skel, hash, &mut bone_idx) != 0 && bone_idx >= 0 {
                    detach(veh, bone_idx, group, 100.0, 1, 0, 1);
                    on_det(veh, group as u32, 1.0);
                    return Some(name);
                }
            }
        }
        None
    }

    pub fn trigger_condensation_audio(veh_addr: usize, speed_evo: f32, angle_evo: f32) {
        let b = base();
        if b == 0 || veh_addr == 0 {
            return;
        }
        unsafe {
            core::mem::transmute::<usize, CondAudioFn>(b + COND_AUDIO_RVA)(
                veh_addr as *const u8,
                speed_evo,
                angle_evo,
            );
        }
    }

    // --- Direct 3D crSkeleton Bone Pitch Rotation for Flaps & Airbrakes -------------------------
    #[inline]
    fn quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
        [
            a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
            a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
            a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
            a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
        ]
    }

    /// Resolves `bone_idx -> slot` in GTA VI's `crSkeleton` (`PoseAndUpdateFused` at `0x04DA_5964`:
    /// `bone_to_slot[bone_idx]` is at `buf + (2 * active + 1) * 0x30 + bone_idx * 2`, NO `+ total * 2`!).
    unsafe fn skel_bone_slot(skel: *const u8, bone_idx: i32) -> Option<(usize, usize, usize)> {
        if skel.is_null() || bone_idx < 0 {
            return None;
        }
        let buf = skel.cast::<usize>().read_unaligned();
        let total = skel.add(0x1D4).cast::<u32>().read_unaligned() as usize;
        let active = skel.add(0x1D8).cast::<u32>().read_unaligned() as usize;
        let bi = bone_idx as usize;
        if buf < 0x10000 || active == 0 || total == 0 || active > 2048 || total > 2048 || bi >= total {
            return None;
        }
        let map_off = (2 * active + 1) * 0x30 + bi * 2;
        let slot = (buf as *const u8).add(map_off).cast::<i16>().read_unaligned();
        if slot < 0 || (slot as usize) >= active {
            return None;
        }
        Some((buf, active, slot as usize))
    }

    /// Rotates a single `crSkeleton` bone's `local[slot]` and `object[slot]` `TransformV` around
    /// its local X hinge axis by `angle_rad`. Called from `skel_veh` / `skel_sync` RIGHT AFTER
    /// `crSkeleton::PoseAndUpdateFused` so GTA VI never overwrites the deflected 3D geometry!
    unsafe fn rotate_skel_bone_x(skel: *const u8, bone_idx: i32, angle_rad: f32) -> bool {
        if !angle_rad.is_finite() || angle_rad.abs() < 1e-4 {
            return false;
        }
        let Some((buf, active, s)) = skel_bone_slot(skel, bone_idx) else {
            return false;
        };
        let half = angle_rad * 0.5;
        let q_delta = [fast_sin(half), 0.0, 0.0, fast_cos(half)];

        for ptr_off in [s * 0x30, (active + 1 + s) * 0x30] {
            let rot_ptr = (buf as *mut u8).add(ptr_off).cast::<f32>();
            let cur = [
                rot_ptr.read_unaligned(),
                rot_ptr.add(1).read_unaligned(),
                rot_ptr.add(2).read_unaligned(),
                rot_ptr.add(3).read_unaligned(),
            ];
            if cur[0].is_finite() && cur[1].is_finite() && cur[2].is_finite() && cur[3].is_finite() {
                let next = quat_mul(cur, q_delta);
                rot_ptr.write_unaligned(next[0]);
                rot_ptr.add(1).write_unaligned(next[1]);
                rot_ptr.add(2).write_unaligned(next[2]);
                rot_ptr.add(3).write_unaligned(next[3]);
            }
        }
        true
    }

    /// Caches the player plane's live `crSkeleton*` and resolved bone indices (`airbrake_l/r`,
    /// `spoiler`, `flap_l/r`, `flaps_l/r`, `aileron_l/r`) so Hook #15 (`crSkeleton::PoseAndUpdateFused`)
    /// can rotate the 3D geometry on every rendered frame with zero overhead.
    pub fn refresh_plane_surface_bones(veh_addr: usize) {
        let b = base();
        if b == 0 || veh_addr < 0x10000 {
            return;
        }
        const AIRBRAKE_HASHES: [u32; 3] = [
            0x85BD_3B59, // airbrake_l
            0xCCBD_C959, // airbrake_r
            0x8CB8_1681, // spoiler
        ];
        const FLAP_HASHES: [u32; 4] = [
            0xEE6E_598F, // flap_l
            0x79E1_F074, // flap_r
            0x8E93_D3F2, // flaps_l
            0x8E36_D33C, // flaps_r
        ];
        const AILERON_HASHES: [u32; 2] = [
            0x5D3A_982F, // aileron_l
            0xCBF1_F588, // aileron_r
        ];
        unsafe {
            let veh = veh_addr as *mut u8;
            let skel = core::mem::transmute::<usize, GetSkelFn>(b + GET_SKELETON_RVA)(veh);
            if skel.is_null() {
                return;
            }
            let prev_skel = PLAYER_PLANE_SKEL.swap(skel as usize, AcqRel);
            if prev_skel == skel as usize && BONE_DUMP_DONE.load(Relaxed) {
                return;
            }
            let lookup = core::mem::transmute::<usize, BoneLookupFn>(b + BONE_HASH_LOOKUP_RVA);
            let mut ab_bones = [-1i32; 3];
            let mut ab_found = 0u8;
            for (i, &h) in AIRBRAKE_HASHES.iter().enumerate() {
                let mut idx = -1i32;
                if lookup(skel, h, &mut idx) != 0 && idx >= 0 {
                    ab_bones[i] = idx;
                    ab_found += 1;
                }
                CACHED_AB_BONES[i].store(ab_bones[i], Relaxed);
            }
            CACHED_AB_COUNT.store(ab_found, Release);

            let mut fl_bones = [-1i32; 4];
            let mut fl_found = 0u8;
            for (i, &h) in FLAP_HASHES.iter().enumerate() {
                let mut idx = -1i32;
                if lookup(skel, h, &mut idx) != 0 && idx >= 0 {
                    fl_bones[i] = idx;
                    fl_found += 1;
                }
                CACHED_FLAP_BONES[i].store(fl_bones[i], Relaxed);
            }
            CACHED_FLAP_COUNT.store(fl_found, Release);

            let mut ail_bones = [-1i32; 2];
            for (i, &h) in AILERON_HASHES.iter().enumerate() {
                let mut idx = -1i32;
                if lookup(skel, h, &mut idx) != 0 && idx >= 0 {
                    ail_bones[i] = idx;
                }
                CACHED_AIL_BONES[i].store(ail_bones[i], Relaxed);
            }

            if !BONE_DUMP_DONE.swap(true, AcqRel) {
                viper::log!(
                    "aircraft-tools: 3D surface bones (skel={:#x}): airbrake={:?} flap={:?} aileron={:?}",
                    skel as usize,
                    ab_bones,
                    fl_bones,
                    ail_bones
                );
            }
        }
    }

    // --- Hook 15 & 16: Uncontested post-pose skeleton hooks (0x0032_9710 & 0x04DA_5670) --------
    unsafe fn apply_plane_skel_deflections(skel: *mut u8, source: &str) {
        let pskel = PLAYER_PLANE_SKEL.load(Acquire);
        if pskel == 0 || skel as usize != pskel {
            return;
        }
        if !SKEL_APPLY_LOGGED.swap(true, AcqRel) {
            let slot_of = |b: &AtomicI32| {
                let idx = b.load(Relaxed);
                skel_bone_slot(skel, idx).map(|(_, _, s)| s as i32).unwrap_or(-1)
            };
            viper::log!(
                "aircraft-tools: 3D surface pose hook active via {source} (skel={:#x}, ab_slots=[{},{}], ail_slots=[{},{}])",
                pskel,
                slot_of(&CACHED_AB_BONES[0]),
                slot_of(&CACHED_AB_BONES[1]),
                slot_of(&CACHED_AIL_BONES[0]),
                slot_of(&CACHED_AIL_BONES[1]),
            );
        }
        let brk = effective_airbrake();
        let flp = effective_flaps();
        if brk <= 0.02 && flp <= 0.02 {
            return;
        }
        if brk > 0.02 {
            let ab_cnt = CACHED_AB_COUNT.load(Acquire);
            if ab_cnt > 0 {
                let brk_rad = -(brk.clamp(0.0, 1.0) * 0.92); // ~-53 deg up
                for b in &CACHED_AB_BONES {
                    let idx = b.load(Relaxed);
                    if idx >= 0 && rotate_skel_bone_x(skel, idx, brk_rad) {
                        SURF_VIS_APPLIED.fetch_add(1, Relaxed);
                    }
                }
            } else {
                let sp_rad = -(brk.clamp(0.0, 1.0) * 0.52);
                for b in &CACHED_AIL_BONES {
                    let idx = b.load(Relaxed);
                    if idx >= 0 && rotate_skel_bone_x(skel, idx, sp_rad) {
                        SURF_VIS_APPLIED.fetch_add(1, Relaxed);
                    }
                }
            }
        }
        if flp > 0.02 {
            let fl_cnt = CACHED_FLAP_COUNT.load(Acquire);
            if fl_cnt > 0 {
                let flp_rad = flp.clamp(0.0, 1.0) * 0.65; // ~+37 deg droop down
                for b in &CACHED_FLAP_BONES {
                    let idx = b.load(Relaxed);
                    if idx >= 0 && rotate_skel_bone_x(skel, idx, flp_rad) {
                        SURF_VIS_APPLIED.fetch_add(1, Relaxed);
                    }
                }
            } else {
                // Lazer / fighters without separate flap bones: symmetric flaperon droop on aileron_l/r!
                let flaperon_rad = flp.clamp(0.0, 1.0) * 0.58; // ~+33 deg droop down
                for b in &CACHED_AIL_BONES {
                    let idx = b.load(Relaxed);
                    if idx >= 0 && rotate_skel_bone_x(skel, idx, flaperon_rad) {
                        SURF_VIS_APPLIED.fetch_add(1, Relaxed);
                    }
                }
            }
        }
    }

    unsafe extern "system" fn skel_veh_hook(ctx: *mut u8) {
        let t = TRAMP_SKEL_VEH.load(Acquire);
        core::mem::transmute::<usize, SkelVehFn>(t)(ctx);
        if !ctx.is_null() {
            let skel = ctx.cast::<*mut u8>().read_unaligned();
            if !skel.is_null() {
                apply_plane_skel_deflections(skel, "skel_veh");
            }
        }
    }

    unsafe extern "system" fn skel_sync_hook(ctx: *mut u8, skel: *mut u8, flag: *mut u8) {
        let t = TRAMP_SKEL_SYNC.load(Acquire);
        core::mem::transmute::<usize, SkelSyncFn>(t)(ctx, skel, flag);
        if !skel.is_null() {
            apply_plane_skel_deflections(skel, "skel_sync");
        }
    }

    unsafe extern "system" fn skel_main_hook(job: *mut u8) -> u8 {
        let t = TRAMP_SKEL_MAIN.load(Acquire);
        let ret = core::mem::transmute::<usize, SkelMainFn>(t)(job);
        let pskel = PLAYER_PLANE_SKEL.load(Acquire);
        if pskel >= 0x10000 {
            apply_plane_skel_deflections(pskel as *mut u8, "skel_main");
        }
        ret
    }

    // --- Hook 19: Render camera frame -> viewport projection builder (0x04A2_47E0) --------------
    // Locks out aircraft weapon-aim FOV zoom-in (`cam_frame + 0x50`) right before GPU upload!
    unsafe extern "system" fn cam_proj_hook(cam_frame: *mut u8, arg2: *mut u8, viewport: *mut u8) {
        if !cam_frame.is_null() && PLAYER_VEH.load(Relaxed) != 0 && CFG_NO_WPN_ZOOM.load(Relaxed) {
            let fov_ptr = cam_frame.add(0x50).cast::<f32>();
            let cur_fov = fov_ptr.read_unaligned();
            if cur_fov.is_finite() && (20.0..=110.0).contains(&cur_fov) {
                let base_bits = BASE_CAM_FOV_BITS.load(Relaxed);
                if base_bits == NONE_F32 {
                    BASE_CAM_FOV_BITS.store(cur_fov.to_bits(), Relaxed);
                } else {
                    let base_fov = f32::from_bits(base_bits);
                    if cur_fov > base_fov + 0.25 {
                        BASE_CAM_FOV_BITS.store(cur_fov.to_bits(), Relaxed);
                    } else if cur_fov < base_fov - 1.5 {
                        fov_ptr.write_unaligned(base_fov);
                    }
                }
            }
        }
        let t = TRAMP_CAM_PROJ.load(Acquire);
        core::mem::transmute::<usize, CamProjFn>(t)(cam_frame, arg2, viewport);
    }

    pub fn apply_3d_surface_bones(veh_addr: usize, brk: f32, flp: f32) {
        let b = base();
        if b == 0 || veh_addr < 0x10000 {
            return;
        }
        refresh_plane_surface_bones(veh_addr);
        unsafe {
            let veh = veh_addr as *mut u8;
            let set_angle = core::mem::transmute::<usize, SetBoneAngleFn>(b + SET_BONE_ANGLE_RVA);
            if brk > 0.02 {
                for slot in &CACHED_AB_BONES {
                    let idx = slot.load(Relaxed);
                    if idx >= 0 {
                        set_angle(veh, idx, brk.clamp(0.0, 1.0), 1);
                    }
                }
            }
            if flp > 0.02 {
                for slot in &CACHED_FLAP_BONES {
                    let idx = slot.load(Relaxed);
                    if idx >= 0 {
                        set_angle(veh, idx, flp.clamp(0.0, 1.0), 1);
                    }
                }
            }
        }
    }

    /// Reads live turbulence magnitude `0..1` from `CAeroSolver` (`aero + 0x150` Vec4 = `Comp20 + 0x170`,
    /// `aero + 0x180` scalar = `Comp20 + 0x1A0`).
    unsafe fn sample_turbulence(aero: *const u8) -> f32 {
        let tx = aero.add(0x150).cast::<f32>().read_unaligned();
        let ty = aero.add(0x154).cast::<f32>().read_unaligned();
        let tz = aero.add(0x158).cast::<f32>().read_unaligned();
        let scalar = aero.add(0x180).cast::<f32>().read_unaligned();
        let vmag = if tx.is_finite() && ty.is_finite() && tz.is_finite() {
            let sq = tx * tx + ty * ty + tz * tz;
            if sq > 1e-6 {
                let mut r = sq;
                let mut i = 0;
                while i < 6 {
                    r = 0.5 * (r + sq / r);
                    i += 1;
                }
                r
            } else {
                0.0
            }
        } else {
            0.0
        };
        let s = if scalar.is_finite() { scalar.clamp(0.0, 1.0) } else { 0.0 };
        // Normalize typical turbulence vector magnitude (~0..15 m/s^2) blended with scalar 0..1.
        (vmag / 12.0).clamp(0.0, 1.0).max(s)
    }

    // --- Hook 1: Plane_AeroPhysicsSolver (0x002C_8C70) ------------------------------------------

    unsafe extern "system" fn solver_hook(comp20: *mut u8, veh: *mut u8, flight_input: *mut u8, arg4: *mut u8) {
        let pveh = PLAYER_VEH.load(Acquire);
        let is_player = pveh != 0 && veh as usize == pveh && !comp20.is_null() && !flight_input.is_null();
        if is_player {
            SOLVER_HITS.fetch_add(1, Relaxed);
            PLAYER_COMP20.store(comp20 as usize, Release);

            if PLAYER_COMP18.load(Acquire) == 0 {
                let comp_id = veh_comp_id(veh);
                let c18 = get_comp(COMP18_GET_RVA, comp_id);
                if !c18.is_null() {
                    PLAYER_COMP18.store(c18 as usize, Release);
                    let n = c18.add(0xEC).cast::<i32>().read_unaligned();
                    if n > 0 && n <= 16 {
                        NUM_ENGINES.store(n as u8, Relaxed);
                    }
                }
            }

            // F-18 G-Limiter Override (Stick Paddle): clear aero+0x288 (Comp20+0x2A8) & Comp19+0x10 bit 0x04.
            let want_glim = GLIM_OVERRIDE.load(Relaxed);
            let comp_id = veh_comp_id(veh);
            let c19 = get_comp(COMP19_GET_RVA, comp_id);
            if want_glim {
                if !GLIM_APPLIED.swap(true, AcqRel) {
                    GLIM_SAVED_FBW.store(comp20.add(0x288).read(), Relaxed);
                    if !c19.is_null() {
                        let flags = c19.add(0x10).cast::<u32>().read_unaligned();
                        GLIM_SAVED_C19_BIT.store((flags & 0x04) != 0, Relaxed);
                    }
                }
                comp20.add(0x288).write(0);
                if !c19.is_null() {
                    let flags = c19.add(0x10).cast::<u32>().read_unaligned();
                    c19.add(0x10).cast::<u32>().write_unaligned(flags & !0x04);
                }
                // F-18 G-Limiter Override ACTIVE: uncap FBW and boost roll (+0x08), pitch (+0x0C),
                // and yaw (+0x10) authority by 1.60x for an unmistakable high-AoA maneuver surge.
                for off in [0x08usize, 0x0C, 0x10] {
                    let v = flight_input.add(off).cast::<f32>().read_unaligned();
                    if v.is_finite() && v.abs() > 0.02 {
                        flight_input
                            .add(off)
                            .cast::<f32>()
                            .write_unaligned((v * 1.60).clamp(-1.75, 1.75));
                    }
                }
            } else {
                if GLIM_APPLIED.swap(false, AcqRel) {
                    comp20.add(0x288).write(GLIM_SAVED_FBW.load(Relaxed));
                    if !c19.is_null() {
                        let flags = c19.add(0x10).cast::<u32>().read_unaligned();
                        let restored = if GLIM_SAVED_C19_BIT.load(Relaxed) { flags | 0x04 } else { flags & !0x04 };
                        c19.add(0x10).cast::<u32>().write_unaligned(restored);
                    }
                }
                // Normal FBW G-Limiter (7.5 G): smoothly attenuate pitch input above 5.5 G so
                // holding the F-18 paddle (`Stick 6`) unlocks an unmistakable burst of extra G/AoA!
                let cur_g = f32::from_bits(G_LOAD_BITS.load(Relaxed));
                let pscale = glim_pitch_scale(cur_g, false);
                if pscale < 0.99 {
                    let p = flight_input.add(0x0C).cast::<f32>().read_unaligned();
                    if p.is_finite() {
                        flight_input.add(0x0C).cast::<f32>().write_unaligned(p * pscale);
                    }
                }
            }

            // Record base pilot throttle & update Wet Afterburner active flag.
            // When HOTAS throttle is active, write the exact 0..1 lever directly into
            // `flight_input + 0x00` so GTA VI's ~50% airborne cruise floor & DualSense
            // noise never prevent pulling throttle smoothly all the way to 0% idle!
            let ht_bits = HOTAS_THROTTLE.load(Relaxed);
            let base_thr = if ht_bits != NONE_F32 {
                let ht = f32::from_bits(ht_bits).clamp(0.0, 1.0);
                flight_input.cast::<f32>().write_unaligned(ht);
                ht
            } else {
                flight_input.cast::<f32>().read_unaligned()
            };
            LAST_THROTTLE.store(base_thr.to_bits(), Relaxed);
            let is_jet = IS_JET.load(Relaxed);
            let ab_switch_cfg = CFG_AB_SWITCH.load(Relaxed);
            // When 2-Stage Afterburner Switch is ON (HOTAS button bound or menu enabled):
            // Wet AB requires AB_SWITCH_ON && throttle > 50%.
            // When 2-Stage Switch is OFF (e.g. DualSense / gamepad): full throttle (> 85%)
            // automatically engages supersonic Wet AB on jets!
            let wet = is_jet
                && !REV_THRUST_ON.load(Relaxed)
                && !TAXI_REV_ON.load(Relaxed)
                && !ENGINE_MASTER_OFF.load(Relaxed)
                && if ab_switch_cfg {
                    AB_SWITCH_ON.load(Relaxed) && base_thr > 0.50
                } else {
                    base_thr > 0.85
                };
            AB_WET_ACTIVE.store(wet, Relaxed);

            // Drive native Airbrake channel (`VehicleControl_SetAirbrake`) + FlightInput +0x1C,
            // and native Flaps channel (`FlightInput +0x14`). During Plane Taxi Reverse Gear,
            // release the ground brake channel (`+0x04`) so the plane can back up freely!
            let taxi_rev = TAXI_REV_ON.load(Relaxed);
            let brk = effective_airbrake();
            if taxi_rev && brk <= 0.02 {
                flight_input.add(0x04).cast::<f32>().write_unaligned(0.0);
            } else if brk > 0.02 {
                let comp12 = get_comp(COMP12_GET_RVA, comp_id);
                let b = base();
                if !comp12.is_null() && b != 0 {
                    core::mem::transmute::<usize, SetAirbrakeFn>(b + SET_AIRBRAKE_RVA)(comp12, brk, 0);
                    AIRBRAKE_CALLS.fetch_add(1, Relaxed);
                }
                let spd = f32::from_bits(SPEED_MS.load(Relaxed));
                // Only feed `+0x04` (brake/decel) above 25 m/s so airbrake never locks ground wheel brakes on takeoff.
                if spd > 25.0 {
                    let cur_ch = flight_input.add(0x04).cast::<f32>().read_unaligned();
                    if brk > cur_ch {
                        flight_input.add(0x04).cast::<f32>().write_unaligned(brk);
                    }
                }
                let cur_surf = flight_input.add(0x1C).cast::<f32>().read_unaligned();
                if brk > cur_surf {
                    flight_input.add(0x1C).cast::<f32>().write_unaligned(brk);
                }
            }
            let flp = effective_flaps();
            if flp > 0.02 {
                let cur_f = flight_input.add(0x14).cast::<f32>().read_unaligned();
                if flp > cur_f {
                    flight_input.add(0x14).cast::<f32>().write_unaligned(flp);
                }
            }

            // Multi-engine asymmetric thrust yaw pull (engine shutoff or split throttle L != R).
            let asym_yaw = asymmetric_yaw_bias(base_thr);
            if asym_yaw.abs() > 0.01 {
                let cur_yaw = flight_input.add(0x10).cast::<f32>().read_unaligned();
                if cur_yaw.is_finite() {
                    // Positive diff (left engine stronger) yaws nose right (-yaw in GTA flight_input +0x10).
                    flight_input
                        .add(0x10)
                        .cast::<f32>()
                        .write_unaligned((cur_yaw - asym_yaw).clamp(-1.0, 1.0));
                }
            }

            // Drive plane nosewheel ground-taxi steering (`Comp12` steering channel `0x74D5E091`)
            // directly from HOTAS Yaw whenever yaw is deflected while piloting a plane.
            let ty_bits = TAXI_YAW_BITS.load(Relaxed);
            if ty_bits != NONE_F32 {
                let steer = f32::from_bits(ty_bits);
                if steer.is_finite() && steer.abs() > 0.01 {
                    let comp12 = get_comp(COMP12_GET_RVA, comp_id);
                    let b = base();
                    if !comp12.is_null() && b != 0 {
                        core::mem::transmute::<usize, SetSteeringFn>(b + SET_STEERING_RVA)(comp12, steer);
                        TAXI_STEER_CALLS.fetch_add(1, Relaxed);
                    }
                }
            }
        }
        let t = TRAMP_SOLVER.load(Acquire);
        core::mem::transmute::<usize, SolverFn>(t)(comp20, veh, flight_input, arg4);

        if is_player {
            // Read live normal G-load n_z from aero + 0x5C (Comp20 + 0x7C) & turbulence.
            let g_val = comp20.add(0x5C).cast::<f32>().read_unaligned();
            if g_val.is_finite() {
                G_LOAD_BITS.store(g_val.to_bits(), Relaxed);
            }
            let turb = sample_turbulence(comp20);
            TURB_BITS.store(turb.to_bits(), Relaxed);

            // Apply 60/120 Hz native physics forces via GTA VI's `Plane_ApplyLinearForce` (`0x002C_9260`):
            //   1. High-altitude sea-level thrust & upright wing-lift restoration above 1,000m (climbs past 1,900m -> 10,000m+).
            //   2. Supersonic Wet Afterburner thrust + live `SetEntityMaxSpeed(model_info, [veh+0x38], 300)` uncap (breaks past Mach 1.3 -> Mach 1.6-1.85+).
            //   3. Dry MIL subsonic drag governor (keeps Dry MIL ~75 m/s when 2-Stage AB Switch is ON).
            let b = base();
            let comp_id = veh_comp_id(veh);
            let rev_or_off = ENGINE_MASTER_OFF.load(Relaxed) || REV_THRUST_ON.load(Relaxed) || TAXI_REV_ON.load(Relaxed);
            let num_eng = NUM_ENGINES.load(Relaxed);
            let off_mask = ENG_OFF_MASK.load(Relaxed);
            let active_eng = if num_eng == 0 {
                1usize
            } else {
                (0..num_eng.min(8)).filter(|&i| (off_mask & (1 << i)) == 0).count()
            };
            if b != 0 && !rev_or_off && active_eng > 0 {
                let comp13 = get_comp(COMP13_PHYS_GET_RVA, comp_id);
                if !comp13.is_null() {
                    // Uncap `phCollider::m_MaxSpeed` (`0x0275_1180`) every physics tick in Wet AB
                    // using `[veh + 0x38]` (verified from `SET_ENTITY_MAX_SPEED` at `0x03C2_63B3`!)
                    // so GTA VI's ~104 m/s (Mach 1.3) speed clamp never caps supersonic jets!
                    if AB_WET_ACTIVE.load(Relaxed) {
                        let model_info = veh.add(0x20).cast::<*const u8>().read_unaligned();
                        let phys_wrap = veh.add(0x38).cast::<*const u8>().read_unaligned();
                        if !model_info.is_null() && !phys_wrap.is_null() {
                            core::mem::transmute::<usize, SetEntityMaxSpeedFn>(b + SET_ENTITY_MAX_SPEED_RVA)(
                                model_info,
                                phys_wrap,
                                300.0,
                            );
                        }
                    }
                    let ph_inst = comp13.add(8).cast::<*const u8>().read_unaligned();
                    if !ph_inst.is_null() {
                        let mass = core::mem::transmute::<usize, GetMassFn>(b + GET_MASS_RVA)(ph_inst);
                        if mass.is_finite() && mass > 50.0 {
                            let mass = mass.clamp(500.0, 250_000.0);
                            let mut vel = [0.0f32; 4];
                            core::mem::transmute::<usize, GetVelFn>(b + GET_VEL_RVA)(comp13, &mut vel);
                            let spd2 = vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2];
                            let spd = fast_sqrt(spd2);
                            let fwd = [
                                veh.add(0x50).cast::<f32>().read_unaligned(),
                                veh.add(0x54).cast::<f32>().read_unaligned(),
                                veh.add(0x58).cast::<f32>().read_unaligned(),
                            ];
                            let up = [
                                veh.add(0x60).cast::<f32>().read_unaligned(),
                                veh.add(0x64).cast::<f32>().read_unaligned(),
                                veh.add(0x68).cast::<f32>().read_unaligned(),
                            ];
                            let mut fx = 0.0f32;
                            let mut fy = 0.0f32;
                            let mut fz = 0.0f32;

                            // 1. Optional ClimbBoost (2x/3x) above 1,000 m when Root Flight Ceiling bypass is ON.
                            //    Normal (1x) climb uses 100% native GTA VI aerodynamics thanks to `AIR_DENSITY_TOP_RVA`!
                            if ROOT_CEILING_PATCHED.load(Relaxed) {
                                let cmult = f32::from_bits(CLIMB_BOOST_MULT.load(Relaxed));
                                if cmult > 1.01 {
                                    let mut pos = [0.0f32; 4];
                                    core::mem::transmute::<usize, GetPosFn>(b + GET_POS_RVA)(veh.add(0x70), &mut pos);
                                    let base_thr = f32::from_bits(LAST_THROTTLE.load(Relaxed));
                                    let (fa, ua) = high_alt_force_accel(pos[2], spd, base_thr, fwd[2], up[2], cmult);
                                    if fa > 0.0 || ua > 0.0 {
                                        fx += (fwd[0] * fa + up[0] * ua) * mass;
                                        fy += (fwd[1] * fa + up[1] * ua) * mass;
                                        fz += (fwd[2] * fa + up[2] * ua) * mass;
                                    }
                                }
                            }

                            // 2. Wet AB supersonic thrust vs Dry MIL subsonic governor.
                            if AB_WET_ACTIVE.load(Relaxed) {
                                let a = wet_ab_accel_mps2(spd, CFG_AB_BOOST.load(Relaxed));
                                if a > 0.0 {
                                    fx += fwd[0] * a * mass;
                                    fy += fwd[1] * a * mass;
                                    fz += fwd[2] * a * mass;
                                }
                            } else if CFG_AB_SWITCH.load(Relaxed) && IS_JET.load(Relaxed) && spd > 5.0 {
                                let d = dry_mil_decel_mps2(spd, CFG_MACH_SPEED.load(Relaxed) as f32);
                                if d > 0.0 {
                                    let inv = 1.0 / spd;
                                    fx -= vel[0] * inv * d * mass;
                                    fy -= vel[1] * inv * d * mass;
                                    fz -= vel[2] * inv * d * mass;
                                }
                            }

                            if (fx * fx + fy * fy + fz * fz) > 1.0 && fx.is_finite() && fy.is_finite() && fz.is_finite() {
                                #[repr(C, align(16))]
                                struct AlignedForce([f32; 4]);
                                let force = AlignedForce([fx, fy, fz, 0.0]);
                                core::mem::transmute::<usize, ApplyLinearForceFn>(b + APPLY_LINEAR_FORCE_RVA)(
                                    &force.0,
                                    veh,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    // --- Hook 2: PlaneAero_ComputeAirfoils (0x002C_B1A0) ----------------------------------------

    unsafe extern "system" fn airfoils_hook(num_airfoils: i32, airfoils: *mut u8, flight_input: *const u8, state_f0: *const u8) {
        let t = TRAMP_AIRFOILS.load(Acquire);
        core::mem::transmute::<usize, AirfoilsFn>(t)(num_airfoils, airfoils, flight_input, state_f0);

        let comp20 = PLAYER_COMP20.load(Acquire);
        if comp20 == 0 || airfoils.is_null() || num_airfoils <= 0 || num_airfoils > 64 {
            return;
        }
        let p_airfoils = (comp20 as *const u8).add(0x1E8).cast::<usize>().read_unaligned();
        if p_airfoils != airfoils as usize {
            return;
        }
        let flp = effective_flaps();
        if flp <= 0.02 {
            return;
        }
        // Only augment native flap channels (`ch == 6`) here; NEVER write asymmetric offsets to
        // roll ailerons (`ch 3 | 4`), which would induce violent roll torque on takeoff!
        let delta = 0.35 * flp;
        for i in 0..(num_airfoils as usize) {
            let entry = airfoils.add(i * AIRFOIL_STRIDE);
            let def = entry.cast::<usize>().read_unaligned();
            if def < 0x10000 {
                continue;
            }
            let ch1 = (def as *const u8).add(0x70).cast::<u32>().read_unaligned();
            let ch2 = (def as *const u8).add(0x78).cast::<u32>().read_unaligned();
            if ch1 == 6 {
                let cur = entry.add(0x50).cast::<f32>().read_unaligned();
                entry.add(0x50).cast::<f32>().write_unaligned((cur + delta).clamp(-0.85, 0.85));
                FLAP_SURF_HITS.fetch_add(1, Relaxed);
            } else if ch2 == 6 {
                let cur = entry.add(0x54).cast::<f32>().read_unaligned();
                entry.add(0x54).cast::<f32>().write_unaligned((cur + delta).clamp(-0.85, 0.85));
                FLAP_SURF_HITS.fetch_add(1, Relaxed);
            }
        }
    }

    // --- Hook 13: PlaneAero_UpdateControlSurfaceDeflections (0x002C_A680) -----------------------
    // Drives real 3D visual control-surface bone deflections (`[wing + 0x30] + j*8 + 4` vis_rad)
    // for Airbrakes (native ch 7 + `airbrake_l/r` bones + symmetric wing spoilers) and Flaps
    // (native ch 6 + `flap_l/r` bones + symmetric visual wing flaperon droop on ch 3/4).
    // CRITICAL: NEVER touch `pair[0]` (aero_rad) on roll ailerons (ch 3/4) — only `pair[1]`
    // (visual radians) with true symmetric sign (`+1.0` both wings), so planes like Lazer fly
    // dead straight & level with zero roll spinout!

    unsafe fn drive_named_surface_bones(veh: *mut u8, brk: f32, flp: f32) {
        apply_3d_surface_bones(veh as usize, brk, flp);
    }

    unsafe extern "system" fn surf_deflect_hook(aero: *mut u8, ctx: *mut u8, flight_input: *mut u8) {
        let p20 = PLAYER_COMP20.load(Acquire);
        let pveh = PLAYER_VEH.load(Acquire);
        let is_player = p20 != 0 && aero as usize == p20 && pveh != 0 && !flight_input.is_null();
        let brk = if is_player { effective_airbrake() } else { 0.0 };
        let flp = if is_player { effective_flaps() } else { 0.0 };

        if is_player {
            SURF_DEFLECT_HITS.fetch_add(1, Relaxed);
            if brk > 0.02 {
                let cur = flight_input.add(0x1C).cast::<f32>().read_unaligned();
                if brk > cur {
                    flight_input.add(0x1C).cast::<f32>().write_unaligned(brk);
                }
            }
            if flp > 0.02 {
                let cur = flight_input.add(0x14).cast::<f32>().read_unaligned();
                if flp > cur {
                    flight_input.add(0x14).cast::<f32>().write_unaligned(flp);
                }
            }
        }

        let t = TRAMP_SURF_DEFLECT.load(Acquire);
        core::mem::transmute::<usize, SurfDeflectFn>(t)(aero, ctx, flight_input);

        if !is_player {
            return;
        }
        let num_wings = aero.add(0x1C4).cast::<i32>().read_unaligned();
        let wings_ptr = aero.add(0x1C8).cast::<usize>().read_unaligned();
        if num_wings <= 0 || num_wings > 32 || wings_ptr < 0x10000 {
            return;
        }

        // First scan: check whether this aircraft defines native ch 6 (flaps) or ch 7 (airbrake).
        let mut has_ch6 = false;
        let mut has_ch7 = false;
        let dump_now = !WING_DUMP_DONE.swap(true, AcqRel);
        let mut dump_str = if dump_now { String::new() } else { String::new() };
        for wi in 0..(num_wings as usize) {
            let w = (wings_ptr as *const u8).add(wi * 0x48);
            let wmeta = w.cast::<usize>().read_unaligned();
            let wdef = w.add(0x08).cast::<usize>().read_unaligned();
            if wdef < 0x10000 {
                continue;
            }
            let side = if wmeta >= 0x10000 { (wmeta as *const u8).add(0x20).read() } else { 0 };
            let scnt = (wdef as *const u8).add(0x88).cast::<u16>().read_unaligned().min(16) as usize;
            let sdefs = (wdef as *const u8).add(0x80).cast::<usize>().read_unaligned();
            if sdefs < 0x10000 {
                continue;
            }
            for si in 0..scnt {
                let sd = (sdefs as *const u8).add(si * 0x2C);
                let ch = sd.cast::<u32>().read_unaligned();
                if ch == 6 { has_ch6 = true; }
                if ch == 7 { has_ch7 = true; }
                if dump_now {
                    let adeg = sd.add(0x04).cast::<f32>().read_unaligned();
                    let vdeg = sd.add(0x08).cast::<f32>().read_unaligned();
                    let mm = sd.add(0x28).read();
                    dump_str.push_str(&format!("w{wi}s{si}(ch={ch},side={side:#x},mm={mm:#x},a={adeg:.0},v={vdeg:.0}) "));
                }
            }
        }
        if dump_now {
            viper::log!(
                "aircraft-tools: plane wings={} has_ch6={} has_ch7={}: {}",
                num_wings,
                has_ch6,
                has_ch7,
                dump_str
            );
        }

        let mut last_flap_rad = 0.0f32;
        let mut last_brk_rad = 0.0f32;
        let glim_on = GLIM_OVERRIDE.load(Relaxed);

        if flp > 0.02 || brk > 0.02 || glim_on {
            for wi in 0..(num_wings as usize) {
                let w = (wings_ptr as *mut u8).add(wi * 0x48);
                let wdef = w.add(0x08).cast::<usize>().read_unaligned();
                let pairs = w.add(0x30).cast::<usize>().read_unaligned();
                if wdef < 0x10000 || pairs < 0x10000 {
                    continue;
                }
                let scnt = (wdef as *const u8).add(0x88).cast::<u16>().read_unaligned().min(16) as usize;
                let sdefs = (wdef as *const u8).add(0x80).cast::<usize>().read_unaligned();
                if sdefs < 0x10000 {
                    continue;
                }
                for si in 0..scnt {
                    let sd = (sdefs as *const u8).add(si * 0x2C);
                    let ch = sd.cast::<u32>().read_unaligned();
                    let vis_deg = sd.add(0x08).cast::<f32>().read_unaligned();
                    let pair = (pairs as *mut f32).add(si * 2);
                    let cur_aero = pair.read_unaligned();
                    let cur_vis = pair.add(1).read_unaligned();
                    if !cur_aero.is_finite() || !cur_vis.is_finite() {
                        continue;
                    }
                    // When F-18 G-Limiter Override paddle is held, amplify primary flight-surface
                    // aerodynamic deflections (elevator ch=1, rudder ch=2, aileron ch=3/4) by 1.50x.
                    if glim_on && matches!(ch, 1 | 2 | 3 | 4) && cur_aero.abs() > 1e-4 {
                        pair.write_unaligned((cur_aero * 1.50).clamp(-1.35, 1.35));
                    }
                    let max_rad = if vis_deg.is_finite() && vis_deg.abs() > 5.0 {
                        (vis_deg.abs() * 0.017453292).clamp(0.25, 1.15)
                    } else {
                        0.65
                    };

                    if brk > 0.02 && ch == 7 {
                        let clamped = (brk * max_rad.max(0.70)).clamp(-1.15, 1.15);
                        pair.write_unaligned(clamped);
                        pair.add(1).write_unaligned(clamped);
                        last_brk_rad = clamped.abs().max(last_brk_rad);
                        SURF_VIS_APPLIED.fetch_add(1, Relaxed);
                    } else if flp > 0.02 && ch == 6 {
                        let clamped = (flp * max_rad).clamp(-1.05, 1.05);
                        pair.write_unaligned(clamped);
                        pair.add(1).write_unaligned(clamped);
                        last_flap_rad = clamped.abs().max(last_flap_rad);
                        SURF_VIS_APPLIED.fetch_add(1, Relaxed);
                    } else if (flp > 0.02 || brk > 0.02) && matches!(ch, 3 | 4) {
                        let vis_offset = flp * 0.55 - brk * 0.55;
                        if vis_offset.abs() > 0.01 {
                            let clamped = (cur_vis + vis_offset).clamp(-1.05, 1.05);
                            pair.add(1).write_unaligned(clamped);
                            if flp > 0.02 {
                                last_flap_rad = clamped.abs().max(last_flap_rad);
                            }
                            if brk > 0.02 {
                                last_brk_rad = clamped.abs().max(last_brk_rad);
                            }
                            SURF_VIS_APPLIED.fetch_add(1, Relaxed);
                        }
                    }
                }
            }
            if flp > 0.02 || brk > 0.02 {
                drive_named_surface_bones(pveh as *mut u8, brk, flp);
            }
        }
        SURF_LAST_FLAP_RAD.store(last_flap_rad.to_bits(), Relaxed);
        SURF_LAST_BRK_RAD.store(last_brk_rad.to_bits(), Relaxed);
    }

    // --- Hook 3: PlaneAero_EngineThrust (0x002C_AC40) -------------------------------------------

    unsafe extern "system" fn engine_thrust_hook(
        comp20: *mut u8,
        engine: *mut u8,
        state_110: *mut u8,
        wing: *mut u8,
        local_mat: *const u8,
        flight_input: *const u8,
        on_ground: u8,
    ) -> f32 {
        let t = TRAMP_ENG_THRUST.load(Acquire);
        let orig = core::mem::transmute::<usize, EngThrustFn>(t);

        let p20 = PLAYER_COMP20.load(Acquire);
        if p20 == 0 || comp20 as usize != p20 || engine.is_null() || flight_input.is_null() {
            return orig(comp20, engine, state_110, wing, local_mat, flight_input, on_ground);
        }
        THRUST_HITS.fetch_add(1, Relaxed);

        if ENGINE_MASTER_OFF.load(Relaxed) || REV_THRUST_ON.load(Relaxed) || TAXI_REV_ON.load(Relaxed) {
            return 0.0;
        }
        let Some((eng_idx, num_eng)) = engine_index(engine) else {
            return orig(comp20, engine, state_110, wing, local_mat, flight_input, on_ground);
        };

        if !local_mat.is_null() && eng_idx < 8 {
            let lx = local_mat.add(0x30).cast::<f32>().read_unaligned();
            if lx.is_finite() && lx.abs() > 0.15 {
                let bit = 1u8 << eng_idx;
                if lx > 0.0 {
                    ENGINE_SIDE_MASK.fetch_or(bit, Relaxed);
                } else {
                    ENGINE_SIDE_MASK.fetch_and(!bit, Relaxed);
                }
                ENGINE_SIDES_KNOWN.fetch_or(bit, Relaxed);
            }
        }

        let ht_bits = HOTAS_THROTTLE.load(Relaxed);
        let base_thr = if ht_bits != NONE_F32 {
            f32::from_bits(ht_bits).clamp(0.0, 1.0)
        } else {
            flight_input.cast::<f32>().read_unaligned()
        };
        let tl_bits = THR_LEFT.load(Relaxed);
        let tr_bits = THR_RIGHT.load(Relaxed);
        let thr_l = (tl_bits != NONE_F32).then(|| f32::from_bits(tl_bits));
        let thr_r = (tr_bits != NONE_F32).then(|| f32::from_bits(tr_bits));
        let right_side = is_engine_right(eng_idx, num_eng);

        let Some(new_thr) = compute_engine_throttle(
            base_thr,
            eng_idx,
            num_eng,
            right_side,
            ENG_OFF_MASK.load(Relaxed),
            SPLIT_THROTTLE.load(Relaxed),
            thr_l,
            thr_r,
            REV_THRUST_ON.load(Relaxed),
            CFG_AB_SWITCH.load(Relaxed),
            IS_JET.load(Relaxed),
            AB_SWITCH_ON.load(Relaxed),
            CFG_AB_BOOST.load(Relaxed),
        ) else {
            return 0.0;
        };

        #[repr(C, align(16))]
        struct FlightInputCopy([u8; 0x60]);
        let mut copy = FlightInputCopy([0u8; 0x60]);
        core::ptr::copy_nonoverlapping(flight_input, copy.0.as_mut_ptr(), 0x60);
        copy.0.as_mut_ptr().cast::<f32>().write_unaligned(new_thr);

        orig(comp20, engine, state_110, wing, local_mat, copy.0.as_ptr(), on_ground)
    }

    // --- Hook 4: Engine_Update (0x0533_4D40) ----------------------------------------------------

    unsafe extern "system" fn engine_update_hook(engine: *mut u8, veh: *const u8, mut throttle: f32, dt: f32, extra: f32) {
        let pveh = PLAYER_VEH.load(Acquire);
        let is_player = pveh != 0 && veh as usize == pveh && !engine.is_null();
        let mut engine_is_off = false;
        let mut restarting = false;
        let mut idx_for_post = 0usize;
        let mut hotas_thr_opt: Option<f32> = None;
        if is_player {
            ENGINE_HITS.fetch_add(1, Relaxed);
            if let Some((eng_idx, num_eng)) = engine_index(engine) {
                idx_for_post = eng_idx;
                let master_off = ENGINE_MASTER_OFF.load(Relaxed);
                let off_mask = ENG_OFF_MASK.load(Relaxed);
                let is_off = master_off || (eng_idx < 8 && (off_mask & (1u8 << eng_idx)) != 0);
                engine_is_off = is_off;
                engine.add(0x10C).write(if is_off { 1 } else { 0 });
                if is_off {
                    // Clear active engine flag (`+0x11C`) so the game does not keep idling it at 46 rad/s.
                    engine.add(0x11C).write(0);
                } else {
                    // Ensure active engine flag (`+0x11C`, checked in PlaneAero_EngineThrust) is enabled!
                    engine.add(0x11C).write(1);
                    if eng_idx < 8 {
                        ENG_SPIN_OMEGA[eng_idx].store(NONE_F32, Relaxed);
                    }
                    if eng_idx < 8 && (ENG_RESTART_MASK.load(Relaxed) & (1u8 << eng_idx)) != 0 {
                        restarting = true;
                    }
                }

                // Always sync reverse byte (`+0x10D`) both ON and OFF so it never latches on.
                let rev_on = REV_THRUST_ON.load(Relaxed) && !is_off;
                engine.add(0x10D).write(if rev_on { 1 } else { 0 });

                let ht_bits = HOTAS_THROTTLE.load(Relaxed);
                if ht_bits != NONE_F32 {
                    let ht = f32::from_bits(ht_bits).clamp(0.0, 1.0);
                    throttle = ht;
                    hotas_thr_opt = Some(ht);
                }
                let tl_bits = THR_LEFT.load(Relaxed);
                let tr_bits = THR_RIGHT.load(Relaxed);
                let thr_l = (tl_bits != NONE_F32).then(|| f32::from_bits(tl_bits));
                let thr_r = (tr_bits != NONE_F32).then(|| f32::from_bits(tr_bits));
                let right_side = is_engine_right(eng_idx, num_eng);
                if SPLIT_THROTTLE.load(Relaxed) && num_eng >= 2 {
                    if let Some(sv) = if right_side { thr_r } else { thr_l } {
                        hotas_thr_opt = Some(sv.clamp(0.0, 1.0));
                    }
                }

                throttle = compute_engine_throttle(
                    throttle,
                    eng_idx,
                    num_eng,
                    right_side,
                    off_mask,
                    SPLIT_THROTTLE.load(Relaxed),
                    thr_l,
                    thr_r,
                    rev_on,
                    CFG_AB_SWITCH.load(Relaxed),
                    IS_JET.load(Relaxed),
                    AB_SWITCH_ON.load(Relaxed),
                    CFG_AB_BOOST.load(Relaxed),
                )
                .unwrap_or(0.0);
                if restarting && throttle < 0.25 {
                    throttle = 0.25;
                }
            }
        }
        let t = TRAMP_ENG_UPDATE.load(Acquire);
        core::mem::transmute::<usize, EngUpdateFn>(t)(engine, veh, throttle, dt, extra);

        if is_player {
            let cur = engine.add(0x34).cast::<f32>().read_unaligned();
            let max_o = engine.add(0x70).cast::<f32>().read_unaligned();
            if engine_is_off {
                // Track and smoothly decay our own spin-down omega all the way to 0.0 so the
                // game's idle clamp (e.g. ~46 rad/s on jet2) never keeps a dead engine spinning!
                let prev_bits = if idx_for_post < 8 {
                    ENG_SPIN_OMEGA[idx_for_post].load(Relaxed)
                } else {
                    NONE_F32
                };
                let start = if prev_bits != NONE_F32 {
                    f32::from_bits(prev_bits)
                } else if cur.is_finite() {
                    cur.max(0.0)
                } else {
                    0.0
                };
                let next = if start > 0.5 {
                    let dec = start * (1.0 - (dt * 2.4).clamp(0.02, 0.25));
                    if dec < 0.5 { 0.0 } else { dec }
                } else {
                    0.0
                };
                if idx_for_post < 8 {
                    ENG_SPIN_OMEGA[idx_for_post].store(next.to_bits(), Relaxed);
                }
                engine.add(0x34).cast::<f32>().write_unaligned(next);
            } else if restarting && cur.is_finite() && max_o.is_finite() && max_o > 0.01 {
                // Smoothly spool engine back up to idle without requiring the pilot to pump throttle.
                let idle_goal = max_o * 0.28;
                if cur < idle_goal {
                    let next = cur + (idle_goal - cur) * (dt * 3.5).clamp(0.04, 1.0) + max_o * 0.04 * dt;
                    engine.add(0x34).cast::<f32>().write_unaligned(next.min(idle_goal));
                } else if idx_for_post < 8 {
                    ENG_RESTART_MASK.fetch_and(!(1u8 << idx_for_post), Relaxed);
                }
            } else if let Some(ht) = hotas_thr_opt {
                // Overcome GTA VI's ~50% airborne cruise floor when the pilot pulls the HOTAS
                // throttle lever below 50%: smoothly slew omega down to the true commanded RPM
                // (down to 4% idle spin at 0% lever so engine stays alive while throttle reads 0%).
                if ht < 0.52 && cur.is_finite() && max_o.is_finite() && max_o > 0.01 {
                    let goal = (ht.max(0.04)) * max_o;
                    if cur > goal {
                        let next = cur + (goal - cur) * (dt * 4.5).clamp(0.05, 0.45);
                        engine.add(0x34).cast::<f32>().write_unaligned(next.max(goal));
                    }
                }
            }
        }
    }

    // --- Hook 14: PropUnit_UpdateSpin (0x0505_6C20) ---------------------------------------------
    // Drives visual 3D turbine/propeller blade spin (`[unit + 0x0C]` omega, `[unit + 0x10]` angle,
    // `[unit + 0x4C8]` blur disc). When a specific engine is shut off on a multi-engine plane
    // (`jet2`, etc.), smoothly decays THAT unit's visual spin all the way to 0.0 and clears blur.

    unsafe extern "system" fn prop_spin_hook(
        unit: *mut u8,
        veh: *mut u8,
        mut omega: f32,
        dt: f32,
        flag: u8,
    ) {
        let mut forced_stop = false;
        let pveh = PLAYER_VEH.load(Acquire);
        let pheli = PLAYER_HELI.load(Acquire);
        let is_player = !unit.is_null()
            && !veh.is_null()
            && ((pveh != 0 && veh as usize == pveh) || (pheli != 0 && veh as usize == pheli));
        if is_player {
            PROP_SPIN_HITS.fetch_add(1, Relaxed);
            let master_off = ENGINE_MASTER_OFF.load(Relaxed);
            let off_mask = ENG_OFF_MASK.load(Relaxed);
            let comp_id = veh_comp_id(veh);
            let comp39 = get_comp(COMP39_GET_RVA, comp_id);
            let b = base();
            if !comp39.is_null() && b != 0 {
                let cnt = comp39.add(0x2C4).cast::<i32>().read_unaligned().clamp(0, 16) as usize;
                let arr = comp39.add(0x2C8).cast::<usize>().read_unaligned();
                if arr >= 0x10000 && (unit as usize) >= arr {
                    let diff = (unit as usize) - arr;
                    if diff % PROP_UNIT_STRIDE == 0 {
                        let unit_idx = diff / PROP_UNIT_STRIDE;
                        if unit_idx < cnt {
                            let c18 = PLAYER_COMP18.load(Acquire);
                            let eng_cnt = if c18 >= 0x10000 {
                                (c18 as *const u8).add(0xEC).cast::<i32>().read_unaligned().clamp(0, 8) as usize
                            } else {
                                0
                            };
                            let eng_arr = if c18 >= 0x10000 {
                                (c18 as *const u8).add(0xF0).cast::<usize>().read_unaligned()
                            } else {
                                0
                            };
                            // On multi-engine planes like `jet2` (2 units, 2 engines), GTA VI's
                            // `Comp39_GetEngine` falls back to `engines[0]` for ALL units!
                            // Pair `unit_idx` directly to `engines[unit_idx]` whenever counts match
                            // so each turbine/prop fan visually follows ITS OWN engine's RPM & shutoff!
                            let paired_eidx = if eng_cnt >= 2 && cnt == eng_cnt && unit_idx < eng_cnt {
                                Some(unit_idx)
                            } else {
                                let get_eng = core::mem::transmute::<usize, Comp39GetEngFn>(
                                    b + COMP39_GET_ENGINE_RVA,
                                );
                                engine_index(get_eng(comp39, unit_idx as i32)).map(|(i, _)| i)
                            };
                            let eng_is_off = master_off
                                || paired_eidx
                                    .map(|i| i < 8 && (off_mask & (1u8 << i)) != 0)
                                    .unwrap_or(false);
                            if eng_is_off {
                                let cur_vis = unit.add(0x0C).cast::<f32>().read_unaligned();
                                let prev = if cur_vis.is_finite() { cur_vis.abs() } else { 0.0 };
                                let next = if prev > 0.25 {
                                    let dec = prev * (1.0 - (dt * 2.4).clamp(0.02, 0.25));
                                    if dec < 0.25 { 0.0 } else { dec }
                                } else {
                                    0.0
                                };
                                omega = next;
                                forced_stop = next == 0.0;
                            } else if let Some(eidx) = paired_eidx {
                                // Drive running engine's visual fan from ITS OWN live omega/max_omega
                                // (fixes jet2 right fan stopping when Engine 1 is turned off!).
                                if eng_cnt >= 2 && cnt == eng_cnt && eng_arr >= 0x10000 && eidx < eng_cnt {
                                    let ep = (eng_arr as *const u8).add(eidx * ENGINE_STRIDE);
                                    let eo = ep.add(0x34).cast::<f32>().read_unaligned();
                                    let emax = ep.add(0x70).cast::<f32>().read_unaligned();
                                    if eo.is_finite() && emax.is_finite() && emax > 0.01 {
                                        let ratio = (eo / emax).clamp(0.0, 1.5);
                                        // Match GTA VI's native turbine visual omega (~90 rad/s at 100% RPM).
                                        omega = ratio * 95.0;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let t = TRAMP_PROP_SPIN.load(Acquire);
        core::mem::transmute::<usize, PropSpinFn>(t)(unit, veh, omega, dt, flag);
        if forced_stop {
            unit.add(0x0C).cast::<f32>().write_unaligned(0.0);
            unit.add(0x4C8).cast::<f32>().write_unaligned(0.0);
        }
    }

    // --- Hook 5: VehicleVfx_UpdateThrottleEngineFx (0x0339_2FD0) --------------------------------
    // Clean 2-stage afterburner flame on BOTH DualSense and HOTAS:
    // - Dry MIL (`!AB_WET_ACTIVE`): suppress afterburner plume (no AB flame below 85% on DualSense
    //   or when AB switch is OFF on HOTAS) and keep `[comp46 + 0x254]` bit `0x10` clear.
    // - Wet AB (`AB_WET_ACTIVE`): temporarily set bit `0x10` ONLY for the duration of `orig`, then
    //   restore immediately after so it NEVER latches!

    unsafe extern "system" fn ab_vfx_hook(veh: *const u8, vfx_cfg: *const u8) {
        let pveh = PLAYER_VEH.load(Acquire);
        let mut comp46_to_restore: (*mut u8, u8) = (core::ptr::null_mut(), 0);
        if pveh != 0 && veh as usize == pveh && IS_JET.load(Relaxed) {
            let wet = AB_WET_ACTIVE.load(Relaxed);
            let comp_id = veh_comp_id(veh);
            let comp46 = get_comp(COMP46_GET_RVA, comp_id);
            AB_VFX_HITS.fetch_add(1, Relaxed);
            if wet {
                if !comp46.is_null() {
                    let orig_b = comp46.add(0x254).read();
                    comp46_to_restore = (comp46, orig_b & !0x10);
                    comp46.add(0x254).write(orig_b | 0x10);
                }
                AB_VFX_FORCED.fetch_add(1, Relaxed);
            } else {
                if !comp46.is_null() {
                    let cur = comp46.add(0x254).read();
                    if (cur & 0x10) != 0 {
                        comp46.add(0x254).write(cur & !0x10);
                    }
                }
                AB_VFX_SUPPRESSED.fetch_add(1, Relaxed);
                return;
            }
        }
        let t = TRAMP_AB_VFX.load(Acquire);
        core::mem::transmute::<usize, VfxFn>(t)(veh, vfx_cfg);
        if !comp46_to_restore.0.is_null() {
            comp46_to_restore.0.add(0x254).write(comp46_to_restore.1);
        }
    }

    // --- Hook 6: PlaneVfx_UpdateCondensation (0x0339_3640) --------------------------------------
    // During the Mach 1 burst window (`now < MACH_VAPOR_UNTIL_MS`, 100% synced to `FIRE::ADD_EXPLOSION`),
    // invokes GTA VI's native `PlaneVfx_ApplyCondensationCmd` (`0x0339_3E60`, which sets BOTH `"speed"`
    // `0xF997622B` AND `"angle"` `0x0F3805B5` evolutions so the condensation alpha is visible!) with
    // the plane's guaranteed-loaded condensation PTFX hash (`LookupPlaneCondVfxInfo` `0x0405_AD30`),
    // `bone_idx = -1` (vehicle entity space), and explicit **identity 3x3 + fuselage-center `[x,y,z,1]`**
    // 4x4 matrices at 4 symmetric collar positions around the mid-fuselage!

    unsafe extern "system" fn cond_vfx_hook(veh: *const u8, vfx_cfg: *const u8) {
        let t = TRAMP_COND_VFX.load(Acquire);
        core::mem::transmute::<usize, VfxFn>(t)(veh, vfx_cfg);

        let pveh = PLAYER_VEH.load(Acquire);
        if pveh == 0 || veh as usize != pveh || vfx_cfg.is_null() || !CFG_MACH_CONE.load(Relaxed) {
            return;
        }
        let now = NOW_MS.load(Relaxed);
        if now >= MACH_VAPOR_UNTIL_MS.load(Acquire) {
            return;
        }
        let b = base();
        if b == 0 {
            return;
        }
        let cfg_id = vfx_cfg.add(0x0C).cast::<u32>().read_unaligned();
        let info = core::mem::transmute::<usize, LookupCondVfxInfoFn>(b + LOOKUP_COND_VFX_INFO_RVA)(cfg_id);
        if info.is_null() {
            return;
        }
        let ptfx_hash = info.cast::<u32>().read_unaligned();
        if ptfx_hash == 0 {
            return;
        }
        MACH_PTFX_HASH_SEEN.store(ptfx_hash, Relaxed);
        let Some(pool_id) = compute_entity_pool_id(veh) else {
            return;
        };
        let apply = core::mem::transmute::<usize, ApplyCondCmdFn>(b + APPLY_COND_CMD_RVA);
        // 6-emitter 360° fuselage-centered Prandtl-Glauert Mach shock cone (verified 0x80-byte cmd
        // layout from 0x0339_3A9E..0x0339_3B07 & 0x0339_3EF6):
        // The condensation PTFX asset emits ~1.5..2.5 m along its local `+X` axis (or `-X` when
        // `m_InvertX = 1`), which is why `x = 0.0` landed out on the left/right wings with a gap
        // over the fuselage!
        // Fix:
        //   1. Cross-shift horizontal pairs INWARD (`x = -1.6, invert=0` & `x = +1.6, invert=1`)
        //      so their baked lateral offset lands DEAD CENTER on the fuselage (`x = 0`)!
        //   2. Add a ±90°-rolled vertical pair (`local +X = ±Z`, at `x = 0, z = ∓1.1`) so the
        //      vapor collar wraps 360° over the dorsal spine AND ventral belly of the fuselage!
        // Tuple: (slot_id, right_axis, up_axis, local_pos, scale, invert_x)
        const CONE: [(u64, [f32; 3], [f32; 3], [f32; 3], f32, u8); 6] = [
            // Upper fuselage horizontal pair (cross-shifted inward so clouds overlap dead-center at x = 0)
            (0xD0, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [-1.60, -0.50,  0.25], 1.6, 0),
            (0xD1, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [ 1.60, -0.50,  0.25], 1.6, 1),
            // Lower fuselage horizontal pair (wraps underneath mid-fuselage)
            (0xD2, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [-1.40, -0.85, -0.25], 1.6, 0),
            (0xD3, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [ 1.40, -0.85, -0.25], 1.6, 1),
            // Vertical ±90°-rolled pair (local +X points +Z up / -Z down right along the fuselage centerline!)
            (0xD4, [0.0, 0.0,  1.0], [-1.0, 0.0, 0.0], [0.00, -0.55, -1.10], 1.5, 0),
            (0xD5, [0.0, 0.0, -1.0], [ 1.0, 0.0, 0.0], [0.00, -0.55,  1.10], 1.5, 0),
        ];
        #[repr(C, align(16))]
        struct CondCmd([u8; 0x80]);
        for (slot_id, right_ax, up_ax, offset, scale, invert_x) in CONE {
            let mut cmd = CondCmd([0u8; 0x80]);
            let p = cmd.0.as_mut_ptr();
            p.cast::<u32>().write_unaligned(pool_id);
            p.add(0x10).cast::<u64>().write_unaligned(slot_id);
            p.add(0x18).cast::<u32>().write_unaligned(ptfx_hash);
            p.add(0x20).cast::<*const u8>().write_unaligned(veh);
            p.add(0x28).cast::<i32>().write_unaligned(-1); // entity-space attachment
            // Orthonormal Mat34V (right, fwd=[0,1,0], up, pos) at +0x30..+0x70
            let m = p.add(0x30).cast::<f32>();
            m.add(0).write_unaligned(right_ax[0]);
            m.add(1).write_unaligned(right_ax[1]);
            m.add(2).write_unaligned(right_ax[2]);
            m.add(5).write_unaligned(1.0); // fwd = [0, 1, 0]
            m.add(8).write_unaligned(up_ax[0]);
            m.add(9).write_unaligned(up_ax[1]);
            m.add(10).write_unaligned(up_ax[2]);
            m.add(12).write_unaligned(offset[0]);
            m.add(13).write_unaligned(offset[1]);
            m.add(14).write_unaligned(offset[2]);
            m.add(15).write_unaligned(1.0);
            p.add(0x70).cast::<f32>().write_unaligned(1.0); // speed evo (0xF997622B)
            p.add(0x74).cast::<f32>().write_unaligned(1.0); // angle evo (0x0F3805B5)
            p.add(0x78).cast::<f32>().write_unaligned(scale); // scale
            p.add(0x7C).write(invert_x); // m_InvertX: 0 = +X, 1 = -X mirror
            apply(p);
            MACH_VFX_HITS.fetch_add(1, Relaxed);
        }
    }

    // --- Hook 7: CHeli_FlightPhysicsSolver (0x038E_6E40) & VTOL Hover Solver (0x038E_5D50) ------

    unsafe extern "system" fn heli_solver_hook(
        aero: *mut u8,
        veh: *mut u8,
        input: *mut u8,
        mut rotor_factor: f32,
        flag: u8,
        scale6: f32,
    ) {
        let pheli = PLAYER_HELI.load(Acquire);
        let is_player = pheli != 0 && veh as usize == pheli && !aero.is_null() && !input.is_null();
        if is_player {
            HELI_SOLVER_HITS.fetch_add(1, Relaxed);
            // Engine Master OFF / Cold Start cuts main rotor lift factor.
            if ENGINE_MASTER_OFF.load(Relaxed) {
                rotor_factor = 0.0;
            } else if HELI_GOV_OFF_LIVE.load(Relaxed) {
                // Manual Rotor RPM / Governor OFF scales main rotor thrust factor directly.
                let target = effective_heli_rpm();
                rotor_factor = (rotor_factor * target).clamp(0.0, 1.25);
            }
            // Tail-rotor failure (cut) vs tunable authority scale (`input + 0x2C`, verified at 0x38e730c).
            let cur_tail = input.add(0x2C).cast::<f32>().read_unaligned();
            if HELI_TAIL_CUT.load(Relaxed) {
                let coll = input.cast::<f32>().read_unaligned().abs().max(0.55);
                input.add(0x10).cast::<f32>().write_unaligned(0.95 * coll);
                if cur_tail.is_finite() {
                    input.add(0x2C).cast::<f32>().write_unaligned(cur_tail.max(1.0));
                }
            } else if cur_tail.is_finite() {
                let auth = (CFG_HELI_TAIL_AUTH.load(Relaxed) as f32) / 100.0;
                input.add(0x2C).cast::<f32>().write_unaligned((cur_tail * auth).clamp(0.0, 2.5));
            }
        }
        let t = TRAMP_HELI_SOLVER.load(Acquire);
        core::mem::transmute::<usize, HeliSolverFn>(t)(aero, veh, input, rotor_factor, flag, scale6);

        if is_player {
            let turb = sample_turbulence(aero);
            TURB_BITS.store(turb.to_bits(), Relaxed);
            let thrust_norm = aero.add(0x5C).cast::<f32>().read_unaligned();
            if thrust_norm.is_finite() {
                G_LOAD_BITS.store(thrust_norm.clamp(-8.0, 8.0).to_bits(), Relaxed);
            }
        }
    }

    unsafe extern "system" fn vtol_solver_hook(
        aero: *mut u8,
        veh: *mut u8,
        input: *mut u8,
        mut rotor_factor: f32,
        mut tail_scale: f32,
        max_thrust: f32,
    ) {
        let pveh = PLAYER_VEH.load(Acquire);
        let pheli = PLAYER_HELI.load(Acquire);
        let v = veh as usize;
        let is_player = v != 0 && (v == pveh || v == pheli) && !aero.is_null() && !input.is_null();
        if is_player {
            HELI_SOLVER_HITS.fetch_add(1, Relaxed);
            if ENGINE_MASTER_OFF.load(Relaxed) {
                rotor_factor = 0.0;
            } else if v == pheli && HELI_GOV_OFF_LIVE.load(Relaxed) {
                rotor_factor = (rotor_factor * effective_heli_rpm()).clamp(0.0, 1.25);
            }
            if v == pheli {
                if HELI_TAIL_CUT.load(Relaxed) {
                    let coll = input.cast::<f32>().read_unaligned().abs().max(0.55);
                    input.add(0x10).cast::<f32>().write_unaligned(0.95 * coll);
                    tail_scale = tail_scale.max(0.95);
                } else {
                    let auth = (CFG_HELI_TAIL_AUTH.load(Relaxed) as f32) / 100.0;
                    tail_scale = (tail_scale * auth).clamp(0.0, 2.5);
                }
            }
        }
        let t = TRAMP_VTOL_SOLVER.load(Acquire);
        core::mem::transmute::<usize, VtolSolverFn>(t)(aero, veh, input, rotor_factor, tail_scale, max_thrust);
    }

    // --- Hook 8: Heli_EngineUpdate (0x00A8_3150) ------------------------------------------------

    unsafe extern "system" fn heli_engine_hook(
        engine: *mut u8,
        veh: *mut u8,
        throttle: f32,
        dt: f32,
        extra: f32,
        flag: u8,
    ) {
        let pheli = PLAYER_HELI.load(Acquire);
        let is_player = pheli != 0 && veh as usize == pheli && !engine.is_null();
        let master_off = is_player && ENGINE_MASTER_OFF.load(Relaxed);
        let mut eff_throttle = throttle;
        if is_player {
            HELI_ENGINE_HITS.fetch_add(1, Relaxed);
            if master_off {
                eff_throttle = 0.0;
                engine.add(0x10C).write(1);
                engine.add(0x110).cast::<f32>().write_unaligned(0.0);
            } else if HELI_GOV_OFF_LIVE.load(Relaxed) {
                let target_frac = effective_heli_rpm();
                let max_omega = engine.add(0x70).cast::<f32>().read_unaligned();
                if max_omega.is_finite() && max_omega > 0.01 {
                    let target_omega = target_frac * max_omega;
                    engine.add(0x10C).write(1);
                    engine.add(0x110).cast::<f32>().write_unaligned(target_omega);
                }
            } else {
                engine.add(0x10C).write(0);
            }
        }
        let t = TRAMP_HELI_ENG.load(Acquire);
        core::mem::transmute::<usize, HeliEngFn>(t)(engine, veh, eff_throttle, dt, extra, flag);

        if is_player {
            if master_off {
                let cur = engine.add(0x34).cast::<f32>().read_unaligned();
                if cur.is_finite() && cur > 0.001 {
                    let next = (cur * (1.0 - (dt * 2.5).clamp(0.02, 1.0))).max(0.0);
                    engine.add(0x34).cast::<f32>().write_unaligned(if next < 0.01 { 0.0 } else { next });
                }
            } else if HELI_GOV_OFF_LIVE.load(Relaxed) {
                let target_frac = effective_heli_rpm();
                let max_omega = engine.add(0x70).cast::<f32>().read_unaligned();
                if max_omega.is_finite() && max_omega > 0.01 {
                    let cur = engine.add(0x34).cast::<f32>().read_unaligned();
                    let goal = target_frac * max_omega;
                    // Smoothly slew live rotor omega toward manual RPM target (allows both spool-down & spool-up).
                    let next = cur + (goal - cur) * (dt * 3.5).clamp(0.02, 1.0);
                    engine.add(0x34).cast::<f32>().write_unaligned(next.max(0.0));
                }
            }
        }
    }

    // --- Hook 9: CProjectileRocket_UpdateHoming (0x01A8_1CB0) -----------------------------------

    unsafe extern "system" fn homing_update_hook(comp18: *mut u8) {
        let p_veh_id = PLAYER_VEH_POOL_ID.load(Acquire);
        let p_ped_id = PLAYER_PED_POOL_ID.load(Acquire);
        if (p_veh_id != 0 || p_ped_id != 0) && !comp18.is_null() {
            HOMING_HITS.fetch_add(1, Relaxed);
            let raw_obj = comp18.add(8).cast::<usize>().read_unaligned();
            let missile_obj = (raw_obj & !0xF) as *const u8;
            if missile_obj as usize >= 0x10000 {
                let comp_id = missile_obj.add(0x9C).cast::<u32>().read_unaligned();
                let comp13 = get_comp(COMP13_OBJ_GET_RVA, comp_id);
                if !comp13.is_null() {
                    let target_id = comp13.add(0x160).cast::<u32>().read_unaligned();
                    let now = NOW_MS.load(Relaxed);
                    let (hits_player, action) = decide_countermeasure(
                        target_id,
                        p_veh_id,
                        p_ped_id,
                        now,
                        CHAFF_ACTIVE_UNTIL.load(Acquire),
                        FLARE_ACTIVE_UNTIL.load(Acquire),
                    );
                    if hits_player {
                        match action {
                            CountermeasureAction::None => {
                                // Only alert RWR if missile hasn't already been seduced (bit 0x02 clear).
                                if (comp18.add(0x70).read() & 0x02) == 0 {
                                    RWR_LAST_MS.store(now, Relaxed);
                                }
                            }
                            CountermeasureAction::BreakLockChaff => {
                                // Chaff: break radar lock completely -> missile goes ballistic & silences RWR.
                                let b = base();
                                if b != 0 {
                                    core::mem::transmute::<usize, SetHomingTargetFn>(b + SET_HOMING_TARGET_RVA)(
                                        comp13,
                                        core::ptr::null(),
                                    );
                                } else {
                                    comp13.add(0x160).cast::<u32>().write_unaligned(0x1FFFF);
                                }
                                comp18.add(0x50).cast::<f32>().write_unaligned(0.0); // zero homing fuel
                                CM_DEFEATED_CHAFF.fetch_add(1, Relaxed);
                            }
                            CountermeasureAction::SeduceFlare => {
                                // IR Flares: switch missile from live entity tracking (bit 0x01) to
                                // fixed Vec4 at comp18+0x10 tracking the falling flare, & silence RWR (bit 0x02).
                                let flags = comp18.add(0x70).read();
                                comp18.add(0x70).write((flags & !0x01) | 0x02);
                                let fx = f32::from_bits(FLARE_POS[0].load(Relaxed));
                                let fy = f32::from_bits(FLARE_POS[1].load(Relaxed));
                                let fz = f32::from_bits(FLARE_POS[2].load(Relaxed));
                                if fx.is_finite() && fy.is_finite() && fz.is_finite() && (fx != 0.0 || fy != 0.0 || fz != 0.0) {
                                    let dst = comp18.add(0x10).cast::<f32>();
                                    dst.write_unaligned(fx);
                                    dst.add(1).write_unaligned(fy);
                                    dst.add(2).write_unaligned(fz);
                                    dst.add(3).write_unaligned(1.0);
                                }
                                if (flags & 0x01) != 0 {
                                    CM_DEFEATED_FLARE.fetch_add(1, Relaxed);
                                }
                            }
                        }
                    }
                }
            }
        }
        let t = TRAMP_HOMING.load(Acquire);
        core::mem::transmute::<usize, HomingFn>(t)(comp18);
    }

    // --- Hook 10: Vehicle_NotifyIncomingHomingMissile (0x03D6_C800) -----------------------------

    unsafe extern "system" fn rwr_notify_hook(target_comp: *mut u8, dist: f32) {
        if PLAYER_VEH.load(Relaxed) != 0 || PLAYER_HELI.load(Relaxed) != 0 {
            RWR_HITS.fetch_add(1, Relaxed);
            RWR_LAST_MS.store(NOW_MS.load(Relaxed), Relaxed);
        }
        let t = TRAMP_RWR.load(Acquire);
        core::mem::transmute::<usize, RwrFn>(t)(target_comp, dist);
    }

    // --- Hook 11 & 12: Root Flight Ceiling Detours (0x0018_F670 & 0x00B8_4C90) ------------------
    // Intercepts both Aircraft_AirDensityCeiling and GetFlightCeilingZ for the player's aircraft,
    // bypassing the 700m player ceiling, the 2450m NPC/fallback ceiling, AND any zone ceiling
    // without touching shared .rdata constants.

    unsafe extern "system" fn air_density_ceil_hook(veh: *mut u8, z: f32) -> f32 {
        if ROOT_CEILING_PATCHED.load(Relaxed) && !veh.is_null() {
            let v = veh as usize;
            if v == PLAYER_VEH.load(Relaxed) || v == PLAYER_HELI.load(Relaxed) {
                CEILING_HOOK_HITS.fetch_add(1, Relaxed);
                // Vanilla `0x0018F670` returns `-1.0f` whenever `z < ceiling_z` (NOT `0.0f`).
                return -1.0;
            }
        }
        let t = TRAMP_AIR_DENSITY_CEIL.load(Acquire);
        core::mem::transmute::<usize, AirDensityCeilFn>(t)(veh, z)
    }

    unsafe extern "system" fn get_ceiling_z_hook(veh: *mut u8) -> f32 {
        if ROOT_CEILING_PATCHED.load(Relaxed) && !veh.is_null() {
            let v = veh as usize;
            if v == PLAYER_VEH.load(Relaxed) || v == PLAYER_HELI.load(Relaxed) {
                CEILING_HOOK_HITS.fetch_add(1, Relaxed);
                return REMOVED_CEILING_Z;
            }
        }
        let t = TRAMP_GET_CEILING_Z.load(Acquire);
        core::mem::transmute::<usize, GetCeilingZFn>(t)(veh)
    }

    unsafe extern "system" fn ceil_act_hook(
        veh: *mut u8,
        mode: u32,
        mut above: u8,
        mut z: f32,
        mut ceil: f32,
    ) {
        if ROOT_CEILING_PATCHED.load(Relaxed) && !veh.is_null() {
            let v = veh as usize;
            if v == PLAYER_VEH.load(Relaxed) || v == PLAYER_HELI.load(Relaxed) {
                above = 0;
                z = 0.0;
                ceil = 0.0;
            }
        }
        let t = TRAMP_CEIL_ACT.load(Acquire);
        core::mem::transmute::<usize, CeilActFn>(t)(veh, mode, above, z, ceil);
    }

    // --- Root Ceiling Toggle --------------------------------------------------------------------

    pub fn read_ceiling_z() -> Option<f32> {
        if ROOT_CEILING_PATCHED.load(Acquire) {
            Some(REMOVED_CEILING_Z)
        } else {
            let b = hooks::game_base();
            let size = hooks::game_size();
            if b == 0 || (CEILING_Z_RVA as usize) + 4 > size {
                return Some(VANILLA_CEILING_Z);
            }
            Some(unsafe { ((b + CEILING_Z_RVA as usize) as *const f32).read_unaligned() })
        }
    }

    pub fn set_root_ceiling(removed: bool) -> bool {
        let prev = ROOT_CEILING_PATCHED.swap(removed, AcqRel);
        let b = hooks::game_base();
        let size = hooks::game_size();
        let mut rho_patched = false;
        if b != 0 && (AIR_DENSITY_TOP_RVA as usize) + 4 <= size {
            let vanilla: [u8; 4] = 0.0f32.to_le_bytes();
            let full: [u8; 4] = 1.0f32.to_le_bytes();
            let (expected, replacement) = if removed { (&vanilla, &full) } else { (&full, &vanilla) };
            rho_patched = unsafe {
                hooks::patch_bytes(b, size, AIR_DENSITY_TOP_RVA, expected, replacement, true).is_ok()
            };
        }
        if prev != removed {
            viper::log!(
                "aircraft-tools: root flight ceiling bypass (700m/2450m/zones + 2000m rho={}) -> {:.0}m",
                if rho_patched { "1.0" } else { "unchanged" },
                if removed { REMOVED_CEILING_Z } else { VANILLA_CEILING_Z }
            );
        }
        true
    }

    // --- Install / Uninstall --------------------------------------------------------------------

    pub fn installed() -> bool {
        OURS.load(Acquire) != 0
    }

    pub fn ceil_hooks_installed() -> bool {
        let m = OURS.load(Acquire);
        (m & ((1 << 10) | (1 << 11))) == ((1 << 10) | (1 << 11))
    }

    pub fn install() -> String {
        if OURS.load(Acquire) != 0 {
            return String::from("flight systems hooks already active");
        }
        let b = hooks::game_base();
        let size = hooks::game_size();
        if b == 0 {
            return String::from("no game image");
        }
        GAME_BASE.store(b, Release);

        let mut results: Vec<&str> = Vec::new();
        let mut mask = 0u32;

        macro_rules! hook_one {
            ($bit:expr, $rva:expr, $pro:expr, $detour:expr, $tramp:expr, $name:expr) => {
                match unsafe { hooks::detour_prologue(b, size, $rva, &$pro, $detour as *const _, Some(&$tramp)) } {
                    Ok(Some(_)) => {
                        mask |= 1 << $bit;
                        results.push(concat!($name, ":ok"));
                    }
                    Ok(None) => results.push(concat!($name, ":busy")),
                    Err(_) => results.push(concat!($name, ":err")),
                }
            };
        }

        hook_one!(0, SOLVER_RVA, SOLVER_PROLOGUE, solver_hook, TRAMP_SOLVER, "solver");
        hook_one!(1, AIRFOILS_RVA, AIRFOILS_PROLOGUE, airfoils_hook, TRAMP_AIRFOILS, "airfoils");
        hook_one!(2, ENGINE_THRUST_RVA, ENGINE_THRUST_PROLOGUE, engine_thrust_hook, TRAMP_ENG_THRUST, "thrust");
        hook_one!(3, ENGINE_UPDATE_RVA, ENGINE_UPDATE_PROLOGUE, engine_update_hook, TRAMP_ENG_UPDATE, "engine");
        hook_one!(4, AB_VFX_RVA, AB_VFX_PROLOGUE, ab_vfx_hook, TRAMP_AB_VFX, "ab_vfx");
        hook_one!(5, COND_VFX_RVA, COND_VFX_PROLOGUE, cond_vfx_hook, TRAMP_COND_VFX, "mach_vfx");
        hook_one!(6, HELI_SOLVER_RVA, HELI_SOLVER_PROLOGUE, heli_solver_hook, TRAMP_HELI_SOLVER, "heli_solver");
        hook_one!(7, HELI_ENGINE_RVA, HELI_ENGINE_PROLOGUE, heli_engine_hook, TRAMP_HELI_ENG, "heli_eng");
        hook_one!(8, HOMING_UPDATE_RVA, HOMING_UPDATE_PROLOGUE, homing_update_hook, TRAMP_HOMING, "homing");
        hook_one!(9, RWR_NOTIFY_RVA, RWR_NOTIFY_PROLOGUE, rwr_notify_hook, TRAMP_RWR, "rwr");
        hook_one!(10, AIR_DENSITY_CEIL_RVA, AIR_DENSITY_CEIL_PROLOGUE, air_density_ceil_hook, TRAMP_AIR_DENSITY_CEIL, "ceil_dens");
        hook_one!(11, GET_CEILING_Z_RVA, GET_CEILING_Z_PROLOGUE, get_ceiling_z_hook, TRAMP_GET_CEILING_Z, "ceil_z");
        hook_one!(12, VTOL_SOLVER_RVA, VTOL_SOLVER_PROLOGUE, vtol_solver_hook, TRAMP_VTOL_SOLVER, "vtol_solver");
        hook_one!(13, SURF_DEFLECT_RVA, SURF_DEFLECT_PROLOGUE, surf_deflect_hook, TRAMP_SURF_DEFLECT, "surf_vis");
        hook_one!(14, PROP_SPIN_RVA, PROP_SPIN_PROLOGUE, prop_spin_hook, TRAMP_PROP_SPIN, "prop_spin");
        hook_one!(15, SKEL_VEH_RVA, SKEL_VEH_PROLOGUE, skel_veh_hook, TRAMP_SKEL_VEH, "skel_veh");
        hook_one!(16, SKEL_SYNC_RVA, SKEL_SYNC_PROLOGUE, skel_sync_hook, TRAMP_SKEL_SYNC, "skel_sync");
        hook_one!(17, CEIL_ACT_RVA, CEIL_ACT_PROLOGUE, ceil_act_hook, TRAMP_CEIL_ACT, "ceil_act");
        hook_one!(18, SKEL_MAIN_RVA, SKEL_MAIN_PROLOGUE, skel_main_hook, TRAMP_SKEL_MAIN, "skel_main");
        hook_one!(19, CAM_PROJ_RVA, CAM_PROJ_PROLOGUE, cam_proj_hook, TRAMP_CAM_PROJ, "cam_proj");

        OURS.store(mask, Release);
        results.join(", ")
    }

    pub fn uninstall() {
        let mask = OURS.swap(0, AcqRel);
        if mask == 0 {
            return;
        }
        let b = hooks::game_base();
        let size = hooks::game_size();
        if b == 0 {
            return;
        }
        let entries: [(u32, u32, &[u8]); 20] = [
            (0, SOLVER_RVA, &SOLVER_PROLOGUE[..14]),
            (1, AIRFOILS_RVA, &AIRFOILS_PROLOGUE[..14]),
            (2, ENGINE_THRUST_RVA, &ENGINE_THRUST_PROLOGUE[..14]),
            (3, ENGINE_UPDATE_RVA, &ENGINE_UPDATE_PROLOGUE[..14]),
            (4, AB_VFX_RVA, &AB_VFX_PROLOGUE[..14]),
            (5, COND_VFX_RVA, &COND_VFX_PROLOGUE[..14]),
            (6, HELI_SOLVER_RVA, &HELI_SOLVER_PROLOGUE[..14]),
            (7, HELI_ENGINE_RVA, &HELI_ENGINE_PROLOGUE[..14]),
            (8, HOMING_UPDATE_RVA, &HOMING_UPDATE_PROLOGUE[..14]),
            (9, RWR_NOTIFY_RVA, &RWR_NOTIFY_PROLOGUE[..14]),
            (10, AIR_DENSITY_CEIL_RVA, &AIR_DENSITY_CEIL_PROLOGUE[..14]),
            (11, GET_CEILING_Z_RVA, &GET_CEILING_Z_PROLOGUE[..14]),
            (12, VTOL_SOLVER_RVA, &VTOL_SOLVER_PROLOGUE[..14]),
            (13, SURF_DEFLECT_RVA, &SURF_DEFLECT_PROLOGUE[..14]),
            (14, PROP_SPIN_RVA, &PROP_SPIN_PROLOGUE[..14]),
            (15, SKEL_VEH_RVA, &SKEL_VEH_PROLOGUE[..14]),
            (16, SKEL_SYNC_RVA, &SKEL_SYNC_PROLOGUE[..14]),
            (17, CEIL_ACT_RVA, &CEIL_ACT_PROLOGUE[..14]),
            (18, SKEL_MAIN_RVA, &SKEL_MAIN_PROLOGUE[..14]),
            (19, CAM_PROJ_RVA, &CAM_PROJ_PROLOGUE[..14]),
        ];
        for (bit, rva, prologue14) in entries {
            if mask & (1 << bit) == 0 {
                continue;
            }
            unsafe {
                let now = core::slice::from_raw_parts((b + rva as usize) as *const u8, 14);
                let mut cur = [0u8; 14];
                cur.copy_from_slice(now);
                let _ = hooks::patch_bytes(b, size, rva, &cur, prologue14, true);
            }
        }
    }

    #[cfg(feature = "test-hook")]
    pub fn read_live_internals() -> (Vec<f32>, Vec<u8>, Vec<u8>, u8, u32, Vec<(f32, f32)>) {
        let mut rpms = Vec::new();
        let mut offs = Vec::new();
        let mut revs = Vec::new();
        let mut prop_vis = Vec::new();
        let mut fbw_byte = 0u8;
        let mut c19_flags = 0u32;
        unsafe {
            let c18 = PLAYER_COMP18.load(Acquire);
            if c18 != 0 {
                let count = (c18 as *const u8).add(0xEC).cast::<i32>().read_unaligned().clamp(0, 8) as usize;
                let arr = (c18 as *const u8).add(0xF0).cast::<usize>().read_unaligned();
                if arr >= 0x10000 {
                    for i in 0..count {
                        let e = (arr as *const u8).add(i * ENGINE_STRIDE);
                        rpms.push(e.add(0x34).cast::<f32>().read_unaligned());
                        offs.push(e.add(0x10C).read());
                        revs.push(e.add(0x10D).read());
                    }
                }
            }
            let c20 = PLAYER_COMP20.load(Acquire);
            if c20 >= 0x10000 {
                fbw_byte = (c20 as *const u8).add(0x288).read();
            }
            let pveh = PLAYER_VEH.load(Acquire);
            if pveh >= 0x10000 {
                let comp_id = veh_comp_id(pveh as *const u8);
                let c19 = get_comp(COMP19_GET_RVA, comp_id);
                if !c19.is_null() {
                    c19_flags = c19.add(0x10).cast::<u32>().read_unaligned();
                }
                let c39 = get_comp(COMP39_GET_RVA, comp_id);
                if !c39.is_null() {
                    let cnt = c39.add(0x2C4).cast::<i32>().read_unaligned().clamp(0, 8) as usize;
                    let arr = c39.add(0x2C8).cast::<usize>().read_unaligned();
                    if arr >= 0x10000 {
                        for i in 0..cnt {
                            let u = (arr as *const u8).add(i * PROP_UNIT_STRIDE);
                            let vis_o = u.add(0x0C).cast::<f32>().read_unaligned();
                            let blur = u.add(0x4C8).cast::<f32>().read_unaligned();
                            prop_vis.push((vis_o, blur));
                        }
                    }
                }
            }
        }
        (rpms, offs, revs, fbw_byte, c19_flags, prop_vis)
    }
}

#[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
mod imp {
    use super::*;
    pub fn installed() -> bool { false }
    pub fn ceil_hooks_installed() -> bool { false }
    pub fn install() -> String { String::from("not windows") }
    pub fn uninstall() {}
    pub fn read_ceiling_z() -> Option<f32> { Some(if ROOT_CEILING_PATCHED.load(Relaxed) { REMOVED_CEILING_Z } else { VANILLA_CEILING_Z }) }
    pub fn set_root_ceiling(removed: bool) -> bool { ROOT_CEILING_PATCHED.store(removed, Relaxed); true }
    pub fn probe_plane(_: usize) -> (bool, u8) { (false, 0) }
    pub fn probe_heli(_: usize) -> u8 { 0 }
    pub fn engine_hud_telemetry() -> ([(u8, u8); 4], u8) { ([(0, 0); 4], 0) }
    pub fn entity_pool_id_of(_: usize) -> Option<u32> { None }
    pub fn restore_glim_if_needed() { GLIM_APPLIED.store(false, Relaxed); }
    pub fn detach_overg_surface(_: usize) -> Option<&'static str> { Some("left wing") }
    pub fn trigger_condensation_audio(_: usize, _: f32, _: f32) {}
    pub fn refresh_plane_surface_bones(_: usize) {}
    #[allow(dead_code)]
    pub fn apply_3d_surface_bones(_: usize, _: f32, _: f32) {}
    #[cfg(feature = "test-hook")]
    pub fn read_live_internals() -> (alloc::vec::Vec<f32>, alloc::vec::Vec<u8>, alloc::vec::Vec<u8>, u8, u32, alloc::vec::Vec<(f32, f32)>) {
        (alloc::vec::Vec::new(), alloc::vec::Vec::new(), alloc::vec::Vec::new(), 0, 0, alloc::vec::Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mach_cone_bell_curve_peaks_at_mach_speed() {
        assert_eq!(mach_cone_intensity(60.0, 80.0), 0.0);
        assert_eq!(mach_cone_intensity(105.0, 80.0), 0.0);
        let peak = mach_cone_intensity(80.0, 80.0);
        assert!((peak - 1.0).abs() < 1e-4, "peak={peak}");
        let edge_lo = mach_cone_intensity(72.0, 80.0);
        let edge_hi = mach_cone_intensity(92.0, 80.0);
        assert!(edge_lo > 0.0 && edge_lo < peak, "edge_lo={edge_lo}");
        assert!(edge_hi > 0.0 && edge_hi < peak, "edge_hi={edge_hi}");
    }

    #[test]
    fn flaps_buttons_override_stationary_analog_axis() {
        // Bind a stationary analog axis at 0.0, then press Flaps Down -> buttons MUST win!
        set_analog_axes(false, None, None, None, None, Some(0.0), None);
        set_analog_axes(false, None, None, None, None, Some(0.0), None);
        set_flaps_stage(0);
        assert_eq!(effective_flaps(), 0.0);
        flaps_down();
        assert!((effective_flaps() - 1.0 / 3.0).abs() < 1e-4);
        // Stationary axis re-sent at 0.0 still does not clobber staged flaps!
        set_analog_axes(false, None, None, None, None, Some(0.0), None);
        assert!((effective_flaps() - 1.0 / 3.0).abs() < 1e-4);
        // Moving the analog axis past 0.03 switches smoothly to analog!
        set_analog_axes(false, None, None, None, None, Some(0.75), None);
        assert!((effective_flaps() - 0.75).abs() < 1e-4);
        // Pressing Flaps Up switches cleanly back to buttons.
        flaps_up();
        assert_eq!(effective_flaps(), 0.0);
        set_analog_axes(false, None, None, None, None, None, None);
    }

    #[test]
    fn airbrake_rotary_at_midpoint_stays_off_until_moved() {
        // Untouched X-56 Throttle Z center-detent rotary sitting at 0.50 MUST NOT engage airbrake!
        AIRBRAKE_USE_AXIS.store(false, Relaxed);
        AIRBRAKE_LAST_AXIS.store(NONE_F32, Relaxed);
        set_airbrake_btn(false);
        set_analog_axes(false, None, None, None, Some(0.50), None, None);
        set_analog_axes(false, None, None, None, Some(0.52), None, None); // small jitter < 0.06
        assert_eq!(effective_airbrake(), 0.0);
        // Intentional movement > 0.06 engages analog airbrake!
        set_analog_axes(false, None, None, None, Some(0.85), None, None);
        assert!((effective_airbrake() - 0.85).abs() < 1e-4);
        // Button toggle returns control cleanly to button.
        set_airbrake_btn(false);
        assert_eq!(effective_airbrake(), 0.0);
        set_analog_axes(false, None, None, None, None, None, None);
    }

    #[test]
    fn fast_sqrt_is_exact_across_airspeeds() {
        assert_eq!(fast_sqrt(0.0), 0.0);
        assert_eq!(fast_sqrt(-4.0), 0.0);
        for v in [1.0f32, 18.1, 60.0, 80.0, 90.1, 104.0, 148.0, 300.0] {
            let s = fast_sqrt(v * v);
            assert!((s - v).abs() < 1e-4, "expected {v}, got {s}");
        }
    }

    #[test]
    fn wet_ab_accel_pushes_past_mach_1_5_and_caps_smoothly() {
        // Takeoff & low-speed climb (<= 60 m/s) stay 100% vanilla / realistic (zero artificial surge!).
        assert_eq!(wet_ab_accel_mps2(18.0, 145), 0.0);
        assert_eq!(wet_ab_accel_mps2(60.0, 145), 0.0);
        // At 85 m/s with default 145% boost, Wet AB delivers smooth supersonic acceleration (m/s^2).
        let a85 = wet_ab_accel_mps2(85.0, 145);
        assert!(a85 > 40.0, "expected supersonic surge at 85 m/s, got {a85}");
        // Still accelerating cleanly at Mach 1.5 (120 m/s) against quadratic drag.
        let a120 = wet_ab_accel_mps2(120.0, 145);
        assert!(a120 > 50.0, "expected climb past Mach 1.5, got {a120}");
        // Caps cleanly at target top speed (~148 m/s at 145%).
        assert_eq!(wet_ab_accel_mps2(150.0, 145), 0.0);
        // Higher boost setting (165%) unlocks higher top speed (~170 m/s).
        assert!(wet_ab_accel_mps2(150.0, 165) > 0.0);
    }

    #[test]
    fn high_alt_force_restores_lift_before_1900m_and_releases_on_dive() {
        // Normal (1x) climb uses 100% native air density (patched rho[2] = 1.0f), zero artificial push!
        assert_eq!(high_alt_force_accel(1900.0, 90.0, 1.0, 0.25, 0.95, 1.0), (0.0, 0.0));
        // Optional ClimbBoost 2x adds smooth forward climb thrust above 1,000 m.
        let (fa, ua) = high_alt_force_accel(1900.0, 90.0, 1.0, 0.25, 0.95, 2.0);
        assert!(fa > 5.0 && ua == 0.0, "expected optional 2x climb boost, got ({fa}, {ua})");
        // Diving nose-down or cutting throttle immediately releases assistance.
        assert_eq!(high_alt_force_accel(1900.0, 90.0, 1.0, -0.35, 0.9, 2.0), (0.0, 0.0));
        assert_eq!(high_alt_force_accel(1900.0, 90.0, 0.05, 0.25, 0.9, 2.0), (0.0, 0.0));
    }

    #[test]
    fn mach_boom_triggers_only_on_rising_crossing_with_cooldown() {
        assert!(should_trigger_mach_boom(92.0, 96.0, 95.0, 5000, 0));
        assert!(!should_trigger_mach_boom(92.0, 96.0, 95.0, 7000, 5000));
        assert!(!should_trigger_mach_boom(97.0, 94.0, 95.0, 12000, 0));
        assert!(!should_trigger_mach_boom(96.0, 102.0, 95.0, 12000, 0));
    }

    #[test]
    fn mach_boom_hysteresis_prevents_oscillation_spam() {
        // Cross Mach 80 while armed -> fires & disarms.
        let (armed, fired) = step_mach_boom_hysteresis(true, 81.0, 80.0, 5000, 0);
        assert!(!armed && fired);
        // Oscillate slightly below/above 80 (e.g. 78 -> 81, above 0.92*80=73.6) -> stays disarmed!
        let (armed, fired) = step_mach_boom_hysteresis(armed, 78.0, 80.0, 10_000, 5000);
        assert!(!armed && !fired);
        let (armed, fired) = step_mach_boom_hysteresis(armed, 81.0, 80.0, 11_000, 5000);
        assert!(!armed && !fired);
        // Drop cleanly below 73.6 m/s -> re-arms!
        let (armed, fired) = step_mach_boom_hysteresis(armed, 70.0, 80.0, 12_000, 5000);
        assert!(armed && !fired);
        // Cross Mach 80 again after cooldown -> fires cleanly!
        let (armed, fired) = step_mach_boom_hysteresis(armed, 82.0, 80.0, 13_000, 5000);
        assert!(!armed && fired);
    }

    #[test]
    fn glim_pitch_scale_caps_normal_g_and_boosts_override() {
        assert!((glim_pitch_scale(1.0, false) - 1.0).abs() < 1e-4);
        assert!((glim_pitch_scale(5.5, false) - 1.0).abs() < 1e-4);
        assert!(glim_pitch_scale(6.5, false) < 0.80);
        assert!((glim_pitch_scale(7.5, false) - 0.50).abs() < 1e-4);
        assert!((glim_pitch_scale(9.0, true) - 1.60).abs() < 1e-4);
    }

    #[test]
    fn afterburner_dry_mil_caps_and_wet_ab_boosts_jets_only() {
        let dry = compute_engine_throttle(1.0, 0, 1, false, 0, false, None, None, false, true, true, false, 145);
        assert_eq!(dry, Some(0.78));
        let wet = compute_engine_throttle(1.0, 0, 1, false, 0, false, None, None, false, true, true, true, 145);
        assert!((wet.unwrap() - 1.45).abs() < 1e-4);
        let low = compute_engine_throttle(0.40, 0, 1, false, 0, false, None, None, false, true, true, true, 145);
        assert!((low.unwrap() - 0.40).abs() < 1e-4);
        let prop = compute_engine_throttle(1.0, 0, 1, false, 0, false, None, None, false, true, false, false, 145);
        assert_eq!(prop, Some(1.0));
    }

    #[test]
    fn dry_mil_drag_caps_subsonic_below_mach_1() {
        // Below 0.94 * 80 = 75.2 m/s -> zero Dry MIL drag (cruises cleanly at ~75 m/s!).
        assert_eq!(dry_mil_decel_mps2(74.5, 80.0), 0.0);
        // Above 75.2 m/s (e.g. 79 m/s) -> smooth 60Hz deceleration prevents crossing Mach 1 without Wet AB.
        let d79 = dry_mil_decel_mps2(79.0, 80.0);
        assert!(d79 > 10.0, "expected Dry MIL governor decel at 79 m/s, got {d79}");
    }

    #[test]
    fn split_throttle_and_engine_shutoff_and_reversers() {
        let left = compute_engine_throttle(0.5, 0, 2, false, 0, true, Some(0.9), Some(0.1), false, false, false, false, 145);
        let right = compute_engine_throttle(0.5, 1, 2, true, 0, true, Some(0.9), Some(0.1), false, false, false, false, 145);
        assert!((left.unwrap() - 0.9).abs() < 1e-4);
        assert!((right.unwrap() - 0.1).abs() < 1e-4);
        let off0 = compute_engine_throttle(0.8, 0, 2, false, 0b01, false, None, None, false, false, false, false, 145);
        let on1 = compute_engine_throttle(0.8, 1, 2, true, 0b01, false, None, None, false, false, false, false, 145);
        assert_eq!(off0, None);
        assert_eq!(on1, Some(0.8));
        let rev = compute_engine_throttle(0.8, 1, 2, true, 0b01, false, None, None, true, false, false, false, 145);
        assert!(rev.unwrap() < -0.5);
    }

    #[test]
    fn flaps_stages_and_labels() {
        assert_eq!(flaps_stage_fraction(0), 0.0);
        assert!((flaps_stage_fraction(1) - 1.0 / 3.0).abs() < 1e-4);
        assert!((flaps_stage_fraction(2) - 2.0 / 3.0).abs() < 1e-4);
        assert_eq!(flaps_stage_fraction(3), 1.0);
        assert_eq!(flaps_stage_label(0), "0% (UP)");
        assert_eq!(flaps_stage_label(3), "100% (LDG)");
    }

    #[test]
    fn overg_timer_warns_accumulates_and_breaks() {
        let (a1, w1, b1) = step_overg_timer(1.0, 9.0, 2000, 0, 16);
        assert_eq!((a1, w1, b1), (0, false, false));
        let (a2, w2, b2) = step_overg_timer(9.5, 9.0, 2000, 0, 500);
        assert_eq!((a2, w2, b2), (500, true, false));
        let (a3, w3, b3) = step_overg_timer(-9.5, 9.0, 2000, 1800, 250);
        assert_eq!((a3, w3, b3), (2050, true, true));
        // Easing back decays timer cleanly.
        let (a4, w4, b4) = step_overg_timer(2.0, 9.0, 2000, 500, 100);
        assert_eq!((a4, w4, b4), (300, false, false));
    }

    #[test]
    fn dualsense_haptics_packing_clamps_cleanly() {
        assert_eq!(pack_dualsense_haptics(0.5, 6.25, true, 0.8), (500, 625, 1, 800));
        assert_eq!(pack_dualsense_haptics(-1.0, -3.5, false, 2.0), (0, -350, 0, 1000));
        assert_eq!(pack_dualsense_haptics(f32::NAN, f32::INFINITY, false, f32::NAN), (0, 100, 0, 0));
    }

    #[test]
    fn countermeasures_decision_matrix() {
        let veh_id = 0x0004_1234;
        let ped_id = 0x0002_0001;
        // Missile not targeting player -> ignored.
        assert_eq!(decide_countermeasure(0x0004_9999, veh_id, ped_id, 5000, 8000, 8000), (false, CountermeasureAction::None));
        // Lost lock (0x1FFFF) -> ignored.
        assert_eq!(decide_countermeasure(0x1FFFF, veh_id, ped_id, 5000, 8000, 8000), (false, CountermeasureAction::None));
        // Targeting player, no active countermeasures -> RWR only.
        assert_eq!(decide_countermeasure(veh_id, veh_id, ped_id, 5000, 1000, 1000), (true, CountermeasureAction::None));
        // Chaff active -> break lock.
        assert_eq!(decide_countermeasure(veh_id, veh_id, ped_id, 5000, 8000, 1000), (true, CountermeasureAction::BreakLockChaff));
        // Flares active -> seduce flare.
        assert_eq!(decide_countermeasure(ped_id, veh_id, ped_id, 5000, 1000, 8000), (true, CountermeasureAction::SeduceFlare));
    }

    #[test]
    fn taxi_reverse_ramp_breaks_static_friction_and_caps_smoothly() {
        let mut s = 0.0f32;
        for _ in 0..10 {
            s = step_taxi_reverse_speed(s, 5.5, 0.016);
        }
        assert!(s > 0.5 && s < 5.5, "expected smooth initial ramp, got {s}");
        for _ in 0..150 {
            s = step_taxi_reverse_speed(s, 5.5, 0.016);
        }
        assert!((s - 5.5).abs() < 1e-4, "expected cap at target 5.5 m/s, got {s}");
        // Reducing target smoothly slows down.
        let slower = step_taxi_reverse_speed(5.5, 4.2, 0.1);
        assert!(slower < 5.5 && slower >= 4.2);
    }
}
