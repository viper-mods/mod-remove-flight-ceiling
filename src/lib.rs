//! Remove Flight Ceiling (`remove-flight-ceiling` v0.1.0) for GTA VI (VIper).
//!
//! Removes the aircraft altitude ceiling so planes and helicopters can climb past
//! GTA VI's ~850m ceiling without engine stalls, stall warning spam, or downward
//! ceiling clamping, and provides a live MSL / AGL / V/S altitude HUD readout.
//!
//! Default keys (all rebindable in VIper's Key Bindings tab or
//! `mods/viper_remove_flight_ceiling.toml`):
//! - **F10**: Open the Remove Flight Ceiling menu
//! - `toggle_flight_ceiling` (unbound by default): Toggle ceiling removal
//! - `toggle_altitude_hud` (unbound by default): Toggle altitude HUD readout

#![no_std]

extern crate alloc;

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

use viper::commands::Args;
use viper::controls::{self, Control};
use viper::menu::{Event, Menu, MenuHandler, Page, Row};
use viper::{Flow, Game, Key, Mod, Result, ScriptHandle, TaskId, Vec3, Vehicle};

viper::register!(register);

// ---------------------------------------------------------------------------
// Verified GTA VI native hashes (verified in game_scarlett_master.exe / natives.json)
// ---------------------------------------------------------------------------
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
const HUD_TICK_MS: u64 = 250;

const PAGE_MAIN: u32 = 0;

const ROW_TOGGLE_CEILING: usize = 0;
const ROW_TOGGLE_HUD: usize = 1;
const ROW_HUD_VEHICLE_ONLY: usize = 2;
const ROW_SILENCE_STALL: usize = 3;
const ROW_CLIMB_BOOST: usize = 4;
const ROW_BOOST_500M: usize = 5;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ClimbBoost {
    Normal = 0,
    Fast = 1,
    Stratosphere = 2,
}

impl ClimbBoost {
    fn from_i64(v: i64) -> Self {
        match v {
            1 => Self::Fast,
            2 => Self::Stratosphere,
            _ => Self::Normal,
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Normal => Self::Fast,
            Self::Fast => Self::Stratosphere,
            Self::Stratosphere => Self::Normal,
        }
    }

    fn label(self) -> &'static str {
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

struct State {
    ceiling_removed: bool,
    hud_enabled: bool,
    hud_vehicle_only: bool,
    silence_stall: bool,
    climb_boost: ClimbBoost,
    physics_task: Option<TaskId>,
    hud_task: Option<TaskId>,
    last_hud_text: String,
    hud_ticks: u32,
    hud_shown: bool,
}

impl State {
    fn new() -> Self {
        Self {
            ceiling_removed: true,
            hud_enabled: true,
            hud_vehicle_only: true,
            silence_stall: true,
            climb_boost: ClimbBoost::Normal,
            physics_task: None,
            hud_task: None,
            last_hud_text: String::new(),
            hud_ticks: 0,
            hud_shown: false,
        }
    }

    fn load(&mut self, g: &Game<'_>) {
        let s = g.store();
        self.ceiling_removed = s.get_bool("flight_ceiling.enabled").unwrap_or(true);
        self.hud_enabled = s.get_bool("flight_ceiling.hud").unwrap_or(true);
        self.hud_vehicle_only = s.get_bool("flight_ceiling.hud_veh_only").unwrap_or(true);
        self.silence_stall = s.get_bool("flight_ceiling.silence_stall").unwrap_or(true);
        self.climb_boost = ClimbBoost::from_i64(s.get_i64("flight_ceiling.boost").unwrap_or(0));
    }

    fn save(&self, g: &Game<'_>) {
        let s = g.store();
        let _ = s.set("flight_ceiling.enabled", self.ceiling_removed);
        let _ = s.set("flight_ceiling.hud", self.hud_enabled);
        let _ = s.set("flight_ceiling.hud_veh_only", self.hud_vehicle_only);
        let _ = s.set("flight_ceiling.silence_stall", self.silence_stall);
        let _ = s.set("flight_ceiling.boost", self.climb_boost as i64);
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
    let len_sq = v.x * v.x + v.y * v.y + v.z * v.z;
    if len_sq > MAX_SAFE_SPEED * MAX_SAFE_SPEED && len_sq.is_finite() {
        let inv = MAX_SAFE_SPEED / sqrt_f32(len_sq);
        Vec3::new(v.x * inv, v.y * inv, v.z * inv)
    } else {
        v
    }
}

fn sqrt_f32(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut g = x;
    let mut i = 0;
    while i < 8 {
        g = 0.5 * (g + x / g);
        i += 1;
    }
    g
}

// ---------------------------------------------------------------------------
// Core physics bypass & altitude HUD loops
// ---------------------------------------------------------------------------

fn physics_tick(g: &Game<'_>, state: &Rc<RefCell<State>>) -> Result<Flow> {
    let (enabled, silence_stall, boost) = {
        let st = state.borrow();
        (st.ceiling_removed, st.silence_stall, st.climb_boost)
    };
    if !enabled {
        return Ok(Flow::Stop);
    }

    let Ok(me) = g.player() else {
        return Ok(Flow::Continue);
    };
    let Ok(Some(veh)) = me.vehicle() else {
        return Ok(Flow::Continue);
    };
    let Ok(pos) = veh.position() else {
        return Ok(Flow::Continue);
    };

    if pos.z < CEILING_GUARD_Z {
        return Ok(Flow::Continue);
    }

    if let Ok(h) = veh.handle() {
        native_keep_engine_alive(g, h);
        native_uncap_speed(g, h);
        if silence_stall {
            native_enable_stall_warning(g, h, false);
        }
    }

    // Above 700m (and especially past the ~850m vanilla ceiling), counter the game's
    // lift decay and downward ceiling clamping while respecting pilot throttle/pitch.
    let Ok(mut vel) = veh.velocity() else {
        return Ok(Flow::Continue);
    };
    let Ok([_right, fwd, up]) = veh.basis() else {
        return Ok(Flow::Continue);
    };

    let throttle = controls::value(g, CTRL_FLY_THROTTLE_UP)
        .max(controls::value(g, CTRL_VEH_ACCELERATE))
        .max(if controls::pressed(g, controls::JUMP) { 1.0 } else { 0.0 })
        .clamp(0.0, 1.0);
    let pitch_input = controls::value(g, CTRL_FLY_PITCH_UD);
    let handbrake = controls::pressed(g, CTRL_VEH_HANDBRAKE);

    // Ramp compensation smoothly from 700m -> 850m+ so flying feels completely natural.
    let zone_factor = ((pos.z - CEILING_GUARD_Z) / (VANILLA_CEILING_Z - CEILING_GUARD_Z)).clamp(0.2, 1.0);
    let mult = boost.multiplier();

    let mut adjusted = false;

    // 1. Counteract forced nose-down/sink ceiling push when aircraft is upright and throttled.
    if throttle > 0.05 || fwd.z > 0.05 || handbrake {
        let climb_drive = (throttle * 0.7 + fwd.z.max(0.0) * 0.8 + if handbrake { 0.4 } else { 0.0 })
            .clamp(0.0, 1.5);
        // Apply upward lift along world Z and aircraft up/forward vectors to defeat ceiling drag.
        let lift_z = (1.65 * climb_drive * zone_factor * mult).min(8.5);
        let fwd_thrust = (0.75 * throttle * zone_factor * mult).min(4.5);

        vel.x += fwd.x * fwd_thrust;
        vel.y += fwd.y * fwd_thrust;
        vel.z += lift_z + fwd.z * fwd_thrust + up.z.max(0.0) * (0.45 * zone_factor);

        // If the game's ceiling limiter tried to clamp vertical velocity negative while climbing,
        // restore a clean positive climb rate.
        if (fwd.z > 0.08 || throttle > 0.45 || pitch_input < -0.15) && vel.z < 12.0 * mult {
            vel.z = (vel.z + 2.5 * mult).min(45.0 * mult);
        }
        adjusted = true;
    } else if pos.z >= VANILLA_CEILING_Z - 25.0 && vel.z < -2.0 && fwd.z >= -0.15 {
        // Level flight above the ceiling: prevent sudden artificial gravity drop when cruising.
        vel.z += 1.2 * zone_factor;
        adjusted = true;
    }

    if adjusted {
        let clamped = clamp_velocity(vel);
        let _ = veh.set_velocity(clamped);
    }

    Ok(Flow::Continue)
}

fn format_altitude_hud(g: &Game<'_>, veh: Option<&Vehicle<'_>>, ceiling_removed: bool) -> Option<String> {
    let me = g.player().ok()?;
    let (pos, vel, handle) = if let Some(v) = veh {
        (v.position().ok()?, v.velocity().unwrap_or(Vec3::ZERO), v.handle().ok())
    } else {
        (me.position().ok()?, me.velocity().unwrap_or(Vec3::ZERO), me.handle().ok())
    };

    let msl = pos.z;
    let agl = handle
        .and_then(|h| native_height_above_ground(g, h))
        .filter(|v| v.is_finite())
        .unwrap_or(msl);
    let vs = vel.z;
    let spd = sqrt_f32(vel.x * vel.x + vel.y * vel.y + vel.z * vel.z) * 3.6; // km/h

    let msl_i = msl as i32;
    let agl_i = agl as i32;
    let vs_i = vs as i32;
    let spd_i = spd as i32;
    let status = if ceiling_removed { "OFF" } else { "VANILLA" };

    Some(format!(
        "ALT: {msl_i}m MSL ({agl_i}m AGL) | V/S: {vs_i:+} m/s | {spd_i} km/h | CEILING: {status}"
    ))
}

fn hud_tick(g: &Game<'_>, state: &Rc<RefCell<State>>) -> Result<Flow> {
    let (hud_enabled, veh_only, ceiling_removed) = {
        let st = state.borrow();
        (st.hud_enabled, st.hud_vehicle_only, st.ceiling_removed)
    };
    if !hud_enabled {
        let mut st = state.borrow_mut();
        if st.hud_shown {
            let _ = g.clear_help_text();
            st.hud_shown = false;
            st.last_hud_text.clear();
        }
        return Ok(Flow::Stop);
    }

    let me = g.player().ok();
    let veh = me.as_ref().and_then(|p| p.vehicle().ok().flatten());
    if veh_only && veh.is_none() {
        let mut st = state.borrow_mut();
        if st.hud_shown {
            let _ = g.clear_help_text();
            st.hud_shown = false;
            st.last_hud_text.clear();
        }
        return Ok(Flow::Continue);
    }

    if let Some(line) = format_altitude_hud(g, veh.as_ref(), ceiling_removed) {
        let mut st = state.borrow_mut();
        st.hud_ticks = st.hud_ticks.saturating_add(1);
        if line != st.last_hud_text || st.hud_ticks >= 20 {
            st.last_hud_text = line.clone();
            st.hud_ticks = 0;
            st.hud_shown = true;
            let _ = g.clear_help_text();
            let _ = g.help_text(&line, 6_000);
        }
    }

    Ok(Flow::Continue)
}

fn sync_tasks(g: &Game<'_>, state: &Rc<RefCell<State>>) {
    let (want_phys, want_hud, old_phys, old_hud) = {
        let mut st = state.borrow_mut();
        (
            st.ceiling_removed,
            st.hud_enabled,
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

    if want_phys {
        let s = Rc::clone(state);
        let id = g.every(PHYSICS_TICK_MS, move |g| physics_tick(g, &s));
        state.borrow_mut().physics_task = Some(id);
    } else if let Ok(me) = g.player() {
        if let Ok(Some(v)) = me.vehicle() {
            if let Ok(h) = v.handle() {
                native_enable_stall_warning(g, h, true);
            }
        }
    }

    if want_hud {
        let s = Rc::clone(state);
        let id = g.every(HUD_TICK_MS, move |g| hud_tick(g, &s));
        state.borrow_mut().hud_task = Some(id);
    } else {
        let mut st = state.borrow_mut();
        if st.hud_shown {
            let _ = g.clear_help_text();
            st.hud_shown = false;
            st.last_hud_text.clear();
        }
    }
}

fn boost_altitude_500m(g: &Game<'_>) -> Result<()> {
    let me = g.player()?;
    if let Some(veh) = me.vehicle()? {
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

// ---------------------------------------------------------------------------
// F10 Menu
// ---------------------------------------------------------------------------

struct CeilingMenu {
    state: Rc<RefCell<State>>,
}

impl CeilingMenu {
    fn build_main(&self, g: &Game<'_>) -> Page {
        let st = self.state.borrow();
        let alt_hint = g
            .player()
            .ok()
            .and_then(|p| p.position().ok())
            .map(|p| format!("{:.0}m MSL", p.z))
            .unwrap_or_else(|| String::from("--"));

        let rows: Vec<Row> = vec![
            Row::toggle("Remove Flight Ceiling", st.ceiling_removed)
                .description("Bypasses the ~850m aircraft ceiling, engine stall cut-out, and lift clamp"),
            Row::toggle("Altitude HUD Readout", st.hud_enabled)
                .description("Shows live MSL, AGL, vertical speed (V/S), and speed on screen"),
            Row::toggle("HUD Only in Vehicle", st.hud_vehicle_only)
                .description("Automatically hides the altitude readout while on foot"),
            Row::toggle("Silence Stall Warnings", st.silence_stall)
                .description("Mutes high-altitude stall warning alarms via ENABLE_STALL_WARNING_SOUNDS"),
            Row::action("High-Altitude Lift Boost")
                .detail(st.climb_boost.label())
                .description("Cycles climb thrust compensation above 700m (Normal 1x / Fast 2x / Stratosphere 3x)"),
            Row::action("Climb +500m (Quick Boost)")
                .detail("+500m")
                .description("Instantly lifts your current aircraft +500m higher to fly past 850m"),
        ];

        Page::new(PAGE_MAIN, format!("Remove Flight Ceiling ({alt_hint})"), rows)
    }

    fn refresh(&self, g: &Game<'_>, menu: &mut Menu) {
        let page = self.build_main(g);
        if let Some(p) = menu.page_mut() {
            p.set_rows(page.rows);
        }
    }
}

impl MenuHandler for CeilingMenu {
    fn open(&mut self, g: &Game<'_>) -> Result<Page> {
        Ok(self.build_main(g))
    }

    fn event(&mut self, g: &Game<'_>, menu: &mut Menu, event: Event) -> Result<()> {
        match event {
            Event::Toggled {
                page: PAGE_MAIN,
                row: ROW_TOGGLE_CEILING,
                on,
            } => {
                {
                    let mut st = self.state.borrow_mut();
                    st.ceiling_removed = on;
                    st.save(g);
                }
                sync_tasks(g, &self.state);
                let _ = g.notify(if on {
                    "Flight Ceiling: REMOVED"
                } else {
                    "Flight Ceiling: VANILLA (~850m)"
                });
            }
            Event::Toggled {
                page: PAGE_MAIN,
                row: ROW_TOGGLE_HUD,
                on,
            } => {
                {
                    let mut st = self.state.borrow_mut();
                    st.hud_enabled = on;
                    st.save(g);
                }
                sync_tasks(g, &self.state);
                let _ = g.notify(if on {
                    "Altitude HUD: ON"
                } else {
                    "Altitude HUD: OFF"
                });
            }
            Event::Toggled {
                page: PAGE_MAIN,
                row: ROW_HUD_VEHICLE_ONLY,
                on,
            } => {
                {
                    let mut st = self.state.borrow_mut();
                    st.hud_vehicle_only = on;
                    st.save(g);
                }
                let _ = g.notify(if on {
                    "Altitude HUD: Vehicle only"
                } else {
                    "Altitude HUD: Always visible"
                });
            }
            Event::Toggled {
                page: PAGE_MAIN,
                row: ROW_SILENCE_STALL,
                on,
            } => {
                {
                    let mut st = self.state.borrow_mut();
                    st.silence_stall = on;
                    st.save(g);
                }
                if !on {
                    if let Ok(me) = g.player() {
                        if let Ok(Some(v)) = me.vehicle() {
                            if let Ok(h) = v.handle() {
                                native_enable_stall_warning(g, h, true);
                            }
                        }
                    }
                }
            }
            Event::Selected {
                page: PAGE_MAIN,
                row: ROW_CLIMB_BOOST,
            } => {
                let label = {
                    let mut st = self.state.borrow_mut();
                    st.climb_boost = st.climb_boost.next();
                    st.save(g);
                    st.climb_boost.label()
                };
                let _ = g.notify(&format!("High-Altitude Lift Boost: {label}"));
                self.refresh(g, menu);
            }
            Event::Selected {
                page: PAGE_MAIN,
                row: ROW_BOOST_500M,
            } => {
                let _ = boost_altitude_500m(g);
                self.refresh(g, menu);
            }
            _ => {}
        }
        Ok(())
    }
}

fn register(m: &mut Mod) {
    m.author("VIper").description(
        "Removes GTA VI's aircraft flight ceiling with live MSL/AGL altitude HUD and F10 menu.",
    );

    let state = Rc::new(RefCell::new(State::new()));

    let s_start = Rc::clone(&state);
    m.on_start(move |g| {
        s_start.borrow_mut().load(g);
        sync_tasks(g, &s_start);
        viper::log!("remove-flight-ceiling v0.1.0 ready");
        Ok(())
    });

    let s_unload = Rc::clone(&state);
    m.on_unload(move |g| {
        let (phys, hud, shown) = {
            let mut st = s_unload.borrow_mut();
            (
                st.physics_task.take(),
                st.hud_task.take(),
                core::mem::replace(&mut st.hud_shown, false),
            )
        };
        if let Some(id) = phys {
            g.cancel(id);
        }
        if let Some(id) = hud {
            g.cancel(id);
        }
        if shown {
            let _ = g.clear_help_text();
        }
        if let Ok(me) = g.player() {
            if let Ok(Some(v)) = me.vehicle() {
                if let Ok(h) = v.handle() {
                    native_enable_stall_warning(g, h, true);
                }
            }
        }
        Ok(())
    });

    let s_toggle = Rc::clone(&state);
    m.action("toggle_flight_ceiling", Key::None, move |g| {
        let on = {
            let mut st = s_toggle.borrow_mut();
            st.ceiling_removed = !st.ceiling_removed;
            st.save(g);
            st.ceiling_removed
        };
        sync_tasks(g, &s_toggle);
        g.notify(if on {
            "Flight Ceiling: REMOVED"
        } else {
            "Flight Ceiling: VANILLA"
        })
    });

    let s_hud = Rc::clone(&state);
    m.action("toggle_altitude_hud", Key::None, move |g| {
        let on = {
            let mut st = s_hud.borrow_mut();
            st.hud_enabled = !st.hud_enabled;
            st.save(g);
            st.hud_enabled
        };
        sync_tasks(g, &s_hud);
        g.notify(if on {
            "Altitude HUD: ON"
        } else {
            "Altitude HUD: OFF"
        })
    });

    let s_menu = Rc::clone(&state);
    m.menu(Key::F10, CeilingMenu { state: s_menu });
}
