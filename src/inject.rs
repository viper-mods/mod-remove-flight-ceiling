//! Feeding HOTAS inputs to the game's flight controls.
//!
//! How the game reads them (Scarlett 1.0.2.1, found in the game's code):
//! - A plane's or helicopter's player input reads control actions from the player's `CControl`
//!   (`0x14AB778D0`): `VEH_FLY_ROLL_LR` (action 218), `VEH_FLY_PITCH_UD` (224),
//!   `VEH_FLY_THROTTLE_UP` / `_DOWN` (178 / 179) for the plane in `0x1417FDC50`, `VEH_FLY_YAW_LEFT` /
//!   `_RIGHT` (182 / 183). Each read goes action binding (`CControl + 0x2A50 + 4 * id`) -> action
//!   (`0x14501BDD0`) -> its state (`action + 0xD0`) -> `0x144DB8640` -> **`0x144DB86A0`**
//!   (`ActionState_Value(state, raw, flags)`), which turns the newest raw value into what the
//!   caller gets (enabled check, scale). Every analog and digital read of an action passes there.
//! - Pad buttons come from `Pad_Update` (`0x1407A4150`, a `CPadDevice` method run once per frame
//!   per pad): it moves `buttons` to `prevButtons`, reads GameInput and writes `buttons`
//!   (`+0x30`) and `analog[16]` (`+0x48`, 1.0 or 0.0 per button; 0 and 1 are the triggers).
//!
//! What this module does:
//! - **Axes**: a detour on `ActionState_Value` swaps the raw value of the six flight actions for
//!   the HOTAS value when that is the larger deflection (a pad pushed further still wins), so the
//!   game's own deadzones, disables and scaling still apply after it.
//! - **Buttons**: a detour on `Pad_Update` lets the game read its pad first, then ORs the HOTAS
//!   buttons into pad 0's `buttons` and sets their `analog` slots. `prevButtons` is filled from
//!   `buttons` at the start of the next update, so "just pressed" and "released" work as with a
//!   real pad.
//!
//! Both detours do nothing until [`set_active`] (the player at an aircraft's controls with the
//! feature on). [`uninstall`] puts the game's bytes back before the DLL goes away.

use alloc::string::String;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::*};

/// Helicopter / shared flight action ids (`joaat("INPUT_VEH_FLY_...")` at `0x146191240 + 4 * id`).
pub const ID_THROTTLE_UP: u16 = 178;
pub const ID_THROTTLE_DOWN: u16 = 179;
pub const ID_YAW_LEFT: u16 = 182;
pub const ID_YAW_RIGHT: u16 = 183;
pub const ID_ROLL: u16 = 218;
pub const ID_PITCH: u16 = 224;

/// Plane-specific flight action ids (`joaat("INPUT_VEH_PLANE_...")`).
/// GTA VI splits fixed-wing plane controls (type 1, e.g. Lazer, Mammatus) onto these action IDs
/// in `0x143820a00` + `0x140bed810` before writing `VehicleControlComponent` (`Comp12`).
pub const ID_PLANE_THROTTLE_UP: u16 = 180;
pub const ID_PLANE_THROTTLE_DOWN: u16 = 181;
pub const ID_PLANE_YAW_LEFT: u16 = 184;
pub const ID_PLANE_YAW_RIGHT: u16 = 185;
pub const ID_PLANE_ROLL: u16 = 221;
pub const ID_PLANE_PITCH: u16 = 227;
/// Ground vehicle steering (`joaat("INPUT_VEH_MOVE_LR")`), used to feed HOTAS Yaw into
/// plane nosewheel ground-taxi steering while on the runway.
pub const ID_VEH_MOVE_LR: u16 = 154;
/// Aircraft weapon camera-zoom / aim actions (suppressed when `No Weapon Camera Zoom` is ON,
/// while `INPUT_VEH_PLANE_ATTACK = 232` & `INPUT_VEH_FLY_ATTACK = 230` remain untouched).
pub const ID_PLANE_AIM: u16 = 231;
pub const ID_FLY_ATTACK_CAM: u16 = 238;
pub const ID_VEH_AIM: u16 = 162;

/// The injected actions, by slot:
/// - `0..6`: `INPUT_VEH_FLY_*` (helicopters + plane fallback in `0x1417FDC50`)
/// - `6..12`: `INPUT_VEH_PLANE_*` (planes: primary `CPlane` input path)
/// - `12`: `INPUT_VEH_MOVE_LR` (plane ground-taxi nosewheel steering from HOTAS Yaw)
/// - `13..16`: `INPUT_VEH_PLANE_AIM`, `INPUT_VEH_FLY_ATTACK_CAMERA`, `INPUT_VEH_AIM`
///   (suppressed to `0.0` when `No Weapon Camera Zoom` is ON in an aircraft)
/// Slots from `16` up are free for the test hook when enabled.
pub const SLOT_IDS: [u16; 16] = [
    ID_ROLL,
    ID_PITCH,
    ID_YAW_LEFT,
    ID_YAW_RIGHT,
    ID_THROTTLE_UP,
    ID_THROTTLE_DOWN,
    ID_PLANE_ROLL,
    ID_PLANE_PITCH,
    ID_PLANE_YAW_LEFT,
    ID_PLANE_YAW_RIGHT,
    ID_PLANE_THROTTLE_UP,
    ID_PLANE_THROTTLE_DOWN,
    ID_VEH_MOVE_LR,
    ID_PLANE_AIM,
    ID_FLY_ATTACK_CAM,
    ID_VEH_AIM,
];
#[cfg(feature = "test-hook")]
pub const SLOTS: usize = 72;
#[cfg(not(feature = "test-hook"))]
pub const SLOTS: usize = SLOT_IDS.len();
/// Slots in use (the hook looks at these only).
#[cfg(feature = "test-hook")]
static USED: AtomicUsize = AtomicUsize::new(SLOT_IDS.len());

#[cfg(feature = "test-hook")]
pub fn set_used(n: usize) {
    USED.store(n.min(SLOTS), Relaxed);
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
fn used_slots() -> usize {
    #[cfg(feature = "test-hook")]
    {
        USED.load(Relaxed)
    }
    #[cfg(not(feature = "test-hook"))]
    {
        SLOTS
    }
}

/// "No value" in a slot.
const NONE: u32 = u32::MAX;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static PAD_ACTIVE: AtomicBool = AtomicBool::new(false);
static NO_WPN_ZOOM_ACTIVE: AtomicBool = AtomicBool::new(false);
static STATES: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
static VALUES: [AtomicU32; SLOTS] = [const { AtomicU32::new(NONE) }; SLOTS];
#[cfg(feature = "test-hook")]
static HITS: [AtomicU32; SLOTS] = [const { AtomicU32::new(0) }; SLOTS];
#[cfg(feature = "test-hook")]
static SWAPS: [AtomicU32; SLOTS] = [const { AtomicU32::new(0) }; SLOTS];
static PAD_MASK: AtomicU32 = AtomicU32::new(0);
static CAM_X: AtomicU32 = AtomicU32::new(NONE);
static CAM_Y: AtomicU32 = AtomicU32::new(NONE);
#[cfg(feature = "test-hook")]
static PAD_HITS: AtomicU32 = AtomicU32::new(0);

/// Sets the value of a slot (`None`: the game keeps its own input).
pub fn set_value(slot: usize, v: Option<f32>) {
    if slot < SLOTS {
        VALUES[slot].store(v.filter(|v| v.is_finite()).map(f32::to_bits).unwrap_or(NONE), Relaxed);
    }
}

/// Which action state a slot answers for (0: none), from [`state_of`].
pub fn set_state(slot: usize, state: usize) {
    if slot < SLOTS {
        STATES[slot].store(state, Relaxed);
    }
}

pub fn state(slot: usize) -> usize {
    STATES.get(slot).map(|s| s.load(Relaxed)).unwrap_or(0)
}

/// The pad buttons to press (bit = pad index).
pub fn set_pad(mask: u32) {
    PAD_MASK.store(mask, Relaxed);
}

/// Camera orbit right-stick deflection (`-1..1` per axis; `None` leaves the game's right stick alone).
pub fn set_cam(x: Option<f32>, y: Option<f32>) {
    CAM_X.store(x.filter(|v| v.is_finite()).map(f32::to_bits).unwrap_or(NONE), Relaxed);
    CAM_Y.store(y.filter(|v| v.is_finite()).map(f32::to_bits).unwrap_or(NONE), Relaxed);
}

/// Turns the axes and the buttons on or off.
pub fn set_active(axes: bool, pad: bool) {
    ACTIVE.store(axes, Relaxed);
    PAD_ACTIVE.store(pad, Relaxed);
}

/// Suppresses aircraft weapon-aim camera zoom actions (`231`, `238`, `162`) while flying.
pub fn set_no_wpn_zoom(active: bool) {
    NO_WPN_ZOOM_ACTIVE.store(active, Relaxed);
}

#[cfg(feature = "test-hook")]
pub fn active() -> (bool, bool) {
    (ACTIVE.load(Relaxed), PAD_ACTIVE.load(Relaxed))
}

/// How often each slot's action was read since the last call, how many of those reads got the
/// HOTAS value, and how many pad updates got HOTAS buttons (for the log).
#[cfg(feature = "test-hook")]
pub fn take_counts() -> ([u32; 13], [u32; 13], u32) {
    let mut h = [0; 13];
    let mut s = [0; 13];
    for i in 0..13 {
        h[i] = HITS[i].swap(0, Relaxed);
        s[i] = SWAPS[i].swap(0, Relaxed);
    }
    (h, s, PAD_HITS.swap(0, Relaxed))
}

fn fabs(x: f32) -> f32 {
    if x < 0.0 {
        -x
    } else {
        x
    }
}

/// The value the game gets for one read: the HOTAS value when it is the larger deflection.
pub fn mix(game: f32, hotas: Option<f32>) -> (f32, bool) {
    match hotas {
        Some(h) if fabs(h) >= fabs(game) => (h, true),
        _ => (game, false),
    }
}

/// Authoritative mix for HOTAS throttle slots (`4, 5, 10, 11`): whenever the HOTAS throttle lever
/// is active (`Some(h)`), it owns the throttle unconditionally so a resting/drifting DualSense
/// trigger can never override a 0% idle HOTAS lever.
pub fn mix_throttle(game: f32, hotas: Option<f32>) -> (f32, bool) {
    match hotas {
        Some(h) => (h, true),
        None => (game, false),
    }
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod imp {
    use super::*;
    use alloc::format;
    use viper::hooks;

    /// `ActionState_Value(state, raw, flags) -> f32`.
    const VALUE_RVA: u32 = 0x04DB_86A0;
    const VALUE_PROLOGUE: [u8; 14] = [0x0f, 0xb6, 0x51, 0x46, 0x44, 0x89, 0xc0, 0xc5, 0xf8, 0x57, 0xc0, 0x83, 0xe0, 0x08];
    /// `CPadDevice::Update(pad)`.
    const PAD_RVA: u32 = 0x007A_4150;
    const PAD_PROLOGUE: [u8; 19] =
        [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xec, 0xf8, 0x00, 0x00, 0x00];
    /// The player's `CControl`, its action array, scheme and binding table.
    const PAD_ONE: usize = 0x0AB7_78D0;
    const CC_ACTIONS: usize = 0x308;
    const CC_SCHEME: usize = 0x2A45;
    const CC_BINDINGS: usize = 0x2A50;
    /// `Control_ResolveAction(actions, scheme, index, binding_scheme) -> action` (352-byte actions).
    const RESOLVE_ACTION: usize = 0x0501_BDD0;
    const ACTION_FLAGS: usize = 0x158;
    const ACTION_STATE: usize = 0xD0;
    /// `joaat("INPUT_...")` of every action, by id.
    #[cfg(feature = "test-hook")]
    const ACTION_HASH_TABLE: usize = 0x0619_1240;
    pub const ACTION_COUNT: usize = 0x35C;
    // CPadDevice fields.
    const PAD_USER: usize = 0x2C;
    const PAD_BUTTONS: usize = 0x30;
    const PAD_PREV_BUTTONS: usize = 0x34;
    const PAD_RS_X: usize = 0x40;
    const PAD_RS_Y: usize = 0x44;
    const PAD_ANALOG: usize = 0x48;
    const PAD_CONNECTED: usize = 0x45C;
    const PAD_RAW_BUTTONS: usize = 0x4A8;
    /// Gameplay follow-camera relative heading & pitch setters (Scarlett 1.0.2.1):
    /// `0x143ce3db0` calls `0x14422ce20(heading, smooth, 0)` and `0x14422cfc0(pitch, smooth, 0)`.
    const CAM_REL_HEADING_RVA: usize = 0x0422_CE20;
    const CAM_REL_PITCH_RVA: usize = 0x0422_CFC0;
    const CAM_REL_PROLOGUE: [u8; 17] = [
        0x53, 0x48, 0x83, 0xec, 0x40, 0xc5, 0xf8, 0x29, 0x7c, 0x24, 0x30, 0xc5, 0xf8, 0x29, 0x74, 0x24, 0x20,
    ];

    static TRAMP_VALUE: AtomicUsize = AtomicUsize::new(0);
    static TRAMP_PAD: AtomicUsize = AtomicUsize::new(0);
    /// Detours this module put in (0 none, 1 value, 2 pad).
    static OURS: AtomicU32 = AtomicU32::new(0);
    /// Pad buttons set on the last update (to clear their analog slots when the pad is absent).
    static LAST_PAD: AtomicU32 = AtomicU32::new(0);

    type ValueFn = unsafe extern "system" fn(*const u8, f32, u32) -> f32;
    type PadFn = unsafe extern "system" fn(*mut u8);

    unsafe extern "system" fn value_hook(state: *const u8, raw: f32, flags: u32) -> f32 {
        let mut v = raw;
        let axes_on = ACTIVE.load(Relaxed);
        let no_zoom = NO_WPN_ZOOM_ACTIVE.load(Relaxed);
        if (axes_on || no_zoom) && !state.is_null() {
            let s = state as usize;
            for i in 0..used_slots() {
                if STATES[i].load(Relaxed) == s {
                    if matches!(i, 13 | 14 | 15) {
                        if no_zoom {
                            v = 0.0;
                        }
                        break;
                    }
                    if !axes_on {
                        break;
                    }
                    let bits = VALUES[i].load(Relaxed);
                    let hotas_val = (bits != NONE).then(|| f32::from_bits(bits));
                    let (out, swapped) = if matches!(i, 4 | 5 | 10 | 11) {
                        mix_throttle(raw, hotas_val)
                    } else {
                        mix(raw, hotas_val)
                    };
                    v = out;
                    #[cfg(feature = "test-hook")]
                    {
                        HITS[i].fetch_add(1, Relaxed);
                        if swapped {
                            SWAPS[i].fetch_add(1, Relaxed);
                        }
                    }
                    let _ = swapped;
                    break;
                }
            }
        }
        let t = TRAMP_VALUE.load(Acquire);
        core::mem::transmute::<usize, ValueFn>(t)(state, v, flags)
    }

    unsafe extern "system" fn pad_hook(pad: *mut u8) {
        let t = TRAMP_PAD.load(Acquire);
        core::mem::transmute::<usize, PadFn>(t)(pad);
        if pad.is_null() || pad.add(PAD_USER).cast::<i32>().read_unaligned() != 0 {
            return;
        }
        // Camera orbit via CPadDevice right stick (+0x40 RS X, +0x44 RS Y) while flying.
        if ACTIVE.load(Relaxed) {
            let cx_bits = CAM_X.load(Relaxed);
            let cy_bits = CAM_Y.load(Relaxed);
            let cx = (cx_bits != NONE).then(|| f32::from_bits(cx_bits));
            let cy = (cy_bits != NONE).then(|| f32::from_bits(cy_bits));
            if cx.is_some() || cy.is_some() {
                let rx_ptr = pad.add(PAD_RS_X).cast::<f32>();
                let ry_ptr = pad.add(PAD_RS_Y).cast::<f32>();
                let (rx, sw_x) = mix(rx_ptr.read_unaligned(), cx);
                let (ry, sw_y) = mix(ry_ptr.read_unaligned(), cy);
                if sw_x {
                    rx_ptr.write_unaligned(rx);
                }
                if sw_y {
                    ry_ptr.write_unaligned(ry);
                }
            }
        }

        let mask = if PAD_ACTIVE.load(Relaxed) { PAD_MASK.load(Relaxed) & 0xFFFF } else { 0 };
        let last = LAST_PAD.swap(mask, Relaxed);
        if mask == 0 && last == 0 {
            return;
        }
        let b = pad.add(PAD_BUTTONS).cast::<u32>();
        let prev = pad.add(PAD_PREV_BUTTONS).cast::<u32>();
        let analog = pad.add(PAD_ANALOG).cast::<f32>();
        // CRITICAL: when no Xbox/GameInput pad is connected (PAD_CONNECTED != 1, including PCs
        // with only a DirectInput controller or no pad), CPadDevice::Update clears [pad+0x30] at
        // entry and then calls Clear() (0x14439edf0), which overwrites prevButtons (+0x34) with 0!
        // Restoring last's digital bits into prevButtons preserves exact 1-frame just_pressed and
        // just_released transitions (needed by Change View, Landing Gear, Enter/Exit Aircraft, etc.).
        if (last & !3) != 0 {
            prev.write(prev.read() | (last & !3));
        }
        // Buttons no longer held: clear our analog slots (and button bits when no real pad holds
        // them). Needed even when a pad is connected: if the pad sent no new reading on this frame,
        // CPadDevice::Update does not rewrite `analog[]`.
        let mut gone = last & !mask;
        if gone != 0 {
            let real_pad = if pad.add(PAD_CONNECTED).read() == 1 {
                pad.add(PAD_RAW_BUTTONS).cast::<u32>().read_unaligned()
            } else {
                0
            };
            b.write(b.read() & !((gone & !real_pad) & !3));
            while gone != 0 {
                let i = gone.trailing_zeros() as usize;
                gone &= gone - 1;
                if i < 2 || (real_pad & (1 << i)) == 0 {
                    analog.add(i).write(0.0);
                }
            }
        }
        if mask == 0 {
            return;
        }
        // The triggers (0, 1) have no button bit.
        b.write(b.read() | (mask & !3));
        let mut m = mask;
        while m != 0 {
            let i = m.trailing_zeros() as usize;
            m &= m - 1;
            analog.add(i).write(1.0);
        }
        #[cfg(feature = "test-hook")]
        PAD_HITS.fetch_add(1, Relaxed);
    }

    /// Smoothly recenters the gameplay follow camera behind the aircraft (heading 0, pitch 0).
    /// Returns `true` if the Scarlett 1.0.2.1 camera functions matched their prologues and ran.
    pub fn recenter_gameplay_cam(smooth_rate: f32) -> bool {
        let base = hooks::game_base();
        let size = hooks::game_size();
        if base == 0 || CAM_REL_PITCH_RVA + CAM_REL_PROLOGUE.len() > size {
            return false;
        }
        type SetRelCamFn = unsafe extern "system" fn(f32, f32, u32);
        // SAFETY: prologue bytes are verified against the Scarlett 1.0.2.1 image before calling.
        unsafe {
            let h_ptr = (base + CAM_REL_HEADING_RVA) as *const u8;
            let p_ptr = (base + CAM_REL_PITCH_RVA) as *const u8;
            if core::slice::from_raw_parts(h_ptr, CAM_REL_PROLOGUE.len()) != CAM_REL_PROLOGUE
                || core::slice::from_raw_parts(p_ptr, CAM_REL_PROLOGUE.len()) != CAM_REL_PROLOGUE
            {
                return false;
            }
            let set_heading: SetRelCamFn = core::mem::transmute(h_ptr);
            let set_pitch: SetRelCamFn = core::mem::transmute(p_ptr);
            let rate = smooth_rate.clamp(0.0, 1.0);
            set_heading(0.0, rate, 0);
            set_pitch(0.0, rate, 0);
            true
        }
    }

    /// Puts both detours in. Returns a line for the log.
    pub fn install() -> String {
        let base = hooks::game_base();
        let size = hooks::game_size();
        if base == 0 {
            return String::from("not linked to the game: HOTAS flight off");
        }
        let mut out = String::new();
        if OURS.load(Acquire) & 1 == 0 {
            // SAFETY: the mapped Scarlett 1.0.2.1 image; the prologue is checked byte for byte and
            // holds whole, position-independent instructions; value_hook has the same ABI.
            match unsafe {
                hooks::detour_prologue(base, size, VALUE_RVA, &VALUE_PROLOGUE, value_hook as *const _, Some(&TRAMP_VALUE))
            } {
                Ok(Some(_)) => {
                    OURS.fetch_or(1, AcqRel);
                    out.push_str("axes hook in");
                }
                Ok(None) => out.push_str("axes hook NOT in: another module already detoured the action reader"),
                Err(e) => out.push_str(&format!("axes hook NOT in: {e}")),
            }
        } else {
            out.push_str("axes hook in");
        }
        if OURS.load(Acquire) & 2 == 0 {
            // SAFETY: as above, for CPadDevice::Update.
            match unsafe { hooks::detour_prologue(base, size, PAD_RVA, &PAD_PROLOGUE, pad_hook as *const _, Some(&TRAMP_PAD)) } {
                Ok(Some(_)) => {
                    OURS.fetch_or(2, AcqRel);
                    out.push_str(", buttons hook in");
                }
                Ok(None) => out.push_str(", buttons hook NOT in: another module already detoured the pad update"),
                Err(e) => out.push_str(&format!(", buttons hook NOT in: {e}")),
            }
        } else {
            out.push_str(", buttons hook in");
        }
        out
    }

    pub fn installed() -> (bool, bool) {
        let o = OURS.load(Acquire);
        (o & 1 != 0, o & 2 != 0)
    }

    /// Puts the game's bytes back (the mod's DLL may be unloaded right after).
    pub fn uninstall() {
        set_active(false, false);
        let base = hooks::game_base();
        if base == 0 {
            return;
        }
        let size = hooks::game_size();
        for (bit, rva, prologue) in [(1u32, VALUE_RVA, &VALUE_PROLOGUE[..]), (2, PAD_RVA, &PAD_PROLOGUE[..14])] {
            if OURS.load(Acquire) & bit == 0 {
                continue;
            }
            // SAFETY: our own 14-byte jump at the entry, replaced by the bytes it overwrote.
            unsafe {
                let now = core::slice::from_raw_parts((base + rva as usize) as *const u8, 14);
                let mut cur = [0u8; 14];
                cur.copy_from_slice(now);
                match hooks::patch_bytes(base, size, rva, &cur, prologue, true) {
                    Ok(_) => {
                        OURS.fetch_and(!bit, AcqRel);
                    }
                    Err(e) => viper::log!("aircraft-tools: could not take a HOTAS hook out: {e}"),
                }
            }
        }
    }

    /// The state an action's reads go through right now (0: not bound in the current scheme).
    pub fn state_of(id: u16) -> usize {
        let base = hooks::game_base();
        if base == 0 || id as usize >= ACTION_COUNT {
            return 0;
        }
        // SAFETY: reads of the game's static CControl; the resolver only indexes its action array.
        unsafe {
            let pad = (base + PAD_ONE) as *const u8;
            let actions = pad.add(CC_ACTIONS).cast::<usize>().read_unaligned();
            let scheme = pad.add(CC_SCHEME).read();
            let b = pad.add(CC_BINDINGS + 4 * id as usize);
            let index = b.cast::<u16>().read_unaligned();
            let bscheme = b.add(2).read();
            if actions == 0 || index == 0 || bscheme == 0 {
                return 0;
            }
            let resolve: unsafe extern "system" fn(usize, u8, u16, u8) -> usize =
                core::mem::transmute(base + RESOLVE_ACTION);
            let action = resolve(actions, scheme, index, bscheme);
            if action == 0 {
                return 0;
            }
            // Note: do not reject when `ACTION_FLAGS & 2 == 0` on cockpit entry frame 0; the
            // embedded `ActionState` address is fixed for the resolved action and `value_hook`
            // only intercepts when the game actively calls `ActionState_Value` on that state.
            let _ = ACTION_FLAGS;
            action + ACTION_STATE
        }
    }

    /// An action's binding in the player's CControl: `index << 8 | scheme` (0: unbound).
    #[cfg(feature = "test-hook")]
    pub fn binding_of(id: usize) -> u32 {
        let base = hooks::game_base();
        if base == 0 || id >= ACTION_COUNT {
            return 0;
        }
        // SAFETY: the static CControl's binding table (4 bytes per action).
        unsafe {
            let b = (base + PAD_ONE + CC_BINDINGS + 4 * id) as *const u8;
            (b.cast::<u16>().read_unaligned() as u32) << 8 | b.add(2).read() as u32
        }
    }

    /// `joaat("INPUT_...")` of an action id.
    #[cfg(feature = "test-hook")]
    pub fn action_hash(id: usize) -> u32 {
        let base = hooks::game_base();
        if base == 0 || id >= ACTION_COUNT {
            return 0;
        }
        // SAFETY: a static table of ACTION_COUNT u32s in the game image.
        unsafe { ((base + ACTION_HASH_TABLE + 4 * id) as *const u32).read_unaligned() }
    }

    /// `VehicleLandingGearComponent` (`Comp26`) landing gear state (0 = deployed, 1 = closing,
    /// 2 = opening, 3 = retracted, 4 = broken). Test-hook diagnostic only.
    #[cfg(feature = "test-hook")]
    pub fn landing_gear_state(addr: usize) -> Option<i32> {
        let base = hooks::game_base();
        if base == 0 || addr < 0x10000 {
            return None;
        }
        unsafe {
            let entity_id = ((addr + 0x9C) as *const u32).read_unaligned();
            let get_comp: unsafe extern "system" fn(u32) -> usize = core::mem::transmute(base + 0x0057_5280);
            let comp = get_comp(entity_id);
            if comp == 0 {
                return None;
            }
            let c14 = ((comp + 0x14) as *const u32).read_unaligned();
            let c40 = ((comp + 0x40) as *const u32).read_unaligned();
            let get_state: unsafe extern "system" fn(u32, u32) -> i32 = core::mem::transmute(base + 0x0184_1490);
            Some(get_state(c14, c40))
        }
    }

    /// The vehicle type byte (`CVehicle + 0xFA`): 1 plane, 5 and 6 helicopters (the game's own
    /// checks: `0x1447964C0` runs the plane input for 1 and the helicopter input for 5 and 6).
    pub fn vehicle_type(addr: usize) -> Option<u8> {
        if addr < 0x10000 {
            return None;
        }
        // SAFETY: a live vehicle's address from the entity pool.
        Some(unsafe { ((addr + 0xFA) as *const u8).read() })
    }
}

#[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
mod imp {
    use super::*;
    #[cfg(feature = "test-hook")]
    pub const ACTION_COUNT: usize = 0x35C;
    pub fn install() -> String {
        String::from("not on Windows")
    }
    pub fn installed() -> (bool, bool) {
        (false, false)
    }
    pub fn uninstall() {}
    pub fn state_of(_: u16) -> usize {
        0
    }
    #[cfg(feature = "test-hook")]
    pub fn action_hash(_: usize) -> u32 {
        0
    }
    #[cfg(feature = "test-hook")]
    pub fn binding_of(_: usize) -> u32 {
        0
    }
    #[cfg(feature = "test-hook")]
    pub fn landing_gear_state(_: usize) -> Option<i32> {
        None
    }
    pub fn vehicle_type(_: usize) -> Option<u8> {
        None
    }
    pub fn recenter_gameplay_cam(_: f32) -> bool {
        false
    }
}

pub use imp::{install, installed, recenter_gameplay_cam, state_of, uninstall, vehicle_type};
#[cfg(feature = "test-hook")]
pub use imp::{action_hash, binding_of, landing_gear_state, ACTION_COUNT};

/// True for GTA VI aircraft vehicle types (`CVehicle + 0xFA`):
/// `1` = fixed-wing plane, `5` / `6` = helicopter, `8` = blimp/VTOL rotorcraft.
/// Ground vehicles (`0` = car, etc.) return `false`.
pub fn is_aircraft_type(vtype: u8) -> bool {
    matches!(vtype, 1 | 5 | 6 | 8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn larger_deflection_wins() {
        assert_eq!(mix(0.0, Some(0.4)), (0.4, true));
        assert_eq!(mix(-0.8, Some(0.4)), (-0.8, false), "the pad pushed further wins");
        assert_eq!(mix(0.3, None), (0.3, false));
        assert_eq!(mix(0.0, Some(0.0)), (0.0, true));
    }

    #[test]
    fn throttle_mix_is_authoritative_over_pad_noise() {
        assert_eq!(mix_throttle(0.50, Some(0.0)), (0.0, true));
        assert_eq!(mix_throttle(0.85, Some(0.25)), (0.25, true));
        assert_eq!(mix_throttle(0.50, None), (0.50, false));
    }

    #[test]
    fn aircraft_type_excludes_cars() {
        assert!(!is_aircraft_type(0)); // car
        assert!(is_aircraft_type(1)); // plane (Lazer, jet2)
        assert!(is_aircraft_type(5)); // heli (Buzzard)
        assert!(is_aircraft_type(6)); // heli (Volatus)
        assert!(is_aircraft_type(8)); // blimp
    }
}
