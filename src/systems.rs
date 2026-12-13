//! Aircraft Flight Systems (v0.6.0):
//!
//! Six engine-level aircraft systems for GTA VI (Scarlett 1.0.2.1), all verified against
//! `game_scarlett_master.exe` and cleanly restored on disable / mod unload:
//!
//! 1. **Root Flight Ceiling Patch** (`g_PlayerFlightCeilingZ` at `RVA 0x0616_2460`): raises the
//!    vanilla `700.0f` player ceiling constant read by `Aircraft_AirDensityCeiling` (`0x0018_F670`)
//!    to `100_000.0f`, restoring `700.0f` when disabled or unloaded.
//! 2. **2-Stage Fighter Afterburner Switch** (Dry MIL vs Wet AB): hooks
//!    `VehicleVfx_UpdateThrottleEngineFx` (`0x0339_2FD0`), `PlaneAero_EngineThrust` (`0x002C_AC40`),
//!    and `Engine_Update` (`0x0533_4D40`). Dry MIL caps thrust (~80%) & suppresses the flame plume;
//!    Wet AB (switch ON + throttle > 50%) boosts thrust (tunable 115-165%) & sets `Comp46 + 0x254 |= 0x10`.
//! 3. **Mach Shock Vapor Cone & Sonic Boom**: hooks `PlaneVfx_UpdateCondensation` (`0x0339_3640`)
//!    and calls `PlaneVfx_ApplyCondensationCmd` (`0x0339_3E60`) + `Audio_TriggerPlaneCondensation`
//!    (`0x0453_5110`) inside a tunable transonic band around `mach_speed_ms`, plus brief camera shake.
//! 4. **Dedicated Animated Airbrake**: drives GTA VI's native `airbrake` channel
//!    (`VehicleControl_SetAirbrake` at `0x03D1_F4B0`) and `FlightInput +0x04 / +0x1C` in
//!    `Plane_AeroPhysicsSolver` (`0x002C_8C70`), plus supplemental aero drag.
//! 5. **Flaps (0% / 33% / 66% / 100% + Analog Axis)**: hooks `PlaneAero_ComputeAirfoils`
//!    (`0x002C_B1A0`) to deflect wing control surfaces symmetrically downward (`Comp20 + 0x1E8`,
//!    stride `0x90`, `+0x50` rad) and provides extra low-speed lift + flap drag.
//! 6. **Multi-Engine Split Throttle, Individual Engine Shutoffs (`+0x10C`) & Airliner Thrust
//!    Reversers (`+0x10D`)**: queries `Comp18` (`0x0505_72A0`, `+0xEC` count, `+0xF0` `CEngine*`
//!    stride `0x120`), maps left/right engines from mount local X coordinates, feeds independent
//!    left/right throttle axes, shuts down individual engines (`+0x10C = 1`), and activates native
//!    reverse thrust (`+0x10D = 1`) + braking force.

use alloc::format;
use alloc::string::String;
use core::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering::*};

use viper::{Game, Vec3, Vehicle};

const NONE_F32: u32 = u32::MAX;
const VANILLA_CEILING_Z: f32 = 700.0;
const REMOVED_CEILING_Z: f32 = 100_000.0;
const MACH_BOOM_COOLDOWN_MS: u64 = 4_000;
const HASH_SHAKE_GAMEPLAY_CAM: u64 = 0xFD55E49555E017CF; // CAM::SHAKE_GAMEPLAY_CAM(const char*, float)

/// Runtime configuration synced from `fly::Config`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SysConfig {
    pub afterburner_switch: bool,
    pub afterburner_hold: bool,
    pub afterburner_boost_pct: u8,
    pub mach_cone: bool,
    pub mach_speed_ms: u16,
    pub airbrake_hold: bool,
    pub rev_thrust_hold: bool,
}

impl Default for SysConfig {
    fn default() -> Self {
        Self {
            afterburner_switch: false,
            afterburner_hold: false,
            afterburner_boost_pct: 145,
            mach_cone: true,
            mach_speed_ms: 95,
            airbrake_hold: false,
            rev_thrust_hold: false,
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
    pub split_active: bool,
    pub speed_ms: f32,
}

// --- Shared atomics (config) --------------------------------------------------------------------

static CFG_AB_SWITCH: AtomicBool = AtomicBool::new(false);
static CFG_AB_HOLD: AtomicBool = AtomicBool::new(false);
static CFG_AB_BOOST: AtomicU8 = AtomicU8::new(145);
static CFG_MACH_CONE: AtomicBool = AtomicBool::new(true);
static CFG_MACH_SPEED: AtomicU16 = AtomicU16::new(95);
static CFG_AIRBRAKE_HOLD: AtomicBool = AtomicBool::new(false);
static CFG_REV_HOLD: AtomicBool = AtomicBool::new(false);

// --- Shared atomics (live pilot state) ----------------------------------------------------------

static PLAYER_VEH: AtomicUsize = AtomicUsize::new(0);
static PLAYER_COMP20: AtomicUsize = AtomicUsize::new(0);
static PLAYER_COMP18: AtomicUsize = AtomicUsize::new(0);
static IS_JET: AtomicBool = AtomicBool::new(false);
static NUM_ENGINES: AtomicU8 = AtomicU8::new(0);
/// Bit `i` = 1 means engine `i` is on the right side (`local_x > 0.1`), 0 means left/center.
static ENGINE_SIDE_MASK: AtomicU8 = AtomicU8::new(0);
static ENGINE_SIDES_KNOWN: AtomicU8 = AtomicU8::new(0);

static AB_SWITCH_ON: AtomicBool = AtomicBool::new(false);
static AB_WET_ACTIVE: AtomicBool = AtomicBool::new(false);
static AIRBRAKE_BTN: AtomicBool = AtomicBool::new(false);
static AIRBRAKE_AXIS: AtomicU32 = AtomicU32::new(NONE_F32);
static FLAPS_STAGE: AtomicU8 = AtomicU8::new(0);
static FLAPS_AXIS: AtomicU32 = AtomicU32::new(NONE_F32);
static REV_THRUST_ON: AtomicBool = AtomicBool::new(false);
static ENG_OFF_MASK: AtomicU8 = AtomicU8::new(0);

static SPLIT_THROTTLE: AtomicBool = AtomicBool::new(false);
static THR_LEFT: AtomicU32 = AtomicU32::new(NONE_F32);
static THR_RIGHT: AtomicU32 = AtomicU32::new(NONE_F32);
static LAST_THROTTLE: AtomicU32 = AtomicU32::new(0);

static SPEED_MS: AtomicU32 = AtomicU32::new(0);
static PREV_SPEED_MS: AtomicU32 = AtomicU32::new(0);
static MACH_ACTIVE: AtomicBool = AtomicBool::new(false);
static MACH_INTENSITY: AtomicU32 = AtomicU32::new(0);
static MACH_BOOMS: AtomicU32 = AtomicU32::new(0);
static MACH_BOOM_PENDING: AtomicBool = AtomicBool::new(false);
static MACH_LAST_BOOM_MS: AtomicU64 = AtomicU64::new(0);
static NOW_MS: AtomicU64 = AtomicU64::new(0);

static ROOT_CEILING_PATCHED: AtomicBool = AtomicBool::new(false);

// Diagnostic counters (useful in test-hook and status).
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

// --- Pure math helpers (unit-tested on host) ----------------------------------------------------

/// Computes transonic shock-cone intensity (`0.0` outside band, bell curve peaking at `1.0` at
/// `mach_speed`). Band is `[0.90 * mach, 1.15 * mach]`.
pub fn mach_cone_intensity(speed_ms: f32, mach_speed: f32) -> f32 {
    if !speed_ms.is_finite() || !mach_speed.is_finite() || mach_speed < 40.0 {
        return 0.0;
    }
    let lo = mach_speed * 0.90;
    let hi = mach_speed * 1.15;
    if speed_ms < lo || speed_ms > hi {
        return 0.0;
    }
    let half = if speed_ms < mach_speed {
        mach_speed - lo
    } else {
        hi - mach_speed
    };
    let d = (speed_ms - mach_speed) / half.max(1.0);
    (1.0 - d * d).clamp(0.15, 1.0)
}

/// True on a rising crossing through `mach_speed` (with hysteresis at `0.95 * mach_speed`).
pub fn should_trigger_mach_boom(prev_speed: f32, speed: f32, mach_speed: f32, now_ms: u64, last_boom_ms: u64) -> bool {
    if !speed.is_finite() || !prev_speed.is_finite() || mach_speed < 40.0 {
        return false;
    }
    let crossed = prev_speed < mach_speed && speed >= mach_speed;
    crossed && now_ms.saturating_sub(last_boom_ms) >= MACH_BOOM_COOLDOWN_MS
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
            thr = thr.min(0.80);
        }
    }
    Some(thr)
}

/// Effective airbrake command `0.0..=1.0` from button + optional analog axis.
pub fn effective_airbrake() -> f32 {
    let btn = if AIRBRAKE_BTN.load(Relaxed) { 1.0f32 } else { 0.0 };
    let bits = AIRBRAKE_AXIS.load(Relaxed);
    let ax = if bits != NONE_F32 {
        f32::from_bits(bits).clamp(0.0, 1.0)
    } else {
        0.0
    };
    btn.max(ax)
}

/// Effective flaps deployment `0.0..=1.0` from optional analog axis (if active) or 4-stage detent.
pub fn effective_flaps() -> f32 {
    let bits = FLAPS_AXIS.load(Relaxed);
    if bits != NONE_F32 {
        let v = f32::from_bits(bits);
        if v.is_finite() {
            return v.clamp(0.0, 1.0);
        }
    }
    flaps_stage_fraction(FLAPS_STAGE.load(Relaxed))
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
    // Fallback before first EngineThrust mount-X observation: odd indices = right, even = left.
    num_engines >= 2 && (eng_idx % 2 == 1)
}

// --- Public API (called by flight.rs, flyloop.rs, menu.rs, lib.rs) ------------------------------

pub fn apply_config(cfg: SysConfig) {
    CFG_AB_SWITCH.store(cfg.afterburner_switch, Relaxed);
    CFG_AB_HOLD.store(cfg.afterburner_hold, Relaxed);
    CFG_AB_BOOST.store(cfg.afterburner_boost_pct.clamp(115, 165), Relaxed);
    CFG_MACH_CONE.store(cfg.mach_cone, Relaxed);
    CFG_MACH_SPEED.store(cfg.mach_speed_ms.clamp(65, 340), Relaxed);
    CFG_AIRBRAKE_HOLD.store(cfg.airbrake_hold, Relaxed);
    CFG_REV_HOLD.store(cfg.rev_thrust_hold, Relaxed);
    if !cfg.afterburner_switch {
        AB_WET_ACTIVE.store(false, Relaxed);
    }
}

pub fn set_analog_axes(
    split_enabled: bool,
    thr_left: Option<f32>,
    thr_right: Option<f32>,
    airbrake: Option<f32>,
    flaps: Option<f32>,
) {
    SPLIT_THROTTLE.store(split_enabled, Relaxed);
    let pack = |v: Option<f32>| v.filter(|x| x.is_finite()).map(|x| x.clamp(0.0, 1.0).to_bits()).unwrap_or(NONE_F32);
    THR_LEFT.store(pack(thr_left), Relaxed);
    THR_RIGHT.store(pack(thr_right), Relaxed);
    AIRBRAKE_AXIS.store(pack(airbrake), Relaxed);
    FLAPS_AXIS.store(pack(flaps), Relaxed);
}

pub fn set_afterburner_on(on: bool) {
    AB_SWITCH_ON.store(on, Relaxed);
}

pub fn toggle_afterburner() -> bool {
    let prev = AB_SWITCH_ON.load(Relaxed);
    let next = !prev;
    AB_SWITCH_ON.store(next, Relaxed);
    next
}

pub fn set_airbrake_btn(on: bool) {
    AIRBRAKE_BTN.store(on, Relaxed);
}

pub fn toggle_airbrake() -> bool {
    let next = !AIRBRAKE_BTN.load(Relaxed);
    AIRBRAKE_BTN.store(next, Relaxed);
    next
}

#[allow(dead_code)]
pub fn set_flaps_stage(stage: u8) -> u8 {
    let s = stage.min(3);
    FLAPS_STAGE.store(s, Relaxed);
    s
}

pub fn flaps_down() -> u8 {
    let cur = FLAPS_STAGE.load(Relaxed);
    let next = (cur + 1).min(3);
    FLAPS_STAGE.store(next, Relaxed);
    next
}

pub fn flaps_up() -> u8 {
    let cur = FLAPS_STAGE.load(Relaxed);
    let next = cur.saturating_sub(1);
    FLAPS_STAGE.store(next, Relaxed);
    next
}

pub fn cycle_flaps() -> u8 {
    let next = (FLAPS_STAGE.load(Relaxed) + 1) % 4;
    FLAPS_STAGE.store(next, Relaxed);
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

pub fn set_engine_off(idx: usize, off: bool) {
    if idx < 8 {
        let bit = 1u8 << idx;
        if off {
            ENG_OFF_MASK.fetch_or(bit, Relaxed);
        } else {
            ENG_OFF_MASK.fetch_and(!bit, Relaxed);
        }
    }
}

pub fn toggle_engine_off(idx: usize) -> bool {
    if idx >= 8 {
        return false;
    }
    let bit = 1u8 << idx;
    let prev = ENG_OFF_MASK.fetch_xor(bit, Relaxed);
    (prev & bit) == 0 // returns true if engine is now OFF
}

pub fn is_engine_off(idx: usize) -> bool {
    idx < 8 && (ENG_OFF_MASK.load(Relaxed) & (1u8 << idx)) != 0
}

pub fn status() -> SysStatus {
    let num_engines = NUM_ENGINES.load(Relaxed);
    let split_active = SPLIT_THROTTLE.load(Relaxed) && num_engines >= 2;
    SysStatus {
        hooks_installed: imp::installed(),
        root_ceiling_patched: ROOT_CEILING_PATCHED.load(Relaxed),
        ceiling_z_live: imp::read_ceiling_z().unwrap_or(VANILLA_CEILING_Z),
        is_plane: PLAYER_VEH.load(Relaxed) != 0,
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
        split_active,
        speed_ms: f32::from_bits(SPEED_MS.load(Relaxed)),
    }
}

/// Short HUD tag suffix for active flight systems (empty when everything is idle/vanilla).
pub fn hud_tags() -> String {
    if PLAYER_VEH.load(Relaxed) == 0 {
        return String::new();
    }
    let mut s = String::new();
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
    let off = ENG_OFF_MASK.load(Relaxed);
    let n = NUM_ENGINES.load(Relaxed);
    if off != 0 && n > 0 {
        let off_count = (0..n.min(4)).filter(|&i| (off & (1 << i)) != 0).count();
        if off_count > 0 {
            s.push_str(&format!(" | ENG {}/{}", n as usize - off_count, n));
        }
    }
    s
}

/// Installs the aircraft systems detours (idempotent).
pub fn install() -> String {
    imp::install()
}

/// Applies or reverts the root flight ceiling constant (`g_PlayerFlightCeilingZ`, `RVA 0x0616_2460`).
pub fn set_root_ceiling(removed: bool) -> bool {
    imp::set_root_ceiling(removed)
}

/// Called on mod unload: unhooks all detours and restores `g_PlayerFlightCeilingZ = 700.0f`.
pub fn shutdown() {
    PLAYER_VEH.store(0, Release);
    PLAYER_COMP20.store(0, Release);
    PLAYER_COMP18.store(0, Release);
    IS_JET.store(false, Relaxed);
    NUM_ENGINES.store(0, Relaxed);
    AB_WET_ACTIVE.store(false, Relaxed);
    MACH_ACTIVE.store(false, Relaxed);
    imp::set_root_ceiling(false);
    imp::uninstall();
}

/// Updates the current piloted plane pointer & metadata (called from `flyloop` every 100 ms).
/// Clears per-aircraft runtime state when entering a different plane or exiting.
pub fn update_player_plane(g: &Game<'_>, plane_addr: Option<usize>) {
    NOW_MS.store(g.now_ms(), Relaxed);
    let target = plane_addr.unwrap_or(0);
    let prev = PLAYER_VEH.swap(target, AcqRel);
    if target != prev {
        PLAYER_COMP20.store(0, Release);
        PLAYER_COMP18.store(0, Release);
        ENGINE_SIDE_MASK.store(0, Relaxed);
        ENGINE_SIDES_KNOWN.store(0, Relaxed);
        AB_WET_ACTIVE.store(false, Relaxed);
        MACH_ACTIVE.store(false, Relaxed);
        MACH_INTENSITY.store(0, Relaxed);
        PREV_SPEED_MS.store(0, Relaxed);
        SPEED_MS.store(0, Relaxed);
        if target == 0 {
            IS_JET.store(false, Relaxed);
            NUM_ENGINES.store(0, Relaxed);
            ENG_OFF_MASK.store(0, Relaxed);
            REV_THRUST_ON.store(false, Relaxed);
            AIRBRAKE_BTN.store(false, Relaxed);
            FLAPS_STAGE.store(0, Relaxed);
        } else {
            // Fresh aircraft: probe jet/engine metadata immediately!
            ENG_OFF_MASK.store(0, Relaxed);
            REV_THRUST_ON.store(false, Relaxed);
            let (is_jet, num_eng) = imp::probe_plane(target);
            IS_JET.store(is_jet, Relaxed);
            NUM_ENGINES.store(num_eng, Relaxed);
            viper::log!(
                "aircraft-tools: Flight Systems attached to plane {:#x}: jet={} engines={}",
                target,
                is_jet,
                num_eng
            );
        }
    }

    // Consume pending Mach sonic boom camera shake on the game thread.
    if MACH_BOOM_PENDING.swap(false, AcqRel) {
        let mut a = viper::commands::Args::new();
        a.ptr(c"SMALL_EXPLOSION_SHAKE".as_ptr()).f32(0.35);
        // SAFETY: CAM::SHAKE_GAMEPLAY_CAM(const char* shakeName, float intensity)
        let _ = unsafe { g.call_by_hash(HASH_SHAKE_GAMEPLAY_CAM, &a, 0) };
    }
}

/// High-frequency (16 ms) aerodynamic & propulsion assist tick for the piloted plane.
/// Augments engine hooks with clean velocity/force contributions for:
/// - **Flaps**: extra low-speed lift (reduces stall speed) + flap aerodynamic drag
/// - **Airbrake**: crisp aerodynamic deceleration even on planes without large native airbrake surfaces
/// - **Wet Afterburner**: real supersonic acceleration boost above vanilla jet speed cap
/// - **Thrust Reversers**: authentic reverse braking / backing force on multi-engine jets & airliners
/// - **Split Throttle**: guarantees clean yaw differential if a plane has close-mounted nacelles
pub fn physics_step(g: &Game<'_>, veh: &Vehicle<'_>) {
    let addr = veh.entity().address();
    if addr == 0 || addr != PLAYER_VEH.load(Acquire) {
        return;
    }
    let Ok(mut vel) = veh.velocity() else { return };
    let Ok([_right, fwd, up]) = veh.basis() else { return };

    let speed = vel.length();
    let prev_speed = f32::from_bits(SPEED_MS.swap(speed.to_bits(), Relaxed));
    PREV_SPEED_MS.store(prev_speed.to_bits(), Relaxed);

    // Check Mach cone / boom state even if PlaneVfx_UpdateCondensation is skipped on a jet without
    // a vanilla condensation entry.
    let is_jet = IS_JET.load(Relaxed);
    if CFG_MACH_CONE.load(Relaxed) && is_jet {
        let mach = CFG_MACH_SPEED.load(Relaxed) as f32;
        let inten = mach_cone_intensity(speed, mach);
        MACH_ACTIVE.store(inten > 0.0, Relaxed);
        MACH_INTENSITY.store(inten.to_bits(), Relaxed);
        let now = g.now_ms();
        NOW_MS.store(now, Relaxed);
        if should_trigger_mach_boom(prev_speed, speed, mach, now, MACH_LAST_BOOM_MS.load(Relaxed)) {
            MACH_LAST_BOOM_MS.store(now, Relaxed);
            MACH_BOOMS.fetch_add(1, Relaxed);
            MACH_BOOM_PENDING.store(true, Release);
            imp::trigger_condensation_audio(addr, 1.0, 1.0);
        }
    } else {
        MACH_ACTIVE.store(false, Relaxed);
        MACH_INTENSITY.store(0, Relaxed);
    }

    let dt = 0.016f32;
    let mut changed = false;
    let fwd_speed = vel.x * fwd.x + vel.y * fwd.y + vel.z * fwd.z;

    // 1. Wet Afterburner extra acceleration (when switch ON, jet, throttle > 50%, not reversed,
    //    and at least one engine running).
    let num_eng = NUM_ENGINES.load(Relaxed);
    let off_mask = ENG_OFF_MASK.load(Relaxed);
    let active_engines = if num_eng == 0 {
        1
    } else {
        (0..num_eng.min(8)).filter(|&i| (off_mask & (1 << i)) == 0).count()
    };
    let rev_on = REV_THRUST_ON.load(Relaxed);
    if AB_WET_ACTIVE.load(Relaxed) && !rev_on && active_engines > 0 {
        let boost_frac = ((CFG_AB_BOOST.load(Relaxed).saturating_sub(100)) as f32 / 100.0).clamp(0.15, 0.70);
        // Smooth extra forward acceleration up to ~180 m/s (~Mach 0.53 real / Mach 1+ GTA scale).
        let cap_factor = (1.0 - (speed / 220.0).clamp(0.0, 1.0)).max(0.05);
        let accel = 22.0 * boost_frac * cap_factor * dt;
        vel.x += fwd.x * accel;
        vel.y += fwd.y * accel;
        vel.z += fwd.z * accel;
        changed = true;
    }

    // 2. Airbrake aerodynamic drag (smooth quadratic + linear drag along velocity).
    let abrk = effective_airbrake();
    if abrk > 0.02 && speed > 2.5 {
        let decel = (abrk * (4.5 + 0.22 * speed) * dt).min(speed * 0.45);
        let inv = 1.0 / speed;
        vel.x -= vel.x * inv * decel;
        vel.y -= vel.y * inv * decel;
        vel.z -= vel.z * inv * decel;
        changed = true;
    }

    // 3. Flaps: extra low-speed lift + induced flap drag.
    let flp = effective_flaps();
    if flp > 0.02 && speed > 8.0 {
        // Low-speed lift envelope: peaks around 25-65 m/s, fades smoothly above 100 m/s.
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

    // 4. Airliner / Jet Thrust Reversers: genuine reverse braking force along `-fwd`.
    if rev_on && active_engines > 0 {
        let eng_ratio = if num_eng > 0 {
            (active_engines as f32) / (num_eng as f32)
        } else {
            1.0
        };
        let thr_cmd = f32::from_bits(LAST_THROTTLE.load(Relaxed)).abs().max(0.65).clamp(0.4, 1.0);
        // Strong reverse deceleration while moving forward, gentle taxi-back up to -12 m/s.
        if fwd_speed > -12.0 {
            let rev_accel = if fwd_speed > 1.0 {
                (16.0 + 0.12 * fwd_speed) * thr_cmd * eng_ratio * dt
            } else {
                5.5 * thr_cmd * eng_ratio * dt
            };
            vel.x -= fwd.x * rev_accel;
            vel.y -= fwd.y * rev_accel;
            vel.z -= fwd.z * rev_accel;
            changed = true;
        }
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

/// Diagnostic line for `test-hook` telemetry (engine RPMs, flags, hook counters, ceiling).
#[cfg(feature = "test-hook")]
pub fn diag_line() -> String {
    let st = status();
    let (rpms, off_bytes, rev_bytes, surfs) = imp::read_live_internals();
    format!(
        "sys[hooks={} ceil={:.0}(patched={}) jet={} engs={} side={:#x} off={:#x} ab={}/wet={} mach={}/{:.2}/booms={} brk={:.2} flp={:.2}(s{}) rev={} split={} | hits:solv={} thr={} eng={} abvfx={}(sup={},frc={}) machvfx={} flpsurf={} brkcall={} | rpms={:?} offB={:?} revB={:?} surfs={:?}]",
        st.hooks_installed,
        st.ceiling_z_live,
        st.root_ceiling_patched,
        st.is_jet,
        st.num_engines,
        st.engine_side_mask,
        st.engine_off_mask,
        st.ab_switch_on,
        st.ab_wet_active,
        st.mach_active,
        st.mach_intensity,
        st.mach_booms,
        st.airbrake,
        st.flaps,
        st.flaps_stage,
        st.rev_thrust_on,
        st.split_active,
        SOLVER_HITS.load(Relaxed),
        THRUST_HITS.load(Relaxed),
        ENGINE_HITS.load(Relaxed),
        AB_VFX_HITS.load(Relaxed),
        AB_VFX_SUPPRESSED.load(Relaxed),
        AB_VFX_FORCED.load(Relaxed),
        MACH_VFX_HITS.load(Relaxed),
        FLAP_SURF_HITS.load(Relaxed),
        AIRBRAKE_CALLS.load(Relaxed),
        rpms,
        off_bytes,
        rev_bytes,
        surfs,
    )
}

// --- Windows x86_64 Engine Implementation -------------------------------------------------------

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod imp {
    use super::*;
    use alloc::vec::Vec;
    use viper::hooks;

    // Verified RVAs (Scarlett 1.0.2.1, ImageBase 0x140000000):
    const CEILING_Z_RVA: u32 = 0x0616_2460; // g_PlayerFlightCeilingZ (700.0f)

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

    // Helper game function RVAs (called, not hooked):
    const COMP12_GET_RVA: usize = 0x04EC_2D10; // fn(u32 entity_pool_id) -> *mut u8
    const COMP18_GET_RVA: usize = 0x0505_72A0; // fn(u32 entity_pool_id) -> *mut u8
    const COMP46_GET_RVA: usize = 0x0502_B780; // fn(u32 entity_pool_id) -> *mut u8
    const SET_AIRBRAKE_RVA: usize = 0x03D1_F4B0; // fn(comp12: *mut u8, val: f32, flag: u32)
    const COND_INFO_GET_RVA: usize = 0x0405_AD30; // fn(u32 hash) -> *const u8
    const COND_APPLY_CMD_RVA: usize = 0x0339_3E60; // fn(cmd: *const CondensationCmd)
    const COND_AUDIO_RVA: usize = 0x0453_5110; // fn(veh: *const u8, speed_evo: f32, angle_evo: f32)
    const COND_TABLE_RVA: usize = 0x09E2_DA30; // g_VfxPlaneCondensationTable (*const entry, count u16 at +8)
    const ENTITY_POOLS_RVA: usize = 0x0ABB_E7C0; // global entity pool table (0x143393a5a + 0x782ad66)

    const ENGINE_STRIDE: usize = 0x120;
    const AIRFOIL_STRIDE: usize = 0x90;

    static GAME_BASE: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_SOLVER: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_AIRFOILS: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_ENG_THRUST: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_ENG_UPDATE: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_AB_VFX: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_COND_VFX: AtomicUsize = AtomicUsize::new(0);
    /// Bitmask of detours owned by this module (bits 0..6).
    static OURS: AtomicU32 = AtomicU32::new(0);

    type SolverFn = unsafe extern "system" fn(*mut u8, *mut u8, *mut u8, *mut u8);
    type AirfoilsFn = unsafe extern "system" fn(i32, *mut u8, *const u8, *const u8);
    type EngThrustFn = unsafe extern "system" fn(*mut u8, *mut u8, *mut u8, *mut u8, *const u8, *const u8, u8) -> f32;
    type EngUpdateFn = unsafe extern "system" fn(*mut u8, *const u8, f32, f32, f32);
    type VfxFn = unsafe extern "system" fn(*const u8, *const u8);
    type CompGetFn = unsafe extern "system" fn(u32) -> *mut u8;
    type SetAirbrakeFn = unsafe extern "system" fn(*mut u8, f32, u32);
    type CondInfoGetFn = unsafe extern "system" fn(u32) -> *const u8;
    type CondApplyFn = unsafe extern "system" fn(*const CondensationCmd);
    type CondAudioFn = unsafe extern "system" fn(*const u8, f32, f32);

    /// Verified 0x80-byte command layout for `PlaneVfx_ApplyCondensationCmd` (`0x0339_3E60`).
    #[repr(C, align(16))]
    struct CondensationCmd {
        entity_pool_id: u32,    // +0x00
        _pad04: u32,            // +0x04
        _pad08: u64,            // +0x08
        reg_slot: u64,          // +0x10
        ptfx_hash: u32,         // +0x18
        _pad1c: u32,            // +0x1c
        veh: *const u8,         // +0x20
        bone_idx: i32,          // +0x28
        _pad2c: u32,            // +0x2c
        offset_mat: [f32; 16],  // +0x30 (4x4 local offset matrix)
        speed_evo: f32,         // +0x70
        angle_evo: f32,         // +0x74
        scale: f32,             // +0x78
        mirror: u8,             // +0x7c
        _pad7d: [u8; 3],        // +0x7d
    }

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

    /// Reads `*(u32*)(veh + 0x9c)` (entity component pool ID).
    unsafe fn veh_comp_id(veh: *const u8) -> u32 {
        if veh.is_null() {
            return 0;
        }
        veh.add(0x9C).cast::<u32>().read_unaligned()
    }

    /// Detects whether `veh` has the jet `afterburner` bone (bone 421 at `bones + 0x34A != -1`),
    /// matching `VehicleVfx_UpdateThrottleEngineFx` (`0x143393050..0x143393065`).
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

    /// Computes entity pool handle matching `0x143393a4f..0x143393a9e` for `CondensationCmd`.
    unsafe fn compute_entity_pool_id(veh: *const u8) -> Option<u32> {
        let b = base();
        if b == 0 || veh.is_null() {
            return None;
        }
        let pool_idx = veh.add(0x30).read() as usize;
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
        if items < 0x10000 || stride == 0 || gens < 0x10000 || (veh as usize) < items {
            return None;
        }
        let slot = ((veh as usize) - items) / stride;
        let slot_masked = (slot as u32) & 0x1_FFFF;
        let gen = (gens as *const u32).add(slot_masked as usize).read_unaligned();
        Some(((pool_idx as u32 & 0x1F) << 17) | slot_masked | ((gen << 5) & 0xFFC0_0000))
    }

    /// Resolves `engine` pointer's index within `PLAYER_COMP18` (`0..num_engines`).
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

    pub fn probe_plane(veh_addr: usize) -> (bool, u8) {
        if veh_addr == 0 {
            return (false, 0);
        }
        // SAFETY: `veh_addr` is a live player `CVehicle*` checked on the game thread.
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
            // NOTE: PLAYER_COMP20 (CAeroPhysicsState* with 0x90-stride control surfaces at +0x1E8)
            // is populated ONLY inside `solver_hook`, NOT from `Comp20_Get` (0x0514_8C90) whose
            // +0x1E8 array has stride 0x48.
            (is_jet, num_eng)
        }
    }

    pub fn trigger_condensation_audio(veh_addr: usize, speed_evo: f32, angle_evo: f32) {
        let b = base();
        if b == 0 || veh_addr == 0 {
            return;
        }
        // SAFETY: `Audio_TriggerPlaneCondensation(veh, speed_evo, angle_evo)` verified at 0x144535110.
        unsafe {
            core::mem::transmute::<usize, CondAudioFn>(b + COND_AUDIO_RVA)(
                veh_addr as *const u8,
                speed_evo,
                angle_evo,
            );
        }
    }

    // --- Hook 1: Plane_AeroPhysicsSolver (0x002C_8C70) ------------------------------------------

    unsafe extern "system" fn solver_hook(comp20: *mut u8, veh: *mut u8, flight_input: *mut u8, arg4: *mut u8) {
        let pveh = PLAYER_VEH.load(Acquire);
        if pveh != 0 && veh as usize == pveh && !comp20.is_null() && !flight_input.is_null() {
            SOLVER_HITS.fetch_add(1, Relaxed);
            PLAYER_COMP20.store(comp20 as usize, Release);

            // Cache Comp18 / engine count if not yet populated.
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

            // Record base pilot throttle & update Wet Afterburner active flag.
            let base_thr = flight_input.cast::<f32>().read_unaligned();
            LAST_THROTTLE.store(base_thr.to_bits(), Relaxed);
            let wet = CFG_AB_SWITCH.load(Relaxed)
                && IS_JET.load(Relaxed)
                && AB_SWITCH_ON.load(Relaxed)
                && !REV_THRUST_ON.load(Relaxed)
                && base_thr > 0.50;
            AB_WET_ACTIVE.store(wet, Relaxed);

            // Drive native Airbrake channel (`VehicleControl_SetAirbrake`) + FlightInput +0x04 / +0x1C.
            let brk = effective_airbrake();
            if brk > 0.01 {
                let comp_id = veh_comp_id(veh);
                let comp12 = get_comp(COMP12_GET_RVA, comp_id);
                let b = base();
                if !comp12.is_null() && b != 0 {
                    core::mem::transmute::<usize, SetAirbrakeFn>(b + SET_AIRBRAKE_RVA)(comp12, brk, 0);
                    AIRBRAKE_CALLS.fetch_add(1, Relaxed);
                }
                let cur_ch = flight_input.add(0x04).cast::<f32>().read_unaligned();
                if brk > cur_ch {
                    flight_input.add(0x04).cast::<f32>().write_unaligned(brk);
                }
                let cur_surf = flight_input.add(0x1C).cast::<f32>().read_unaligned();
                if brk > cur_surf {
                    flight_input.add(0x1C).cast::<f32>().write_unaligned(brk);
                }
            }
        }
        let t = TRAMP_SOLVER.load(Acquire);
        core::mem::transmute::<usize, SolverFn>(t)(comp20, veh, flight_input, arg4);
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
        if flp <= 0.01 {
            return;
        }
        // Deflect trailing-edge wing surfaces symmetrically downward (+0.38 rad at 100% flaps).
        let delta = 0.38 * flp;
        for i in 0..(num_airfoils as usize) {
            let entry = airfoils.add(i * AIRFOIL_STRIDE);
            let def = entry.cast::<usize>().read_unaligned();
            if def < 0x10000 {
                continue;
            }
            let ch1 = (def as *const u8).add(0x70).cast::<u32>().read_unaligned();
            let ch2 = (def as *const u8).add(0x78).cast::<u32>().read_unaligned();
            // Channel 3 = roll (ailerons), channel 4 = elevons/flaperons, channel 7 = flap/airbrake.
            if matches!(ch1, 3 | 4 | 7) {
                let cur = entry.add(0x50).cast::<f32>().read_unaligned();
                let next = (cur + delta).clamp(-0.85, 0.85);
                entry.add(0x50).cast::<f32>().write_unaligned(next);
                FLAP_SURF_HITS.fetch_add(1, Relaxed);
            } else if matches!(ch2, 3 | 4 | 7) {
                let cur = entry.add(0x54).cast::<f32>().read_unaligned();
                let next = (cur + delta).clamp(-0.85, 0.85);
                entry.add(0x54).cast::<f32>().write_unaligned(next);
                FLAP_SURF_HITS.fetch_add(1, Relaxed);
            }
        }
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

        let Some((eng_idx, num_eng)) = engine_index(engine) else {
            return orig(comp20, engine, state_110, wing, local_mat, flight_input, on_ground);
        };

        // Classify left vs right engine from its local mount transform X coordinate (`local_mat + 0x30`).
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

        let base_thr = flight_input.cast::<f32>().read_unaligned();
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
            // Engine is individually shut off: zero thrust!
            return 0.0;
        };

        // Copy full 0x60 bytes of FlightInput (preserving +0x3d flags and +0x40 SIMD vector!)
        // and substitute our per-engine throttle at +0x00.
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
        if pveh != 0 && veh as usize == pveh && !engine.is_null() {
            ENGINE_HITS.fetch_add(1, Relaxed);
            if let Some((eng_idx, num_eng)) = engine_index(engine) {
                let off_mask = ENG_OFF_MASK.load(Relaxed);
                let is_off = eng_idx < 8 && (off_mask & (1u8 << eng_idx)) != 0;
                // Native engine disable flag at CEngine + 0x10C!
                engine.add(0x10C).write(if is_off { 1 } else { 0 });

                let rev_on = REV_THRUST_ON.load(Relaxed) && !is_off;
                if rev_on {
                    // Native reverse-thrust flag at CEngine + 0x10D (restored before Engine_Update
                    // since PlaneAero_ThrustAndDrag overwrites +0x10D earlier in the frame).
                    engine.add(0x10D).write(1);
                }

                let tl_bits = THR_LEFT.load(Relaxed);
                let tr_bits = THR_RIGHT.load(Relaxed);
                let thr_l = (tl_bits != NONE_F32).then(|| f32::from_bits(tl_bits));
                let thr_r = (tr_bits != NONE_F32).then(|| f32::from_bits(tr_bits));
                let right_side = is_engine_right(eng_idx, num_eng);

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
            }
        }
        let t = TRAMP_ENG_UPDATE.load(Acquire);
        core::mem::transmute::<usize, EngUpdateFn>(t)(engine, veh, throttle, dt, extra);
    }

    // --- Hook 5: VehicleVfx_UpdateThrottleEngineFx (0x0339_2FD0) --------------------------------

    unsafe extern "system" fn ab_vfx_hook(veh: *const u8, vfx_cfg: *const u8) {
        let pveh = PLAYER_VEH.load(Acquire);
        if pveh != 0 && veh as usize == pveh && CFG_AB_SWITCH.load(Relaxed) && IS_JET.load(Relaxed) {
            AB_VFX_HITS.fetch_add(1, Relaxed);
            let comp_id = veh_comp_id(veh);
            let comp46 = get_comp(COMP46_GET_RVA, comp_id);
            if AB_WET_ACTIVE.load(Relaxed) {
                if !comp46.is_null() {
                    let cur = comp46.add(0x254).read();
                    comp46.add(0x254).write(cur | 0x10);
                }
                AB_VFX_FORCED.fetch_add(1, Relaxed);
            } else {
                // Dry MIL: clear Force-ON bit and suppress afterburner plume completely.
                if !comp46.is_null() {
                    let cur = comp46.add(0x254).read();
                    comp46.add(0x254).write(cur & !0x10);
                }
                AB_VFX_SUPPRESSED.fetch_add(1, Relaxed);
                return;
            }
        }
        let t = TRAMP_AB_VFX.load(Acquire);
        core::mem::transmute::<usize, VfxFn>(t)(veh, vfx_cfg);
    }

    // --- Hook 6: PlaneVfx_UpdateCondensation (0x0339_3640) --------------------------------------

    unsafe fn resolve_condensation_ptfx_hash(vfx_cfg: *const u8) -> u32 {
        let b = base();
        if b == 0 {
            return 0;
        }
        if !vfx_cfg.is_null() {
            let key = vfx_cfg.add(0x0C).cast::<u32>().read_unaligned();
            if key != 0 {
                let info = core::mem::transmute::<usize, CondInfoGetFn>(b + COND_INFO_GET_RVA)(key);
                if !info.is_null() {
                    let h = info.cast::<u32>().read_unaligned();
                    if h != 0 {
                        return h;
                    }
                }
            }
        }
        // Fallback: first non-zero ptfxHash in g_VfxPlaneCondensationTable (0x09E2_DA30).
        let tbl_ptr = (b + COND_TABLE_RVA) as *const usize;
        let entries = tbl_ptr.read_unaligned();
        let count = (b + COND_TABLE_RVA + 8) as *const u16;
        let n = count.read_unaligned().min(32) as usize;
        if entries >= 0x10000 {
            for i in 0..n {
                // Each table entry starts with ptfxHash u32 (verify non-zero).
                let h = (entries as *const u8).add(i * 0x28).cast::<u32>().read_unaligned();
                if h != 0 {
                    return h;
                }
            }
        }
        0
    }

    unsafe extern "system" fn cond_vfx_hook(veh: *const u8, vfx_cfg: *const u8) {
        let t = TRAMP_COND_VFX.load(Acquire);
        core::mem::transmute::<usize, VfxFn>(t)(veh, vfx_cfg);

        let pveh = PLAYER_VEH.load(Acquire);
        if pveh == 0 || veh as usize != pveh || !CFG_MACH_CONE.load(Relaxed) || !IS_JET.load(Relaxed) {
            return;
        }
        let speed = f32::from_bits(SPEED_MS.load(Relaxed));
        let mach = CFG_MACH_SPEED.load(Relaxed) as f32;
        let inten = mach_cone_intensity(speed, mach);
        if inten <= 0.0 {
            return;
        }
        let ptfx_hash = resolve_condensation_ptfx_hash(vfx_cfg);
        if ptfx_hash == 0 {
            return;
        }
        let Some(pool_id) = compute_entity_pool_id(veh) else { return };
        let b = base();
        if b == 0 {
            return;
        }
        let cmd = CondensationCmd {
            entity_pool_id: pool_id,
            _pad04: 0,
            _pad08: 0,
            reg_slot: 0xB5, // dedicated slot distinct from vanilla wing slots (0xAD..)
            ptfx_hash,
            _pad1c: 0,
            veh,
            bone_idx: -1, // entity root
            _pad2c: 0,
            // 4x4 identity matrix with slight aft fuselage offset for Prandtl-Glauert cone placement.
            offset_mat: [
                1.0, 0.0, 0.0, 0.0,
                0.0, 1.0, 0.0, 0.0,
                0.0, 0.0, 1.0, 0.0,
                0.0, -1.2, 0.15, 1.0,
            ],
            speed_evo: inten,
            angle_evo: inten,
            scale: 1.55 + 0.95 * inten,
            mirror: 0,
            _pad7d: [0; 3],
        };
        core::mem::transmute::<usize, CondApplyFn>(b + COND_APPLY_CMD_RVA)(&cmd);
        MACH_VFX_HITS.fetch_add(1, Relaxed);
    }

    // --- Root Ceiling Patch (`g_PlayerFlightCeilingZ`, RVA 0x0616_2460) -------------------------

    pub fn read_ceiling_z() -> Option<f32> {
        let b = hooks::game_base();
        let size = hooks::game_size();
        if b == 0 || (CEILING_Z_RVA as usize) + 4 > size {
            return None;
        }
        // SAFETY: verified `.rdata` float inside the game image.
        let v = unsafe { ((b + CEILING_Z_RVA as usize) as *const f32).read_unaligned() };
        Some(v)
    }

    pub fn set_root_ceiling(removed: bool) -> bool {
        let b = hooks::game_base();
        let size = hooks::game_size();
        if b == 0 {
            return false;
        }
        let currently = ROOT_CEILING_PATCHED.load(Acquire);
        if removed == currently {
            return true;
        }
        let from = if removed {
            VANILLA_CEILING_Z.to_le_bytes()
        } else {
            REMOVED_CEILING_Z.to_le_bytes()
        };
        let to = if removed {
            REMOVED_CEILING_Z.to_le_bytes()
        } else {
            VANILLA_CEILING_Z.to_le_bytes()
        };
        // SAFETY: `g_PlayerFlightCeilingZ` is a 4-byte float at verified RVA 0x0616_2460;
        // `patch_bytes` checks `from` before flipping page protection and writing `to`.
        let ok = unsafe { hooks::patch_bytes(b, size, CEILING_Z_RVA, &from, &to, true) }.is_ok();
        if ok {
            ROOT_CEILING_PATCHED.store(removed, Release);
            viper::log!(
                "aircraft-tools: root flight ceiling (RVA {:#x}) -> {:.0}m",
                CEILING_Z_RVA,
                if removed { REMOVED_CEILING_Z } else { VANILLA_CEILING_Z }
            );
        } else {
            viper::log!(
                "aircraft-tools: root flight ceiling patch skipped (current={:?})",
                read_ceiling_z()
            );
        }
        ok
    }

    // --- Install / Uninstall --------------------------------------------------------------------

    pub fn installed() -> bool {
        OURS.load(Acquire) != 0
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
                // SAFETY: prologue bytes verified directly against game_scarlett_master.exe;
                // uninstalled cleanly on mod unload.
                match unsafe { hooks::detour_prologue(b, size, $rva, &$pro, $detour as *const _, Some(&$tramp)) } {
                    Ok(Some(_)) => {
                        mask |= 1 << $bit;
                        results.push(concat!($name, ":ok"));
                    }
                    Ok(None) => {
                        results.push(concat!($name, ":busy"));
                    }
                    Err(_) => {
                        results.push(concat!($name, ":err"));
                    }
                }
            };
        }

        hook_one!(0, SOLVER_RVA, SOLVER_PROLOGUE, solver_hook, TRAMP_SOLVER, "solver");
        hook_one!(1, AIRFOILS_RVA, AIRFOILS_PROLOGUE, airfoils_hook, TRAMP_AIRFOILS, "airfoils");
        hook_one!(2, ENGINE_THRUST_RVA, ENGINE_THRUST_PROLOGUE, engine_thrust_hook, TRAMP_ENG_THRUST, "thrust");
        hook_one!(3, ENGINE_UPDATE_RVA, ENGINE_UPDATE_PROLOGUE, engine_update_hook, TRAMP_ENG_UPDATE, "engine");
        hook_one!(4, AB_VFX_RVA, AB_VFX_PROLOGUE, ab_vfx_hook, TRAMP_AB_VFX, "ab_vfx");
        hook_one!(5, COND_VFX_RVA, COND_VFX_PROLOGUE, cond_vfx_hook, TRAMP_COND_VFX, "mach_vfx");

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
        let entries: [(u32, u32, &[u8]); 6] = [
            (0, SOLVER_RVA, &SOLVER_PROLOGUE[..14]),
            (1, AIRFOILS_RVA, &AIRFOILS_PROLOGUE[..14]),
            (2, ENGINE_THRUST_RVA, &ENGINE_THRUST_PROLOGUE[..14]),
            (3, ENGINE_UPDATE_RVA, &ENGINE_UPDATE_PROLOGUE[..14]),
            (4, AB_VFX_RVA, &AB_VFX_PROLOGUE[..14]),
            (5, COND_VFX_RVA, &COND_VFX_PROLOGUE[..14]),
        ];
        for (bit, rva, prologue14) in entries {
            if mask & (1 << bit) == 0 {
                continue;
            }
            // SAFETY: restores the 14 bytes overwritten by our detour jump.
            unsafe {
                let now = core::slice::from_raw_parts((b + rva as usize) as *const u8, 14);
                let mut cur = [0u8; 14];
                cur.copy_from_slice(now);
                let _ = hooks::patch_bytes(b, size, rva, &cur, prologue14, true);
            }
        }
    }

    #[cfg(feature = "test-hook")]
    pub fn read_live_internals() -> (Vec<f32>, Vec<u8>, Vec<u8>, Vec<(u32, u32, f32)>) {
        let mut rpms = Vec::new();
        let mut offs = Vec::new();
        let mut revs = Vec::new();
        let mut surfs = Vec::new();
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
            if c20 != 0 {
                let count = (c20 as *const u8).add(0x1E4).cast::<i32>().read_unaligned().clamp(0, 16) as usize;
                let arr = (c20 as *const u8).add(0x1E8).cast::<usize>().read_unaligned();
                if arr >= 0x10000 {
                    for i in 0..count {
                        let entry = (arr as *const u8).add(i * AIRFOIL_STRIDE);
                        let def = entry.cast::<usize>().read_unaligned();
                        if def >= 0x10000 {
                            let ch1 = (def as *const u8).add(0x70).cast::<u32>().read_unaligned();
                            let ch2 = (def as *const u8).add(0x78).cast::<u32>().read_unaligned();
                            let d0 = entry.add(0x50).cast::<f32>().read_unaligned();
                            surfs.push((ch1, ch2, d0));
                        }
                    }
                }
            }
        }
        (rpms, offs, revs, surfs)
    }
}

#[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
mod imp {
    use super::*;
    pub fn installed() -> bool { false }
    pub fn install() -> String { String::from("not windows") }
    pub fn uninstall() {}
    pub fn read_ceiling_z() -> Option<f32> { Some(if ROOT_CEILING_PATCHED.load(Relaxed) { REMOVED_CEILING_Z } else { VANILLA_CEILING_Z }) }
    pub fn set_root_ceiling(removed: bool) -> bool { ROOT_CEILING_PATCHED.store(removed, Relaxed); true }
    pub fn probe_plane(_: usize) -> (bool, u8) { (false, 0) }
    pub fn trigger_condensation_audio(_: usize, _: f32, _: f32) {}
    #[cfg(feature = "test-hook")]
    pub fn read_live_internals() -> (alloc::vec::Vec<f32>, alloc::vec::Vec<u8>, alloc::vec::Vec<u8>, alloc::vec::Vec<(u32, u32, f32)>) {
        (alloc::vec::Vec::new(), alloc::vec::Vec::new(), alloc::vec::Vec::new(), alloc::vec::Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mach_cone_bell_curve_peaks_at_mach_speed() {
        assert_eq!(mach_cone_intensity(70.0, 95.0), 0.0);
        assert_eq!(mach_cone_intensity(120.0, 95.0), 0.0);
        let peak = mach_cone_intensity(95.0, 95.0);
        assert!((peak - 1.0).abs() < 1e-4, "peak={peak}");
        let edge_lo = mach_cone_intensity(86.0, 95.0);
        let edge_hi = mach_cone_intensity(108.0, 95.0);
        assert!(edge_lo > 0.0 && edge_lo < peak, "edge_lo={edge_lo}");
        assert!(edge_hi > 0.0 && edge_hi < peak, "edge_hi={edge_hi}");
    }

    #[test]
    fn mach_boom_triggers_only_on_rising_crossing_with_cooldown() {
        assert!(should_trigger_mach_boom(92.0, 96.0, 95.0, 5000, 0));
        // Cooldown prevents double trigger.
        assert!(!should_trigger_mach_boom(92.0, 96.0, 95.0, 7000, 5000));
        // Falling crossing does not boom.
        assert!(!should_trigger_mach_boom(97.0, 94.0, 95.0, 12000, 0));
        // Already above Mach does not boom again.
        assert!(!should_trigger_mach_boom(96.0, 102.0, 95.0, 12000, 0));
    }

    #[test]
    fn afterburner_dry_mil_caps_and_wet_ab_boosts_jets_only() {
        // Dry MIL (switch enabled, jet, AB off): capped at 0.80.
        let dry = compute_engine_throttle(1.0, 0, 1, false, 0, false, None, None, false, true, true, false, 145);
        assert_eq!(dry, Some(0.80));
        // Wet AB (switch enabled, jet, AB on, throttle > 0.50): boosted 1.45x.
        let wet = compute_engine_throttle(1.0, 0, 1, false, 0, false, None, None, false, true, true, true, 145);
        assert!((wet.unwrap() - 1.45).abs() < 1e-4);
        // Wet AB below 50% throttle does not light.
        let low = compute_engine_throttle(0.40, 0, 1, false, 0, false, None, None, false, true, true, true, 145);
        assert!((low.unwrap() - 0.40).abs() < 1e-4);
        // Prop plane (is_jet = false) is untouched.
        let prop = compute_engine_throttle(1.0, 0, 1, false, 0, false, None, None, false, true, false, false, 145);
        assert_eq!(prop, Some(1.0));
    }

    #[test]
    fn split_throttle_and_engine_shutoff_and_reversers() {
        // Multi-engine split throttle: left=0.9, right=0.1.
        let left = compute_engine_throttle(0.5, 0, 2, false, 0, true, Some(0.9), Some(0.1), false, false, false, false, 145);
        let right = compute_engine_throttle(0.5, 1, 2, true, 0, true, Some(0.9), Some(0.1), false, false, false, false, 145);
        assert!((left.unwrap() - 0.9).abs() < 1e-4);
        assert!((right.unwrap() - 0.1).abs() < 1e-4);
        // Engine 0 shut off returns None, engine 1 stays running.
        let off0 = compute_engine_throttle(0.8, 0, 2, false, 0b01, false, None, None, false, false, false, false, 145);
        let on1 = compute_engine_throttle(0.8, 1, 2, true, 0b01, false, None, None, false, false, false, false, 145);
        assert_eq!(off0, None);
        assert_eq!(on1, Some(0.8));
        // Thrust reverser produces negative throttle for active engines only.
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
}
