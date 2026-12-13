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

use crate::fly::{self, Config, Craft, Outputs};
use crate::{hid, inject};

const POLL_FLYING_MS: u32 = 4;
const POLL_IDLE_MS: u32 = 50;
const TICK_MS: u64 = 100;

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

/// Hands a new config to the thread.
pub fn publish_config(c: &Config) {
    for _ in 0..1000 {
        if with_shared(|s| *s = Some(c.clone())).is_some() {
            CFG.gen.fetch_add(1, AcqRel);
            return;
        }
        core::hint::spin_loop();
    }
}

/// The last inputs the thread computed, for the menu's live rows.
static LAST: [AtomicU32; 6] = [const { AtomicU32::new(u32::MAX) }; 6];
static LAST_PAD: AtomicU32 = AtomicU32::new(0);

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
        pad: LAST_PAD.load(Relaxed),
    }
}

/// Puts one set of inputs where the game's next read finds them.
fn publish(o: &Outputs) {
    let vals = [o.roll, o.pitch, o.yaw_left, o.yaw_right, o.throttle_up, o.throttle_down];
    for (i, v) in vals.iter().enumerate() {
        inject::set_value(i, *v);
        LAST[i].store(v.map(f32::to_bits).unwrap_or(u32::MAX), Relaxed);
    }
    inject::set_pad(o.pad);
    LAST_PAD.store(o.pad, Relaxed);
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
        if let (Some(c), Some(craft)) = (cfg.as_ref(), match flying {
            1 => Some(Craft::Plane),
            2 => Some(Craft::Heli),
            _ => None,
        }) {
            publish(&fly::compute(c, &devs, craft));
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
    hooks_line: String,
    last_craft: u8,
    last_veh: usize,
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
            hooks_line: String::new(),
            last_craft: 0,
            last_veh: 0,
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

/// Opens the devices and starts the reader when the feature is on (the X-56 must be read from the
/// start: it tells a control's position only when it moves).
pub fn apply_enabled(cfg: &Config) {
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
    } else {
        hid::set_keep_open(false);
        viper::log!("aircraft-tools: Fly with HOTAS OFF");
    }
}

fn tick(g: &Game<'_>, f: &mut Flyer) {
    let check = if f.cfg.enabled { inspect_vehicle(g) } else { None };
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
    if code != 0 && !f.hooks_tried {
        f.hooks_tried = true;
        f.hooks_line = inject::install();
        viper::log!("aircraft-tools: HOTAS flight: {}", f.hooks_line);
    }
    if code != 0 {
        // Bindings move with the control scheme (pad / keyboard): resolve every run.
        for (i, id) in inject::SLOT_IDS.iter().enumerate() {
            inject::set_state(i, inject::state_of(*id));
        }
    }
    CRAFT.store(code, Release);
    let (axes, pad) = inject::installed();
    inject::set_active(code != 0 && axes, code != 0 && pad);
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
            publish(&Outputs::default());
        }
    }
    #[cfg(feature = "test-hook")]
    if TEST.load(Relaxed) {
        test_tick(g, f, craft.map(|(c, _)| c));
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
    let mut out = craft.map(|c| fly::compute(&f.cfg, &f.test_devs, c)).unwrap_or_default();
    out.pad |= pad_extra;
    if craft.is_some() {
        publish(&out);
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
    // Every action held now (by id), and the flight actions' values.
    let mut held = Vec::new();
    for id in 0..inject::ACTION_COUNT {
        let h = inject::action_hash(id);
        if h != 0 && controls::pressed(g, Control::from_hash(h)) {
            held.push(id);
        }
    }
    let vals: Vec<String> = [178usize, 179, 182, 183, 218, 224, 160, 165, 166]
        .iter()
        .map(|&id| format!("{id}={:.2}", controls::value(g, Control::from_hash(inject::action_hash(id)))))
        .collect();
    viper::log!(
        "aircraft-tools: HOTAS test: craft {:?} type {:?} active {:?} out {:?} | reads {:?} swapped {:?} pad updates {} | held {:?} | values {} | pos {} vel {} rot {} | states {} acts {:?}",
        craft,
        vtype,
        inject::active(),
        out,
        hits,
        swaps,
        pad_hits,
        held,
        vals.join(" "),
        pos,
        vel,
        rot,
        states_line(),
        acts
    );
}
