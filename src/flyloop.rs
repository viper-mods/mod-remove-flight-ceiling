//! HOTAS Flight at run time: a reader thread that reads the HID devices about 250 times a second
//! and turns each reading into flight inputs ([`crate::fly::compute`]), and the mod's timer that
//! tells it whether the player is flying (and what) and switches [`crate::inject`] on and off.
//!
//! The game reads its controls every frame, while the mod's timers run only when the game calls
//! VIper (a few times a second on some PCs), so the devices are read on their own thread and the
//! values wait in atomics for the game's next read.
//!
//! Test hook (off unless `hotas.test = true` is in the mod's store.txt): instead of HID, synthetic
//! X-56 halves take their values from `hotas_test.txt` in the mod's folder (see
//! [`crate::fly::apply_test_file`]; extra lines `pad <hex mask>` press pad buttons directly and
//! `act <id> <value>` injects any action, for finding out what the game does with them), and the
//! log gets one line a second with what the game read.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{RefCell, UnsafeCell};
use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, AtomicUsize, Ordering::*};

#[cfg(feature = "test-hook")]
use viper::controls::{self, Control};
use viper::{Flow, Game};

use crate::fly::{self, Config, Craft, ModAction, Outputs};
use crate::{hid, inject, systems};

const POLL_FLYING_MS: u32 = 4;
const POLL_IDLE_MS: u32 = 16;
const TICK_MS: u64 = 100;
/// Delay (ms) after releasing the camera orbit thumb stick before Follow Camera recenters.
const CAM_RECENTER_DELAY_MS: u64 = 350;
/// Number of 100 ms ticks to smoothly blend the camera back behind the aircraft.
const CAM_RECENTER_TICKS: u8 = 8;
/// Smoothing rate passed to `SetGameplayCamRelativeHeading` / `Pitch` (0..1).
const CAM_RECENTER_SMOOTH: f32 = 0.25;

/// 0 not flying, 1 plane, 2 helicopter.
static CRAFT: AtomicU8 = AtomicU8::new(0);
/// Last observed vehicle state for the menu Status description:
/// 0 = not in a vehicle, 1 = flying, 2 = passenger seat, 3 = non-aircraft vehicle.
static VEH_STATE: AtomicU8 = AtomicU8::new(0);
static VEH_TYPE: AtomicU8 = AtomicU8::new(0);
static STOP: AtomicBool = AtomicBool::new(false);
#[cfg(feature = "test-hook")]
static TEST: AtomicBool = AtomicBool::new(false);
/// 0 = no thread, 1 = running, 2 = could not start.
static THREAD: AtomicU8 = AtomicU8::new(0);
static THREAD_HANDLE: AtomicUsize = AtomicUsize::new(0);
/// Readings done by the thread (for the log).
static READS: AtomicU32 = AtomicU32::new(0);

/// The config the thread uses, swapped in whole by the home thread.
struct Shared {
    busy: AtomicBool,
    gen: AtomicU32,
    v: UnsafeCell<Option<Config>>,
}
// SAFETY: every access goes through `with_shared`, which refuses re-entry (a try-lock).
unsafe impl Sync for Shared {}
static CFG: Shared = Shared { busy: AtomicBool::new(false), gen: AtomicU32::new(0), v: UnsafeCell::new(None) };

fn with_shared<R>(f: impl FnOnce(&mut Option<Config>) -> R) -> Option<R> {
    if CFG.busy.swap(true, Acquire) {
        return None;
    }
    // SAFETY: exclusive while `busy` is set.
    let r = f(unsafe { &mut *CFG.v.get() });
    CFG.busy.store(false, Release);
    Some(r)
}

/// Hands a new config to the thread and Flight Systems.
pub fn publish_config(c: &Config) {
    systems::apply_config(c.sys_config());
    for _ in 0..1000 {
        if with_shared(|s| *s = Some(c.clone())).is_some() {
            CFG.gen.fetch_add(1, AcqRel);
            return;
        }
        core::hint::spin_loop();
    }
}

/// The last inputs the thread computed, for the menu's live rows.
static LAST: [AtomicU32; 13] = [const { AtomicU32::new(u32::MAX) }; 13];
static LAST_PAD: AtomicU32 = AtomicU32::new(0);
static LAST_MOD_ACTIONS: AtomicU32 = AtomicU32::new(0);
/// Tracks last applied HOTAS enabled state (`0=unset, 1=off, 2=on`) so unrelated menu saves don't re-open/re-log HID.
static LAST_ENABLED_APPLIED: AtomicU8 = AtomicU8::new(0);

pub fn last_outputs() -> Outputs {
    let g = |i: usize| {
        let b = LAST[i].load(Relaxed);
        (b != u32::MAX).then(|| f32::from_bits(b))
    };
    Outputs {
        roll: g(0),
        pitch: g(1),
        yaw_left: g(2),
        yaw_right: g(3),
        throttle_up: g(4),
        throttle_down: g(5),
        cam_x: g(6),
        cam_y: g(7),
        throttle_left: g(8),
        throttle_right: g(9),
        airbrake_axis: g(10),
        flaps_axis: g(11),
        rotor_rpm_axis: g(12),
        pad: LAST_PAD.load(Relaxed),
        mod_actions: LAST_MOD_ACTIONS.load(Relaxed),
    }
}

/// Puts one set of inputs where the game's next read finds them.
fn publish(o: &Outputs, craft: Option<Craft>, split_enabled: bool) {
    let is_plane = craft == Some(Craft::Plane);
    let is_heli = craft == Some(Craft::Heli);
    // Apply helicopter tail-rotor failure (uncommanded main-rotor torque spin) and authority scale.
    let (eff_yaw_l, eff_yaw_r) = if is_heli {
        if systems::heli_tail_cut() && !systems::engine_master_off() {
            (Some(0.0), Some(1.0))
        } else {
            let auth = systems::heli_tail_auth_scale();
            (
                o.yaw_left.map(|v| (v * auth).clamp(0.0, 1.0)),
                o.yaw_right.map(|v| (v * auth).clamp(0.0, 1.0)),
            )
        }
    } else {
        (o.yaw_left, o.yaw_right)
    };
    // When Plane Taxi Reverse Gear is engaged, zero BOTH forward throttle (`178`/`180`) and
    // brake/throttle-down (`179`/`181`) so ground wheel brakes release cleanly while
    // `systems::physics_step` drives controlled reverse pushback along `-fwd`.
    let (eff_thr_up, eff_thr_down) = if is_plane && systems::taxi_rev_on() && !systems::engine_master_off() {
        (Some(0.0), Some(0.0))
    } else {
        (o.throttle_up, o.throttle_down)
    };
    let vals = [o.roll, o.pitch, eff_yaw_l, eff_yaw_r, eff_thr_up, eff_thr_down];
    for (i, v) in vals.iter().enumerate() {
        let active_v = if craft.is_some() { *v } else { None };
        inject::set_value(i, active_v);
        inject::set_value(6 + i, if is_plane { *v } else { None });
        LAST[i].store(v.map(f32::to_bits).unwrap_or(u32::MAX), Relaxed);
    }
    // Feed plane HOTAS Yaw into nosewheel ground-taxi steering (slot 12 = INPUT_VEH_MOVE_LR,
    // plus Comp12 steering channel 0x74D5E091 in systems::solver_hook).
    let taxi_yaw = if is_plane {
        match (o.yaw_left, o.yaw_right) {
            (Some(l), Some(r)) => Some((l - r).clamp(-1.0, 1.0)),
            (Some(l), None) => Some(l.clamp(-1.0, 1.0)),
            (None, Some(r)) => Some((-r).clamp(-1.0, 1.0)),
            (None, None) => None,
        }
    } else {
        None
    };
    // INPUT_VEH_MOVE_LR uses negative = left, positive = right; Comp12 steering uses positive = left.
    inject::set_value(12, taxi_yaw.map(|y| -y));
    systems::set_taxi_yaw(taxi_yaw);
    let pack = |v: Option<f32>| v.map(f32::to_bits).unwrap_or(u32::MAX);
    LAST[6].store(pack(o.cam_x), Relaxed);
    LAST[7].store(pack(o.cam_y), Relaxed);
    LAST[8].store(pack(o.throttle_left), Relaxed);
    LAST[9].store(pack(o.throttle_right), Relaxed);
    LAST[10].store(pack(o.airbrake_axis), Relaxed);
    LAST[11].store(pack(o.flaps_axis), Relaxed);
    LAST[12].store(pack(o.rotor_rpm_axis), Relaxed);
    if craft.is_some() {
        inject::set_cam(o.cam_x, o.cam_y);
    } else {
        inject::set_cam(None, None);
    }
    if is_plane || is_heli {
        systems::set_analog_axes(
            is_plane && split_enabled,
            if is_plane { o.throttle_up } else { None },
            if is_plane { o.throttle_left } else { None },
            if is_plane { o.throttle_right } else { None },
            if is_plane { o.airbrake_axis } else { None },
            if is_plane { o.flaps_axis } else { None },
            if is_heli { o.rotor_rpm_axis } else { None },
        );
    } else {
        systems::set_analog_axes(false, None, None, None, None, None, None);
    }
    inject::set_pad(o.pad);
    LAST_PAD.store(o.pad, Relaxed);
    LAST_MOD_ACTIONS.store(o.mod_actions, Relaxed);
}

pub fn craft() -> Option<Craft> {
    match CRAFT.load(Relaxed) {
        1 => Some(Craft::Plane),
        2 => Some(Craft::Heli),
        _ => None,
    }
}

/// Whether the background HID reader thread is currently running.
pub fn reader_running() -> bool {
    THREAD.load(Relaxed) == 1
}

/// Short human-readable diagnostic when `craft()` is `None` while HOTAS is enabled.
pub fn not_flying_reason() -> String {
    match VEH_STATE.load(Relaxed) {
        2 => String::from("passenger seat"),
        3 => format!("vehicle type {} is not an aircraft", VEH_TYPE.load(Relaxed)),
        _ => String::from("not in an aircraft"),
    }
}

// --- The reader thread ----------------------------------------------------------------------------

unsafe fn kernel(name: &str) -> Option<*const c_void> {
    viper::host::resolve_proc("kernelbase.dll", name).or_else(|| viper::host::resolve_proc("kernel32.dll", name))
}

unsafe extern "system" fn run(_: *mut c_void) -> u32 {
    let Some(sleep) = kernel("Sleep") else { return 0 };
    let sleep = core::mem::transmute::<*const c_void, unsafe extern "system" fn(u32)>(sleep);
    let mut cfg: Option<Config> = None;
    let mut seen_gen = u32::MAX;
    while !STOP.load(Acquire) {
        let gen = CFG.gen.load(Acquire);
        if gen != seen_gen {
            if let Some(c) = with_shared(|s| s.clone()) {
                cfg = c;
                seen_gen = gen;
            }
        }
        let flying = CRAFT.load(Relaxed);
        #[cfg(feature = "test-hook")]
        if TEST.load(Relaxed) {
            sleep(POLL_IDLE_MS);
            continue;
        }
        if cfg.as_ref().is_none_or(|c| !c.enabled) {
            sleep(POLL_IDLE_MS);
            continue;
        }
        let devs = hid::poll();
        READS.fetch_add(1, Relaxed);
        if let Some(c) = cfg.as_ref() {
            let craft = match flying {
                1 => Some(Craft::Plane),
                2 => Some(Craft::Heli),
                _ => None,
            };
            match craft {
                Some(cr) => publish(&fly::compute(c, &devs, cr), Some(cr), !c.throttle_combined),
                None => {
                    let on_foot = fly::compute_on_foot(c, &devs);
                    publish(&Outputs { pad: on_foot, ..Default::default() }, None, false);
                }
            }
        }
        sleep(if flying != 0 { POLL_FLYING_MS } else { POLL_IDLE_MS });
    }
    0
}

fn start_thread() {
    if THREAD.compare_exchange(0, 1, AcqRel, Acquire).is_err() {
        return;
    }
    type CreateThread = unsafe extern "system" fn(
        *mut c_void,
        usize,
        unsafe extern "system" fn(*mut c_void) -> u32,
        *mut c_void,
        u32,
        *mut u32,
    ) -> *mut c_void;
    STOP.store(false, Release);
    // SAFETY: CreateThread with a plain function and no argument; the thread reads the HID devices
    // through hid's try-lock, the shared config and atomics, and exits on STOP (`shutdown` waits).
    let h = unsafe {
        kernel("CreateThread").map(|p| {
            let f = core::mem::transmute::<*const c_void, CreateThread>(p);
            let mut tid = 0u32;
            f(core::ptr::null_mut(), 0, run, core::ptr::null_mut(), 0, &mut tid)
        })
    };
    match h {
        Some(h) if !h.is_null() => THREAD_HANDLE.store(h as usize, Release),
        _ => {
            THREAD.store(2, Release);
            viper::log!("aircraft-tools: couldn't start the HOTAS reader thread: HOTAS flight is off");
        }
    }
}

/// Stops the thread, takes the hooks out and closes the devices (the DLL may go away next).
pub fn shutdown() {
    CRAFT.store(0, Release);
    inject::set_active(false, false);
    STOP.store(true, Release);
    let h = THREAD_HANDLE.swap(0, AcqRel);
    if h != 0 {
        type Wait = unsafe extern "system" fn(*mut c_void, u32) -> u32;
        type Close = unsafe extern "system" fn(*mut c_void) -> i32;
        // SAFETY: the handle came from CreateThread above and is closed once.
        unsafe {
            if let Some(w) = kernel("WaitForSingleObject") {
                core::mem::transmute::<*const c_void, Wait>(w)(h as *mut c_void, 1000);
            }
            if let Some(c) = kernel("CloseHandle") {
                core::mem::transmute::<*const c_void, Close>(c)(h as *mut c_void);
            }
        }
    }
    THREAD.store(0, Release);
    inject::uninstall();
    hid::set_keep_open(false);
    hid::force_close();
}

// --- The mod's timer ------------------------------------------------------------------------------

/// What the timer keeps between runs.
pub struct Flyer {
    pub cfg: Config,
    hooks_tried: bool,
    sys_hooks_tried: bool,
    hooks_line: String,
    last_craft: u8,
    last_veh: usize,
    /// Follow-camera auto-recenter tracking.
    cam_orbited: bool,
    cam_idle_since: Option<u64>,
    cam_recenter_ticks: u8,
    prev_mod_actions: u32,
    #[cfg(feature = "test-hook")]
    test_devs: Vec<hid::Device>,
    #[cfg(feature = "test-hook")]
    test_bad: Vec<String>,
    #[cfg(feature = "test-hook")]
    diag_due: u64,
    #[cfg(feature = "test-hook")]
    bindings_logged: bool,
}

impl Flyer {
    pub fn new(cfg: Config) -> Self {
        Flyer {
            cfg,
            hooks_tried: false,
            sys_hooks_tried: false,
            hooks_line: String::new(),
            last_craft: 0,
            last_veh: 0,
            cam_orbited: false,
            cam_idle_since: None,
            cam_recenter_ticks: 0,
            prev_mod_actions: 0,
            #[cfg(feature = "test-hook")]
            test_devs: fly::x56_devices(),
            #[cfg(feature = "test-hook")]
            test_bad: Vec::new(),
            #[cfg(feature = "test-hook")]
            diag_due: 0,
            #[cfg(feature = "test-hook")]
            bindings_logged: false,
        }
    }

    pub fn hooks_line(&self) -> &str {
        &self.hooks_line
    }
}

struct VehicleCheck {
    addr: usize,
    model: u64,
    vtype: Option<u8>,
    me_addr: usize,
    driver_addr: Option<usize>,
    is_passenger: bool,
    craft: Option<Craft>,
}

/// Inspects the vehicle the player is currently in (if any) and determines whether they are
/// piloting a plane or helicopter. Reads `me.vehicle()` directly without a script-handle
/// round-trip and compares entity addresses rather than 16-byte script handles.
fn inspect_vehicle(g: &Game<'_>) -> Option<VehicleCheck> {
    let me = g.player().ok()?;
    let me_addr = me.entity().address();
    let v = me.vehicle().ok()??;
    let addr = v.entity().address();
    let model = v.model().map(|m| m.hash()).unwrap_or(0);
    let driver_addr = v.driver().ok().flatten().map(|p| p.entity().address());
    let vtype = inject::vehicle_type(addr);
    // Only reject as a passenger when another ped is explicitly in the pilot seat; if
    // `VEHICLE_SEAT_OCCUPANT` returns None/Err while `me.vehicle()` is live, keep piloting active.
    let is_passenger = matches!(driver_addr, Some(d) if me_addr != 0 && d != me_addr);
    let craft = if !is_passenger {
        match vtype {
            Some(1) => Some(Craft::Plane),
            Some(5 | 6) => Some(Craft::Heli),
            _ => None,
        }
    } else {
        None
    };
    Some(VehicleCheck { addr, model, vtype, me_addr, driver_addr, is_passenger, craft })
}

/// Starts the timer (once, at start).
pub fn start(g: &Game<'_>, flyer: Rc<RefCell<Flyer>>) {
    #[cfg(feature = "test-hook")]
    TEST.store(g.store().get_bool(fly::K_TEST).unwrap_or(false), Release);
    {
        let f = flyer.borrow();
        publish_config(&f.cfg);
        apply_enabled(&f.cfg);
    }
    #[cfg(feature = "test-hook")]
    if TEST.load(Relaxed) {
        viper::log!("aircraft-tools: HOTAS test hook ON (synthetic X-56 from hotas_test.txt)");
    }
    g.every(TICK_MS, move |g| {
        tick(g, &mut flyer.borrow_mut());
        Ok(Flow::Continue)
    });
}

/// Concise one-line summary of active HOTAS axis & button bindings for diagnostics logs.
fn bindings_summary(cfg: &Config) -> String {
    let axes: Vec<String> = fly::FUNCS
        .iter()
        .filter_map(|&f| {
            cfg.axes[f as usize]
                .src
                .map(|s| format!("{}={}", f.key(), s.label_for(cfg.throttle_combined)))
        })
        .collect();
    let mut btns: Vec<String> = fly::PAD_TARGETS
        .iter()
        .enumerate()
        .filter_map(|(i, t)| cfg.buttons[i].map(|b| format!("{}={}", t.key, b.label())))
        .collect();
    for a in fly::MOD_ACTIONS {
        if let Some(b) = cfg.mod_buttons[a as usize] {
            btns.push(format!("{}={}", a.key(), b.label()));
        }
    }
    format!(
        "axes [{}] buttons [{}] follow_cam={} split_throttle={}",
        axes.join(", "),
        btns.join(", "),
        cfg.cam_follow,
        !cfg.throttle_combined
    )
}

/// Opens the devices and starts the reader when the feature is on (the X-56 must be read from the
/// start: it tells a control's position only when it moves).
pub fn apply_enabled(cfg: &Config) {
    let want = if cfg.enabled { 2u8 } else { 1u8 };
    if LAST_ENABLED_APPLIED.swap(want, AcqRel) == want {
        return;
    }
    if cfg.enabled {
        let avail = hid::available();
        if avail {
            hid::set_keep_open(true);
            hid::ensure_open();
            start_thread();
            let devs = hid::snapshot();
            let list: Vec<String> = devs
                .iter()
                .map(|d| format!("{} ({:04x}:{:04x}, {:?}, {} axes)", d.name, d.vid, d.pid, d.mode, d.state.axes.len()))
                .collect();
            viper::log!(
                "aircraft-tools: Fly with HOTAS ON; HID open: {} device(s) [{}], reader thread state {}",
                devs.len(),
                list.join("; "),
                THREAD.load(Relaxed)
            );
        } else {
            viper::log!("aircraft-tools: Fly with HOTAS ON (HID API unavailable on this system)");
        }
        viper::log!("aircraft-tools: HOTAS bindings: {}", bindings_summary(cfg));
    } else {
        hid::set_keep_open(false);
        viper::log!("aircraft-tools: Fly with HOTAS OFF");
    }
}

fn tick(g: &Game<'_>, f: &mut Flyer) {
    // Always install Flight Systems hooks once so root ceiling, afterburner, Mach cone,
    // airbrake, flaps, split throttle, shutoffs & reversers work for both HOTAS and menu pilots.
    if !f.sys_hooks_tried {
        f.sys_hooks_tried = true;
        let line = systems::install();
        viper::log!("aircraft-tools: Flight Systems hooks: {line}");
    }

    // Always inspect piloted vehicle so Flight Systems attach to planes & helicopters even if HOTAS is off.
    let raw_check = inspect_vehicle(g);
    let any_craft = raw_check.as_ref().and_then(|c| c.craft).is_some();
    let plane_addr = raw_check.as_ref().and_then(|c| (c.craft == Some(Craft::Plane)).then_some(c.addr));
    let heli_addr = raw_check.as_ref().and_then(|c| (c.craft == Some(Craft::Heli)).then_some(c.addr));
    let ped_addr = raw_check.as_ref().map(|c| c.me_addr).filter(|&a| a != 0);
    systems::update_player_aircraft(g, plane_addr, heli_addr, ped_addr);

    let check = if f.cfg.enabled { raw_check } else { None };
    if let Some(ref c) = check {
        VEH_TYPE.store(c.vtype.unwrap_or(0), Relaxed);
        VEH_STATE.store(
            if c.craft.is_some() {
                1
            } else if c.is_passenger {
                2
            } else {
                3
            },
            Relaxed,
        );
        if c.addr != f.last_veh {
            f.last_veh = c.addr;
            viper::log!(
                "aircraft-tools: HOTAS vehicle check: addr={:#x} model={:#018x} type={:?} me={:#x} driver={:?} passenger={} -> craft={:?}",
                c.addr,
                c.model,
                c.vtype,
                c.me_addr,
                c.driver_addr,
                c.is_passenger,
                c.craft
            );
        }
    } else {
        VEH_STATE.store(0, Relaxed);
        if f.last_veh != 0 {
            f.last_veh = 0;
        }
    }
    let craft = check.as_ref().and_then(|c| Some((c.craft?, c.vtype?)));
    let code = match craft {
        Some((Craft::Plane, _)) => 1,
        Some((Craft::Heli, _)) => 2,
        None => 0,
    };
    if f.cfg.enabled || (any_craft && f.cfg.sys_no_wpn_zoom) {
        if f.cfg.enabled && hid::available() && !hid::is_open() {
            hid::set_keep_open(true);
            hid::ensure_open();
            start_thread();
        }
        if !f.hooks_tried {
            f.hooks_tried = true;
            f.hooks_line = inject::install();
            viper::log!("aircraft-tools: HOTAS flight: {}", f.hooks_line);
        }
    }
    if code != 0 || (any_craft && f.cfg.sys_no_wpn_zoom) {
        // Bindings move with the control scheme (pad / keyboard): resolve every run, but NEVER
        // clobber a valid non-zero ActionState with 0 during Pause/Start menu scheme transitions!
        for (i, id) in inject::SLOT_IDS.iter().enumerate() {
            let st = inject::state_of(*id);
            if st != 0 {
                inject::set_state(i, st);
            }
        }
    }
    CRAFT.store(code, Release);
    let (axes, pad) = inject::installed();
    // Axes hook is active ONLY inside a piloted aircraft; pad hook is active whenever Fly with HOTAS
    // is ON (on foot, `publish` restricts `PAD_MASK` to Enter/Exit Aircraft only).
    inject::set_active(code != 0 && axes, f.cfg.enabled && pad);
    inject::set_no_wpn_zoom(any_craft && axes && f.cfg.sys_no_wpn_zoom);
    if code != f.last_craft {
        let t = craft.map(|(_, t)| t).unwrap_or(0);
        viper::log!(
            "aircraft-tools: HOTAS flight {} (vehicle type {t}); action states {}",
            match code {
                1 => "on: plane",
                2 => "on: helicopter",
                _ => "off: not at an aircraft's controls",
            },
            states_line()
        );
        f.last_craft = code;
        if code == 0 {
            f.cam_orbited = false;
            f.cam_idle_since = None;
            f.cam_recenter_ticks = 0;
            publish(&Outputs::default(), None, false);
        }
    }
    #[cfg(feature = "test-hook")]
    if TEST.load(Relaxed) {
        test_tick(g, f, craft.map(|(c, _)| c));
    }

    // Handle Follow Camera + Flight Systems HOTAS button bindings while flying.
    if code != 0 && f.cfg.enabled {
        let out = last_outputs();
        let prev = f.prev_mod_actions;
        let now_a = out.mod_actions;
        let rising = |a: ModAction| (now_a & a.bit()) != 0 && (prev & a.bit()) == 0;
        let held = |a: ModAction| (now_a & a.bit()) != 0;

        if rising(ModAction::CamFollow) {
            f.cfg.cam_follow = !f.cfg.cam_follow;
            let _ = g.store().set(fly::K_CAM_FOLLOW, f.cfg.cam_follow);
            publish_config(&f.cfg);
            let on = f.cfg.cam_follow;
            viper::log!("aircraft-tools: HOTAS Follow Camera toggled -> {}", if on { "ON" } else { "OFF" });
            let _ = g.notify(if on {
                "HOTAS Follow Camera: ON (auto-recenter)"
            } else {
                "HOTAS Follow Camera: OFF (free orbit)"
            });
            if on {
                f.cam_recenter_ticks = CAM_RECENTER_TICKS;
                f.cam_orbited = false;
                f.cam_idle_since = None;
            }
        }

        if code == 1 {
            // Afterburner switch (toggle or hold mode).
            if f.cfg.mod_buttons[ModAction::Afterburner as usize].is_some() {
                if f.cfg.sys_ab_hold {
                    let down = held(ModAction::Afterburner);
                    let was = (prev & ModAction::Afterburner.bit()) != 0;
                    systems::set_afterburner_on(down);
                    if down != was {
                        viper::log!(
                            "aircraft-tools: Afterburner (hold) -> {}",
                            if down { "WET AB ARMED" } else { "DRY MIL" }
                        );
                    }
                } else if rising(ModAction::Afterburner) {
                    let on = systems::toggle_afterburner();
                    viper::log!(
                        "aircraft-tools: Afterburner toggled -> {}",
                        if on { "WET AB ARMED" } else { "DRY MIL" }
                    );
                    let _ = g.notify(if on { "Afterburner: WET AB ARMED" } else { "Afterburner: DRY MIL" });
                }
            }
            // Airbrake (toggle or hold mode).
            if f.cfg.mod_buttons[ModAction::Airbrake as usize].is_some() {
                if f.cfg.sys_airbrake_hold {
                    systems::set_airbrake_btn(held(ModAction::Airbrake));
                } else if rising(ModAction::Airbrake) {
                    let on = systems::toggle_airbrake();
                    let _ = g.notify(if on { "Airbrake: DEPLOYED" } else { "Airbrake: RETRACTED" });
                }
            }
            // Staged Flaps Down / Up (0% / 33% / 66% / 100%).
            if rising(ModAction::FlapsDown) {
                let s = systems::flaps_down();
                let _ = g.notify(&format!("Flaps: {}", systems::flaps_stage_label(s)));
            }
            if rising(ModAction::FlapsUp) {
                let s = systems::flaps_up();
                let _ = g.notify(&format!("Flaps: {}", systems::flaps_stage_label(s)));
            }
            // Plane Taxi Reverse Gear toggle.
            if rising(ModAction::TaxiReverse) {
                let on = systems::toggle_taxi_rev();
                let _ = g.notify(if on {
                    "Plane Taxi Reverse Gear: ENGAGED"
                } else {
                    "Plane Taxi Reverse Gear: OFF"
                });
            }
            // Airliner / Multi-engine Thrust Reversers (toggle or hold mode).
            if f.cfg.mod_buttons[ModAction::RevThrust as usize].is_some() {
                if f.cfg.sys_rev_hold {
                    systems::set_rev_thrust(held(ModAction::RevThrust));
                } else if rising(ModAction::RevThrust) {
                    let on = systems::toggle_rev_thrust();
                    let _ = g.notify(if on { "Thrust Reversers: ENGAGED" } else { "Thrust Reversers: STOWED" });
                }
            }
            // Individual Engine 1-4 Shutoffs.
            for (idx, act) in [
                (0usize, ModAction::Eng1),
                (1, ModAction::Eng2),
                (2, ModAction::Eng3),
                (3, ModAction::Eng4),
            ] {
                if rising(act) {
                    let off = systems::toggle_engine_off(idx);
                    let _ = g.notify(&format!("Engine {}: {}", idx + 1, if off { "SHUT OFF" } else { "RUNNING" }));
                }
            }
            // F-18 G-Limiter Override (Stick Paddle: hold or toggle).
            if f.cfg.mod_buttons[ModAction::GlimOverride as usize].is_some() {
                if f.cfg.sys_glim_hold {
                    let down = held(ModAction::GlimOverride);
                    let was = (prev & ModAction::GlimOverride.bit()) != 0;
                    systems::set_glim_override(down);
                    if down != was {
                        viper::log!(
                            "aircraft-tools: G-Limiter Override (Stick Paddle) {}",
                            if down { "ACTIVE" } else { "RELEASED" }
                        );
                    }
                } else if rising(ModAction::GlimOverride) {
                    let on = systems::toggle_glim_override();
                    viper::log!(
                        "aircraft-tools: G-Limiter Override toggled -> {}",
                        if on { "ACTIVE" } else { "OFF" }
                    );
                    let _ = g.notify(if on { "G-Limiter: OVERRIDE (FBW OFF)" } else { "G-Limiter: NORMAL (FBW ON)" });
                }
            }
        }
        if code == 2 {
            // Helicopter Rotor Governor toggle & Cut Tail Rotor.
            if rising(ModAction::HeliGov) {
                let off = systems::toggle_heli_gov_off();
                let _ = g.notify(if off { "Heli Rotor Governor: OFF (Manual RPM)" } else { "Heli Rotor Governor: AUTO" });
            }
            if rising(ModAction::HeliTailCut) {
                let cut = systems::toggle_heli_tail_cut();
                let _ = g.notify(if cut { "Tail Rotor: FAILED (Cut)" } else { "Tail Rotor: RESTORED" });
            }
        }
        // Engine Master On/Off Switch works on both planes and helicopters!
        if rising(ModAction::EngineMaster) {
            let on = systems::toggle_engine_master();
            let _ = g.notify(if on { "Engine Master: ON (starting)" } else { "Engine Master: OFF" });
        }
        // Countermeasures (IR Flares & Chaff) work on both planes and helicopters!
        let now_cm = g.now_ms();
        if rising(ModAction::Flares) && systems::deploy_flares(now_cm) {
            let _ = g.notify("Countermeasures: IR FLARES!");
        }
        if rising(ModAction::Chaff) && systems::deploy_chaff(now_cm) {
            let _ = g.notify("Countermeasures: CHAFF!");
        }
        f.prev_mod_actions = now_a;

        let cx = out.cam_x.unwrap_or(0.0).abs();
        let cy = out.cam_y.unwrap_or(0.0).abs();
        let orbiting = cx > 0.03 || cy > 0.03;
        let now = g.now_ms();
        if orbiting {
            f.cam_orbited = true;
            f.cam_idle_since = None;
            f.cam_recenter_ticks = 0;
        } else if f.cam_orbited && f.cfg.cam_follow {
            let since = *f.cam_idle_since.get_or_insert(now);
            if now.saturating_sub(since) >= CAM_RECENTER_DELAY_MS {
                f.cam_recenter_ticks = CAM_RECENTER_TICKS;
                f.cam_orbited = false;
                f.cam_idle_since = None;
            }
        }
        if f.cam_recenter_ticks > 0 {
            let _ = inject::recenter_gameplay_cam(CAM_RECENTER_SMOOTH);
            f.cam_recenter_ticks -= 1;
        }
    } else {
        f.prev_mod_actions = 0;
    }
}

fn states_line() -> String {
    inject::SLOT_IDS
        .iter()
        .enumerate()
        .map(|(i, id)| format!("{id}:{:x}", inject::state(i)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Test hook: synthetic devices from `hotas_test.txt`, plus a line a second of what the game read.
#[cfg(feature = "test-hook")]
fn test_tick(g: &Game<'_>, f: &mut Flyer, craft: Option<Craft>) {
    let text = g.read_mod_text("hotas_test.txt").unwrap_or_default();
    let mut pad_extra = 0u32;
    let mut acts: Vec<(u16, f32)> = Vec::new();
    let mut dev_lines = String::new();
    for line in text.lines() {
        let w: Vec<&str> = line.split('#').next().unwrap_or("").split_whitespace().collect();
        match w.as_slice() {
            ["pad", m] => pad_extra |= u32::from_str_radix(m.trim_start_matches("0x"), 16).unwrap_or(0),
            ["act", id, v] => {
                if let (Ok(id), Ok(v)) = (id.parse::<u16>(), v.parse::<f32>()) {
                    acts.push((id, v));
                }
            }
            ["range", a, b, v] => {
                if let (Ok(a), Ok(b), Ok(v)) = (a.parse::<u16>(), b.parse::<u16>(), v.parse::<f32>()) {
                    for id in a..=b {
                        acts.push((id, v));
                    }
                }
            }
            ["sys", key, val] => {
                let on = *val == "1" || *val == "true" || *val == "on";
                match *key {
                    "ab_switch" => {
                        f.cfg.sys_ab_switch = on;
                        systems::apply_config(f.cfg.sys_config());
                    }
                    "ab" => systems::set_afterburner_on(on),
                    "ab_boost" => {
                        if let Ok(v) = val.parse::<u8>() {
                            f.cfg.sys_ab_boost = v.clamp(115, 165);
                            systems::apply_config(f.cfg.sys_config());
                        }
                    }
                    "mach_cone" => {
                        f.cfg.sys_mach_cone = on;
                        systems::apply_config(f.cfg.sys_config());
                    }
                    "mach_speed" => {
                        if let Ok(v) = val.parse::<u16>() {
                            f.cfg.sys_mach_speed = v.clamp(65, 340);
                            systems::apply_config(f.cfg.sys_config());
                        }
                    }
                    "airbrake" => systems::set_airbrake_btn(on),
                    "flaps" => {
                        if let Ok(s) = val.parse::<u8>() {
                            systems::set_flaps_stage(s);
                        }
                    }
                    "rev" => systems::set_rev_thrust(on),
                    "taxi_rev" => systems::set_taxi_rev(on),
                    "split" => {
                        f.cfg.throttle_combined = !on;
                    }
                    "eng1_off" => systems::set_engine_off(0, on),
                    "eng2_off" => systems::set_engine_off(1, on),
                    "eng3_off" => systems::set_engine_off(2, on),
                    "eng4_off" => systems::set_engine_off(3, on),
                    "ceiling" => {
                        let _ = systems::set_root_ceiling(on);
                    }
                    "glim" => systems::set_glim_override(on),
                    "overg_break" => {
                        f.cfg.sys_overg_break = on;
                        systems::apply_config(f.cfg.sys_config());
                    }
                    "overg_secs" => {
                        if let Ok(v) = val.parse::<u8>() {
                            f.cfg.sys_overg_secs = v.clamp(5, 50);
                            systems::apply_config(f.cfg.sys_config());
                        }
                    }
                    "overg_force" => systems::force_overg_test(on),
                    "flares" => {
                        if on {
                            let _ = systems::deploy_flares(g.now_ms());
                        }
                    }
                    "chaff" => {
                        if on {
                            let _ = systems::deploy_chaff(g.now_ms());
                        }
                    }
                    "heli_gov_off" => systems::set_heli_gov_off(on),
                    "heli_rpm" => {
                        if let Ok(v) = val.parse::<u8>() {
                            let _ = systems::set_heli_rpm_pct(v);
                        }
                    }
                    "heli_tail_cut" => systems::set_heli_tail_cut(on),
                    "heli_tail_auth" => {
                        if let Ok(v) = val.parse::<u8>() {
                            f.cfg.sys_heli_tail_auth = v.min(200);
                            systems::apply_config(f.cfg.sys_config());
                        }
                    }
                    "cold_start" => {
                        f.cfg.sys_cold_start = on;
                        systems::apply_config(f.cfg.sys_config());
                    }
                    "engine_master" => systems::set_engine_master_off(!on, false),
                    _ => {}
                }
            }
            _ => {
                dev_lines.push_str(line);
                dev_lines.push('\n');
            }
        }
    }
    let bad = fly::apply_test_file(&mut f.test_devs, &dev_lines);
    if bad != f.test_bad {
        if !bad.is_empty() {
            viper::log!("aircraft-tools: hotas_test.txt lines not understood: {:?}", bad);
        }
        f.test_bad = bad;
    }
    let mut out = match craft {
        Some(c) => fly::compute(&f.cfg, &f.test_devs, c),
        None => Outputs { pad: fly::compute_on_foot(&f.cfg, &f.test_devs), ..Default::default() },
    };
    out.pad |= pad_extra;
    publish(&out, craft, !f.cfg.throttle_combined);
    if craft.is_some() {
        let base = inject::SLOT_IDS.len();
        let n = acts.len().min(inject::SLOTS - base);
        for (k, (id, v)) in acts.iter().take(n).enumerate() {
            inject::set_state(base + k, inject::state_of(*id));
            inject::set_value(base + k, Some(*v));
        }
        inject::set_used(base + n);
        if !f.bindings_logged {
            f.bindings_logged = true;
            let b: Vec<String> = (150..262).map(|id| format!("{id}:{:x}", inject::binding_of(id))).collect();
            viper::log!("aircraft-tools: HOTAS test: bindings (id:index/scheme) {}", b.join(" "));
        }
    }
    let now = g.now_ms();
    if now < f.diag_due {
        return;
    }
    f.diag_due = now + 250;
    let (hits, swaps, pad_hits) = inject::take_counts();
    let veh = crate::current_vehicle(g);
    let (pos, rot, vel) = veh
        .as_ref()
        .map(|v| {
            let e = v.entity();
            (
                e.position().map(|p| format!("{:.1},{:.1},{:.1}", p.x, p.y, p.z)).unwrap_or_default(),
                e.rotation().map(|r| format!("{r:?}")).unwrap_or_default(),
                e.velocity().map(|p| format!("{:.1},{:.1},{:.1}", p.x, p.y, p.z)).unwrap_or_default(),
            )
        })
        .unwrap_or_default();
    let vtype = veh.as_ref().and_then(|v| inject::vehicle_type(v.entity().address()));
    let gear = veh.as_ref().and_then(|v| inject::landing_gear_state(v.entity().address()));
    let cam = g.gameplay_camera();
    // Every action held now (by id), and the flight actions' values.
    let mut held = Vec::new();
    for id in 0..inject::ACTION_COUNT {
        let h = inject::action_hash(id);
        if h != 0 && controls::pressed(g, Control::from_hash(h)) {
            held.push(id);
        }
    }
    let vals: Vec<String> = [178usize, 179, 180, 181, 182, 183, 184, 185, 218, 221, 224, 227, 6, 7]
        .iter()
        .map(|&id| format!("{id}={:.2}", controls::value(g, Control::from_hash(inject::action_hash(id)))))
        .collect();
    viper::log!(
        "aircraft-tools: HOTAS test: craft {:?} type {:?} gear {:?} active {:?} follow={} out {:?} | reads {:?} swapped {:?} pad updates {} | held {:?} | values {} | cam rot {:?} fov {:.1} | pos {} vel {} rot {} | {} | states {} acts {:?}",
        craft,
        vtype,
        gear,
        inject::active(),
        f.cfg.cam_follow,
        out,
        hits,
        swaps,
        pad_hits,
        held,
        vals.join(" "),
        cam.rotation,
        cam.fov,
        pos,
        vel,
        rot,
        systems::diag_line(),
        states_line(),
        acts
    );
}
