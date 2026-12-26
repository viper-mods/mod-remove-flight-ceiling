//! Flight Ceiling & Altitude HUD: lifts the ~850 m aircraft ceiling (lift decay, engine stall,
//! downward clamp) and shows a live MSL / AGL / V/S altitude readout.

use alloc::format;
use alloc::rc::Rc;
use core::cell::RefCell;

use viper::commands::Args;
use viper::controls::{self, Control};
use viper::{Flow, Game, Result, ScriptHandle, Vec3};

use crate::{current_vehicle, hud_panel, inject, systems, State};

// Verified GTA VI native hashes.
const HASH_GET_ENTITY_HEIGHT_ABOVE_GROUND: u64 = 0x5F709C16F2C4A451; // (Entity, BOOL) -> float
const HASH_ENABLE_STALL_WARNING_SOUNDS: u64 = 0x9808304D3EA6F829; // (Vehicle, BOOL) -> void
const HASH_SET_VEHICLE_MAX_SPEED: u64 = 0xD264EE6C33562751; // (Vehicle, float) -> void
const HASH_SET_ENTITY_MAX_SPEED: u64 = 0x92685101D5F8B3BF; // (Entity, float) -> void
const HASH_SET_VEHICLE_ENGINE_ON: u64 = 0x3465D18749B305EB; // (Vehicle, BOOL, BOOL, BOOL) -> void
const HASH_SET_VEHICLE_ENGINE_HEALTH: u64 = 0x74B9AB107423A466; // (Vehicle, float) -> void
const HASH_GET_VEHICLE_ENGINE_HEALTH: u64 = 0xBC4DDF7E6F240053; // (Vehicle) -> float
const HASH_SET_VEHICLE_UNDRIVEABLE: u64 = 0x8EC5D56B9177B454; // (Vehicle, BOOL) -> void

// Controls used to read pilot climb / throttle intent above the vanilla ceiling.
const CTRL_FLY_THROTTLE_UP: Control = Control::named("INPUT_VEH_FLY_THROTTLE_UP");
const CTRL_FLY_PITCH_UD: Control = Control::named("INPUT_VEH_FLY_PITCH_UD");
const CTRL_VEH_ACCELERATE: Control = Control::named("INPUT_VEH_ACCELERATE");
const CTRL_VEH_HANDBRAKE: Control = Control::named("INPUT_VEH_HANDBRAKE");

// Altitude thresholds (metres). Vanilla ceiling starts cutting lift / stalling around 800-850m.
const CEILING_GUARD_Z: f32 = 700.0;
const VANILLA_CEILING_Z: f32 = 850.0;
const MAX_SAFE_SPEED: f32 = 285.0;

const PHYSICS_TICK_MS: u64 = 16;
const HUD_TICK_MS: u64 = 50;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ClimbBoost {
    Normal = 0,
    Fast = 1,
    Stratosphere = 2,
}

impl ClimbBoost {
    pub fn from_i64(v: i64) -> Self {
        match v {
            1 => Self::Fast,
            2 => Self::Stratosphere,
            _ => Self::Normal,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Normal => Self::Fast,
            Self::Fast => Self::Stratosphere,
            Self::Stratosphere => Self::Normal,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal (1x)",
            Self::Fast => "Fast (2x)",
            Self::Stratosphere => "Stratosphere (3x)",
        }
    }

    fn multiplier(self) -> f32 {
        match self {
            Self::Normal => 1.0,
            Self::Fast => 2.0,
            Self::Stratosphere => 3.0,
        }
    }
}

// ---------------------------------------------------------------------------
// Native helpers
// ---------------------------------------------------------------------------

fn native_height_above_ground(g: &Game<'_>, h: ScriptHandle) -> Option<f32> {
    let mut a = Args::new();
    a.handle(h).bool(true);
    // SAFETY: ENTITY::GET_ENTITY_HEIGHT_ABOVE_GROUND(Entity, BOOL) -> float
    unsafe { g.call_by_hash(HASH_GET_ENTITY_HEIGHT_ABOVE_GROUND, &a, 1) }.map(|r| r.f32())
}

fn native_enable_stall_warning(g: &Game<'_>, h: ScriptHandle, enable: bool) {
    let mut a = Args::new();
    a.handle(h).bool(enable);
    // SAFETY: AUDIO::ENABLE_STALL_WARNING_SOUNDS(Vehicle, BOOL) -> void
    let _ = unsafe { g.call_by_hash(HASH_ENABLE_STALL_WARNING_SOUNDS, &a, 0) };
}

/// Turns the stall warning back on for the player's current vehicle.
pub fn restore_stall_warning(g: &Game<'_>) {
    if let Some(h) = current_vehicle(g).and_then(|v| v.handle().ok()) {
        native_enable_stall_warning(g, h, true);
    }
}

fn native_uncap_speed(g: &Game<'_>, h: ScriptHandle) {
    let mut a = Args::new();
    a.handle(h).f32(300.0);
    // SAFETY: VEHICLE::SET_VEHICLE_MAX_SPEED(Vehicle, float) -> void
    let _ = unsafe { g.call_by_hash(HASH_SET_VEHICLE_MAX_SPEED, &a, 0) };

    let mut b = Args::new();
    b.handle(h).f32(300.0);
    // SAFETY: ENTITY::SET_ENTITY_MAX_SPEED(Entity, float) -> void
    let _ = unsafe { g.call_by_hash(HASH_SET_ENTITY_MAX_SPEED, &b, 0) };
}

fn native_keep_engine_alive(g: &Game<'_>, h: ScriptHandle) {
    let mut a = Args::new();
    a.handle(h).bool(false);
    // SAFETY: VEHICLE::SET_VEHICLE_UNDRIVEABLE(Vehicle, BOOL) -> void
    let _ = unsafe { g.call_by_hash(HASH_SET_VEHICLE_UNDRIVEABLE, &a, 0) };

    let mut b = Args::new();
    b.handle(h).bool(true).bool(true).bool(false);
    // SAFETY: VEHICLE::SET_VEHICLE_ENGINE_ON(Vehicle, BOOL, BOOL, BOOL) -> void
    let _ = unsafe { g.call_by_hash(HASH_SET_VEHICLE_ENGINE_ON, &b, 0) };

    // Prevent altitude stall damage from degrading engine health below 900.
    let mut c = Args::new();
    c.handle(h);
    // SAFETY: VEHICLE::GET_VEHICLE_ENGINE_HEALTH(Vehicle) -> float
    if let Some(res) = unsafe { g.call_by_hash(HASH_GET_VEHICLE_ENGINE_HEALTH, &c, 1) } {
        let hp = res.f32();
        if hp.is_finite() && hp < 900.0 {
            let mut d = Args::new();
            d.handle(h).f32(1000.0);
            // SAFETY: VEHICLE::SET_VEHICLE_ENGINE_HEALTH(Vehicle, float) -> void
            let _ = unsafe { g.call_by_hash(HASH_SET_VEHICLE_ENGINE_HEALTH, &d, 0) };
        }
    }
}

fn clamp_velocity(v: Vec3) -> Vec3 {
    let len = v.length();
    if len > MAX_SAFE_SPEED && len.is_finite() {
        let inv = MAX_SAFE_SPEED / len;
        Vec3::new(v.x * inv, v.y * inv, v.z * inv)
    } else {
        v
    }
}

// ---------------------------------------------------------------------------
// Ceiling bypass & altitude HUD loops
// ---------------------------------------------------------------------------

fn physics_tick(g: &Game<'_>, state: &Rc<RefCell<State>>) -> Result<Flow> {
    let (ceiling_active, silence_stall, boost) = {
        let st = state.borrow();
        (
            st.flight_enabled && st.ceiling_removed,
            st.silence_stall,
            st.climb_boost,
        )
    };

    let Some(veh) = current_vehicle(g) else {
        return Ok(Flow::Continue);
    };

    // Always run 16 ms Flight Systems physics step (Wet AB boost, Airbrake drag, Flaps lift/drag,
    // Thrust Reversers, Mach cone speed tracking) whenever piloting a plane.
    systems::physics_step(g, &veh);

    // Uncap vehicle/entity max speed at ANY altitude while piloting a jet so Wet Afterburner
    // can smoothly accelerate past Mach 1.5 (120-165 m/s) even at sea level!
    if systems::is_jet_active() || systems::wet_ab_active() {
        if let Ok(h) = veh.handle() {
            native_uncap_speed(g, h);
        }
    }

    if !ceiling_active {
        return Ok(Flow::Continue);
    }
    let Ok(pos) = veh.position() else {
        return Ok(Flow::Continue);
    };
    if pos.z < CEILING_GUARD_Z {
        return Ok(Flow::Continue);
    }

    if let Ok(h) = veh.handle() {
        if !systems::engine_master_off() {
            native_keep_engine_alive(g, h);
        }
        native_uncap_speed(g, h);
        if silence_stall {
            native_enable_stall_warning(g, h, false);
        }
    }

    // When our root flight-ceiling detours (`ceil_dens` returning -1.0f + `ceil_z` returning
    // 100,000m) are active, GTA VI's native aerodynamics fly cleanly past 700m without ceiling
    // lockouts. Above 1,200m, GTA VI's atmosphere still gradually thins lift/thrust (topping out
    // a Lazer around ~1,900m). Apply smooth high-altitude thrust & wing-lift compensation strictly
    // along the aircraft's nose (`fwd`) & lift (`up`) vectors ONLY when actively throttled and
    // NOT pitching nose-down — never forcing artificial `vel.z > 0` against pilot pitch inputs!
    let root_bypass_active = systems::root_ceiling_active();
    if root_bypass_active && boost == ClimbBoost::Normal && pos.z < 1_000.0 {
        return Ok(Flow::Continue);
    }

    let Ok(mut vel) = veh.velocity() else {
        return Ok(Flow::Continue);
    };
    let Ok([_right, fwd, up]) = veh.basis() else {
        return Ok(Flow::Continue);
    };

    let throttle = controls::value(g, CTRL_FLY_THROTTLE_UP)
        .max(controls::value(g, CTRL_VEH_ACCELERATE))
        .max(systems::pilot_throttle())
        .max(if controls::pressed(g, controls::JUMP) {
            1.0
        } else {
            0.0
        })
        .clamp(0.0, 1.0);
    let pitch_input = controls::value(g, CTRL_FLY_PITCH_UD);
    let handbrake = controls::pressed(g, CTRL_VEH_HANDBRAKE);

    let zone_factor =
        ((pos.z - CEILING_GUARD_Z) / (VANILLA_CEILING_Z - CEILING_GUARD_Z)).clamp(0.2, 1.0);
    let mult = boost.multiplier();

    let mut adjusted = false;
    if root_bypass_active {
        // High-altitude thin-air restoration (1,000m+) + optional Fast (2x) / Stratosphere (3x):
        // GTA VI's atmospheric density thins lift & thrust steeply approaching ~1,900m; restore
        // sea-level forward thrust & upright wing lift smoothly along `fwd` + `up` so jets climb
        // effortlessly past 1,900m -> 10,000m+ while keeping instant nose-down dive authority!
        let alt_factor = ((pos.z - 1_000.0) / 800.0).clamp(0.0, 1.0);
        let extra = (mult - 1.0).max(0.0);
        let spd = vel.length();
        let speed_headroom = (1.0 - (spd / 225.0).clamp(0.0, 1.0)).max(0.12);
        let climbing_or_level = fwd.z > -0.10 && pitch_input <= 0.25;
        if climbing_or_level && throttle > 0.15 && (alt_factor > 0.01 || extra > 0.0) {
            let fwd_boost = ((1.25 * alt_factor + 0.55 * extra) * throttle * speed_headroom).min(3.2);
            let lift_up = (0.62 * alt_factor * throttle * up.z.max(0.0)).min(0.85);
            vel.x += fwd.x * fwd_boost + up.x * lift_up;
            vel.y += fwd.y * fwd_boost + up.y * lift_up;
            vel.z += fwd.z * fwd_boost + up.z * lift_up;
            adjusted = true;
        }
    } else if throttle > 0.05 || fwd.z > 0.05 || handbrake {
        let climb_drive =
            (throttle * 0.7 + fwd.z.max(0.0) * 0.8 + if handbrake { 0.4 } else { 0.0 })
                .clamp(0.0, 1.5);
        let lift_z = (1.65 * climb_drive * zone_factor * mult).min(8.5);
        let fwd_thrust = (0.75 * throttle * zone_factor * mult).min(4.5);

        vel.x += fwd.x * fwd_thrust;
        vel.y += fwd.y * fwd_thrust;
        vel.z += lift_z + fwd.z * fwd_thrust + up.z.max(0.0) * (0.45 * zone_factor);

        if (fwd.z > 0.08 || pitch_input < -0.15) && vel.z < 12.0 * mult {
            vel.z = (vel.z + 2.5 * mult).min(45.0 * mult);
        }
        adjusted = true;
    } else if pos.z >= VANILLA_CEILING_Z - 25.0 && vel.z < -2.0 && fwd.z >= -0.15 {
        vel.z += 1.2 * zone_factor;
        adjusted = true;
    }

    if adjusted {
        let _ = veh.set_velocity(clamp_velocity(vel));
    }

    Ok(Flow::Continue)
}

/// Clears the Scaleform Instrument Panel HUD (and any legacy help text).
pub fn hide_hud(g: &Game<'_>, st: &mut State) {
    hud_panel::hide();
    if st.hud_shown {
        let _ = g.clear_help_text();
        st.hud_shown = false;
        st.last_hud_text.clear();
    }
}

fn hud_tick(g: &Game<'_>, state: &Rc<RefCell<State>>) -> Result<Flow> {
    let (hud_enabled, veh_only, ceiling_removed, hud_pos, mach_speed_ms, ab_switch_cfg) = {
        let st = state.borrow();
        let fcfg = st.flyer.borrow();
        (
            st.flight_enabled && st.hud_enabled,
            st.hud_vehicle_only,
            st.ceiling_removed,
            st.hud_pos,
            fcfg.cfg.sys_mach_speed,
            fcfg.cfg.sys_ab_switch,
        )
    };
    if !hud_enabled {
        hide_hud(g, &mut state.borrow_mut());
        return Ok(Flow::Stop);
    }

    let veh = current_vehicle(g);
    let in_aircraft = veh
        .as_ref()
        .and_then(|v| inject::vehicle_type(v.entity().address()))
        .map(inject::is_aircraft_type)
        .unwrap_or(false);
    // NEVER show the Aircraft Instrument Panel in ground cars/bikes/boats (avoids overlapping
    // Manual Transmission's tachometer). When `Aircraft Only` is ON (default), also hide on foot.
    let in_ground_vehicle = veh.is_some() && !in_aircraft;
    if in_ground_vehicle || (veh_only && !in_aircraft) {
        hide_hud(g, &mut state.borrow_mut());
        return Ok(Flow::Continue);
    }

    let Some(me) = g.player().ok() else {
        return Ok(Flow::Continue);
    };
    let (pos, vel, handle) = if let Some(v) = veh.as_ref() {
        let Ok(p) = v.position() else { return Ok(Flow::Continue); };
        (p, v.velocity().unwrap_or(Vec3::ZERO), v.handle().ok())
    } else {
        let Ok(p) = me.position() else { return Ok(Flow::Continue); };
        (p, me.velocity().unwrap_or(Vec3::ZERO), me.handle().ok())
    };

    let msl = pos.z;
    let agl = handle
        .and_then(|h| native_height_above_ground(g, h))
        .filter(|v| v.is_finite())
        .unwrap_or(msl);

    let (engines, engine_count) = systems::engine_hud_telemetry();
    let data = hud_panel::HudData {
        speed_ms: vel.length(),
        alt_msl: msl,
        alt_agl: agl,
        vs_ms: vel.z,
        ceiling_removed,
        mach_speed_ms,
        ab_switch_cfg,
        sys: systems::status(),
        engines,
        engine_count,
    };
    hud_panel::update(g.now_ms(), hud_pos, &data);
    Ok(Flow::Continue)
}

/// Starts or stops the physics and HUD loops to match the settings, and syncs the root
/// `g_PlayerFlightCeilingZ` (`RVA 0x0616_2460`) patch.
pub fn sync_tasks(g: &Game<'_>, state: &Rc<RefCell<State>>) {
    let (want_ceiling, want_hud, old_phys, old_hud) = {
        let mut st = state.borrow_mut();
        let active = st.flight_enabled;
        (
            active && st.ceiling_removed,
            active && st.hud_enabled,
            st.physics_task.take(),
            st.hud_task.take(),
        )
    };
    if let Some(id) = old_phys {
        g.cancel(id);
    }
    if let Some(id) = old_hud {
        g.cancel(id);
    }

    // Apply or restore the root flight ceiling constant (`700.0f` <-> `100_000.0f`).
    let _ = systems::set_root_ceiling(want_ceiling);
    if !want_ceiling {
        restore_stall_warning(g);
    }

    // Always keep the 16 ms physics loop alive for Flight Systems (and ceiling boost when active).
    let s = Rc::clone(state);
    let id = g.every(PHYSICS_TICK_MS, move |g| physics_tick(g, &s));
    state.borrow_mut().physics_task = Some(id);

    if want_hud {
        let s = Rc::clone(state);
        let id = g.every(HUD_TICK_MS, move |g| hud_tick(g, &s));
        state.borrow_mut().hud_task = Some(id);
    } else {
        hide_hud(g, &mut state.borrow_mut());
    }
}

/// Lifts the current vehicle 500 m straight up.
pub fn boost_altitude_500m(g: &Game<'_>) -> Result<()> {
    if let Some(veh) = current_vehicle(g) {
        let pos = veh.position()?;
        let target = Vec3::new(pos.x, pos.y, pos.z + 500.0);
        veh.set_position(target)?;
        if let Ok(h) = veh.handle() {
            native_keep_engine_alive(g, h);
        }
        let _ = g.notify(&format!("Boosted aircraft to {:.0}m MSL", target.z));
    } else {
        let _ = g.notify("Enter an aircraft or vehicle first");
    }
    Ok(())
}
