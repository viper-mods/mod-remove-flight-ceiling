//! Enter presses, caught between the mod's own ticks.
//!
//! The mod's timers run when the game calls VIper, which is irregular: from a few to a few dozen
//! times a second. 0.4.6 read the game's enter control only then, so a quick tap of Enter or
//! Triangle could start and end between two runs and never be seen at all. While the player stands
//! next to an owned aircraft, a small thread of the mod reads every source of the press about 100
//! times a second and counts each new press:
//!
//! - **Enter** on the keyboard (only while the game window has focus);
//! - **Y / Triangle** on the pad, from every place VIper reads a pad: the game's own pad devices
//!   (where a native DualSense under LARP shows up), GameInput, and XInput plus the raw buttons input
//!   mods publish on the bus.
//!
//! The game's own enter control (`INPUT_ENTER`, whatever it is bound to) is read on the mod's tick
//! as well ([`crate::hangar`]). The thread runs only while [`arm`]ed and stops on [`shutdown`].

use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, AtomicUsize, Ordering::*};

/// Where a press came from (bits, so one physical press seen by several sources is one event).
pub const SRC_KEY_ENTER: u32 = 1;
pub const SRC_PAD_DEVICE: u32 = 2;
pub const SRC_GAMEINPUT: u32 = 4;
pub const SRC_XINPUT_BUS: u32 = 8;
pub const SRC_GAME_CONTROL: u32 = 16;

const VK_RETURN: i32 = 0x0D;
const POLL_MS: u32 = 10;
const IDLE_MS: u32 = 100;

static ARMED: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
/// 0 = no thread, 1 = starting/running, 2 = could not start.
static THREAD: AtomicU8 = AtomicU8::new(0);
static THREAD_HANDLE: AtomicUsize = AtomicUsize::new(0);
/// Sources of the presses seen since the last [`take`] (0: none).
static PENDING: AtomicU32 = AtomicU32::new(0);

/// Names of the sources in `bits`, for the log.
pub fn names(bits: u32) -> alloc::string::String {
    let mut out = alloc::string::String::new();
    for (b, n) in [
        (SRC_KEY_ENTER, "Enter key"),
        (SRC_PAD_DEVICE, "pad Y/Triangle (game pad device)"),
        (SRC_GAMEINPUT, "pad Y/Triangle (GameInput)"),
        (SRC_XINPUT_BUS, "pad Y/Triangle (XInput/bus)"),
        (SRC_GAME_CONTROL, "game enter control"),
    ] {
        if bits & b != 0 {
            if !out.is_empty() {
                out.push_str(" + ");
            }
            out.push_str(n);
        }
    }
    if out.is_empty() {
        out.push_str("none");
    }
    out
}

/// The sources held down now (pure part of the thread's poll).
fn read_now(now_ms: u64) -> u32 {
    let mut held = 0;
    let focused = viper::host::focused_window().is_some();
    if focused && viper::host::async_key_down(VK_RETURN) {
        held |= SRC_KEY_ENTER;
    }
    let y = viper::pad::BTN_Y;
    if viper::pad::read_game_devices().is_some_and(|p| p.buttons & y != 0) {
        held |= SRC_PAD_DEVICE;
    }
    if viper::pad::read_gameinput().is_some_and(|g| g.to_pad_state().buttons & y != 0) {
        held |= SRC_GAMEINPUT;
    }
    // XInput and the bus (checks focus itself).
    if viper::pad::read_game_pad(now_ms).buttons & y != 0 {
        held |= SRC_XINPUT_BUS;
    }
    held
}

/// New presses: sources down now that were up on the last read.
pub fn rising(prev: u32, now: u32) -> u32 {
    now & !prev
}

/// Starts watching (the thread is started on first use). Presses already held when arming don't
/// count: a source must be seen up first.
pub fn arm() {
    if !ARMED.swap(true, AcqRel) {
        PENDING.store(0, Release);
    }
    start_thread();
}

/// Stops watching (the thread idles).
pub fn disarm() {
    ARMED.store(false, Release);
    PENDING.store(0, Release);
}

/// The sources of the presses seen since the last call (0: none).
pub fn take() -> u32 {
    PENDING.swap(0, AcqRel)
}

/// Whether the thread is running (false: presses come only from the game's enter control).
pub fn thread_running() -> bool {
    THREAD.load(Acquire) == 1
}

unsafe extern "system" fn run(_: *mut c_void) -> u32 {
    let Some(sleep) = kernel("Sleep") else { return 0 };
    let sleep: unsafe extern "system" fn(u32) = core::mem::transmute::<*const c_void, unsafe extern "system" fn(u32)>(sleep);
    let tick = kernel("GetTickCount64").map(|p| core::mem::transmute::<*const c_void, unsafe extern "system" fn() -> u64>(p));
    let mut prev = 0u32;
    let mut was_armed = false;
    while !STOP.load(Acquire) {
        if !ARMED.load(Acquire) {
            was_armed = false;
            sleep(IDLE_MS);
            continue;
        }
        let now = tick.map(|t| t()).unwrap_or(0);
        let held = read_now(now);
        if !was_armed {
            // Whatever is held at arming time is taken as held from before: not a new press.
            was_armed = true;
            prev = held;
        }
        let new = rising(prev, held);
        if new != 0 {
            PENDING.fetch_or(new, AcqRel);
        }
        prev = held;
        sleep(POLL_MS);
    }
    0
}

unsafe fn kernel(name: &str) -> Option<*const c_void> {
    viper::host::resolve_proc("kernelbase.dll", name).or_else(|| viper::host::resolve_proc("kernel32.dll", name))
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
    // SAFETY: CreateThread with a plain function and no argument; the thread only reads atomics,
    // the pad sources and key state, and exits on STOP (set and waited for in `shutdown`).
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
            viper::log!("aircraft-tools: couldn't start the enter-press reader; presses come only from the game's enter control");
        }
    }
}

/// Stops the thread and waits for it (the mod's DLL may be unloaded right after).
pub fn shutdown() {
    disarm();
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_new_presses_count() {
        assert_eq!(rising(0, SRC_KEY_ENTER), SRC_KEY_ENTER);
        // Held from before: not a new press.
        assert_eq!(rising(SRC_KEY_ENTER, SRC_KEY_ENTER), 0);
        // Released: nothing.
        assert_eq!(rising(SRC_PAD_DEVICE, 0), 0);
        // A pad press while Enter stays held.
        assert_eq!(rising(SRC_KEY_ENTER, SRC_KEY_ENTER | SRC_PAD_DEVICE), SRC_PAD_DEVICE);
    }

    #[test]
    fn source_names() {
        assert_eq!(names(0), "none");
        assert_eq!(names(SRC_KEY_ENTER | SRC_GAME_CONTROL), "Enter key + game enter control");
    }
}
