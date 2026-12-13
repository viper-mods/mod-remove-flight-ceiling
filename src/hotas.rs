//! HOTAS Check: reads joysticks and throttles (Logitech/Saitek X56 and other DirectInput/HID game
//! controllers) through Windows' joystick API (winmm `joyGetPosEx`) and shows their axes and
//! buttons live. Read-only: it does not steer the aircraft yet. It tells which device and axis is
//! which, the first step towards mapping them to the flight controls.
//!
//! winmm reports up to 6 axes (X, Y, Z, R, U, V) and 32 buttons per device; the X56 stick and
//! throttle show up as two devices.
//!
//! 0.4.2: the check refreshes winmm's device table first (`joyConfigChanged`), logs every slot
//! (with the error of each one that doesn't answer) and each device's full capabilities, and
//! says so plainly when winmm lists a device but maps no axes or buttons on it (bobinson's X56:
//! both halves came back with 0 axes, 0 buttons and all-zero positions, while the DualSense read
//! fine). Such a device needs the HID path, the next step.
//!
//! 0.4.3: that HID path is [`crate::hid`]. The HOTAS page shows each device through winmm when
//! winmm reads it and through HID otherwise, and Log Devices also writes every HID game
//! controller's full caps.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::hid;

/// One device's reading.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    pub index: u32,
    pub name: String,
    pub vid_pid: (u16, u16),
    pub axis_count: u32,
    /// X, Y, Z, R, U, V, each -100..=100 (centre 0).
    pub axes: [i32; 6],
    pub buttons: u32,
    /// POV hat in hundredths of a degree, `None` when centred.
    pub pov: Option<u32>,
    /// What winmm says the device has (`joyGetDevCapsW`).
    pub caps: Caps,
}

/// A device's capabilities as winmm reports them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Caps {
    pub num_axes: u32,
    pub max_axes: u32,
    pub num_buttons: u32,
    pub max_buttons: u32,
    /// `JOYCAPS_*` bits (HASZ, HASR, HASU, HASV, HASPOV, POV4DIR, POVCTS).
    pub flags: u32,
    /// (min, max) of X, Y, Z, R, U, V.
    pub ranges: [(u32, u32); 6],
    pub reg_key: String,
    pub oem: String,
}

const JOYCAPS_FLAGS: [(u32, &str); 7] = [
    (0x01, "Z"),
    (0x02, "R"),
    (0x04, "U"),
    (0x08, "V"),
    (0x10, "POV"),
    (0x20, "POV4DIR"),
    (0x40, "POVCTS"),
];

/// The `JOYCAPS_*` bits by name, e.g. `Z R POV POVCTS` (`-` for none).
pub fn caps_flags_line(flags: u32) -> String {
    let v: Vec<&str> = JOYCAPS_FLAGS.iter().filter(|(b, _)| flags & b != 0).map(|(_, n)| *n).collect();
    if v.is_empty() {
        String::from("-")
    } else {
        v.join(" ")
    }
}

/// Whether winmm lists the device but maps nothing on it (no axes and no buttons): its positions
/// are meaningless zeros.
pub fn unmapped(r: &Reading) -> bool {
    r.axis_count == 0 && r.caps.num_buttons == 0
}

/// One line with everything winmm says about a device (for bug reports).
pub fn caps_line(c: &Caps) -> String {
    let ranges: Vec<String> = AXIS_NAMES
        .iter()
        .zip(c.ranges.iter())
        .map(|(a, (lo, hi))| format!("{a}{lo}..{hi}"))
        .collect();
    format!(
        "axes {}/{} buttons {}/{} caps [{}] ranges [{}] regkey '{}' oem '{}'",
        c.num_axes,
        c.max_axes,
        c.num_buttons,
        c.max_buttons,
        caps_flags_line(c.flags),
        ranges.join(" "),
        c.reg_key,
        c.oem
    )
}

pub const AXIS_NAMES: [&str; 6] = ["X", "Y", "Z", "R", "U", "V"];

/// A raw 0..=65535 axis position as -100..=100.
pub fn axis_percent(raw: u32, min: u32, max: u32) -> i32 {
    if max <= min {
        return 0;
    }
    let raw = raw.clamp(min, max) as i64;
    let span = (max - min) as i64;
    (((raw - min as i64) * 200 + span / 2) / span - 100) as i32
}

/// The pressed buttons as 1-based numbers.
pub fn pressed_buttons(mask: u32) -> Vec<u32> {
    (0..32).filter(|b| mask & (1 << b) != 0).map(|b| b + 1).collect()
}

/// A short line for a device's axes, e.g. `X+12 Y-3 Z100`.
pub fn axes_line(r: &Reading) -> String {
    let n = (r.axis_count as usize).min(6);
    if n == 0 {
        return String::from("none");
    }
    let parts: Vec<String> = AXIS_NAMES[..n]
        .iter()
        .zip(r.axes.iter())
        .map(|(a, v)| format!("{a}{v:+}"))
        .collect();
    parts.join(" ")
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod imp {
    use super::*;
    use core::ffi::c_void;
    use core::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
    use viper::host::{find_export, find_module, resolve_proc};

    #[repr(C)]
    #[derive(Default)]
    struct JoyInfoEx {
        size: u32,
        flags: u32,
        x: u32,
        y: u32,
        z: u32,
        r: u32,
        u: u32,
        v: u32,
        buttons: u32,
        button_number: u32,
        pov: u32,
        reserved1: u32,
        reserved2: u32,
    }

    #[repr(C)]
    struct JoyCapsW {
        mid: u16,
        pid: u16,
        name: [u16; 32],
        x_min: u32,
        x_max: u32,
        y_min: u32,
        y_max: u32,
        z_min: u32,
        z_max: u32,
        num_buttons: u32,
        period_min: u32,
        period_max: u32,
        r_min: u32,
        r_max: u32,
        u_min: u32,
        u_max: u32,
        v_min: u32,
        v_max: u32,
        caps: u32,
        max_axes: u32,
        num_axes: u32,
        max_buttons: u32,
        reg_key: [u16; 32],
        oem_vxd: [u16; 260],
    }

    const JOY_RETURNALL: u32 = 0xFF;
    const JOY_RETURNPOVCTS: u32 = 0x200;
    const JOYERR_NOERROR: u32 = 0;
    const POV_CENTERED: u32 = 0xFFFF;

    type NumDevs = unsafe extern "system" fn() -> u32;
    type GetPosEx = unsafe extern "system" fn(u32, *mut JoyInfoEx) -> u32;
    type GetDevCaps = unsafe extern "system" fn(usize, *mut JoyCapsW, u32) -> u32;
    type LoadLibraryW = unsafe extern "system" fn(*const u16) -> *const u8;
    type ConfigChanged = unsafe extern "system" fn(u32) -> u32;

    // 0 = not tried, 1 = ready, 2 = unavailable.
    static STATE: AtomicU8 = AtomicU8::new(0);
    static FNS: [AtomicUsize; 3] = [AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0)];
    /// `joyConfigChanged` (optional).
    static CONFIG_CHANGED: AtomicUsize = AtomicUsize::new(0);

    unsafe fn winmm() -> Option<*const u8> {
        if let Some(b) = find_module("winmm.dll") {
            return Some(b);
        }
        let load: LoadLibraryW = core::mem::transmute::<*const c_void, LoadLibraryW>(
            resolve_proc("kernelbase.dll", "LoadLibraryW")
                .or_else(|| resolve_proc("kernel32.dll", "LoadLibraryW"))?,
        );
        let wide: Vec<u16> = "winmm.dll\0".encode_utf16().collect();
        let b = load(wide.as_ptr());
        (!b.is_null()).then_some(b)
    }

    fn fns() -> Option<(NumDevs, GetPosEx, GetDevCaps)> {
        // Only ever called from VIper's home thread, so no race on first use.
        if STATE.load(Ordering::Acquire) == 0 {
            let got = unsafe {
                winmm().and_then(|b| {
                    Some([
                        find_export(b, "joyGetNumDevs")? as usize,
                        find_export(b, "joyGetPosEx")? as usize,
                        find_export(b, "joyGetDevCapsW")? as usize,
                    ])
                })
            };
            match got {
                Some(f) => {
                    for (slot, p) in FNS.iter().zip(f) {
                        slot.store(p, Ordering::Relaxed);
                    }
                    let cc = unsafe { winmm().and_then(|b| find_export(b, "joyConfigChanged")) };
                    CONFIG_CHANGED.store(cc.map_or(0, |p| p as usize), Ordering::Relaxed);
                    STATE.store(1, Ordering::Release);
                    refresh();
                }
                None => {
                    viper::log!("aircraft-tools: winmm joystick API not available");
                    STATE.store(2, Ordering::Release);
                }
            }
        }
        if STATE.load(Ordering::Acquire) != 1 {
            return None;
        }
        // SAFETY: the addresses are these winmm exports, stored before state 1.
        unsafe {
            Some((
                core::mem::transmute::<usize, NumDevs>(FNS[0].load(Ordering::Relaxed)),
                core::mem::transmute::<usize, GetPosEx>(FNS[1].load(Ordering::Relaxed)),
                core::mem::transmute::<usize, GetDevCaps>(FNS[2].load(Ordering::Relaxed)),
            ))
        }
    }

    pub fn available() -> bool {
        fns().is_some()
    }

    /// Asks winmm to read the joystick configuration again (devices plugged in or remapped since
    /// it loaded). Returns whether it could.
    pub fn refresh() -> bool {
        let p = CONFIG_CHANGED.load(Ordering::Relaxed);
        if p == 0 {
            return false;
        }
        // SAFETY: winmm's joyConfigChanged(DWORD) -> MMRESULT.
        let f = unsafe { core::mem::transmute::<usize, ConfigChanged>(p) };
        unsafe { f(0) == JOYERR_NOERROR }
    }

    /// The winmm slots that didn't answer: (slot, error code). 165 = JOYERR_UNPLUGGED,
    /// 160/165/167 are the usual "nothing there" codes.
    pub fn silent_slots() -> Vec<(u32, u32)> {
        let Some((num, pos, _)) = fns() else { return Vec::new() };
        let n = unsafe { num() }.min(16);
        (0..n)
            .filter_map(|i| {
                let mut info = JoyInfoEx {
                    size: core::mem::size_of::<JoyInfoEx>() as u32,
                    flags: JOY_RETURNALL,
                    ..Default::default()
                };
                // SAFETY: `info` is a valid JOYINFOEX with its size set.
                let e = unsafe { pos(i, &mut info) };
                (e != JOYERR_NOERROR).then_some((i, e))
            })
            .collect()
    }

    fn wide(w: &[u16]) -> String {
        let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
        String::from_utf16_lossy(&w[..end])
    }

    /// Device names and ranges, read once per scan.
    pub fn read_all() -> Vec<Reading> {
        let Some((num, pos, caps)) = fns() else { return Vec::new() };
        let n = unsafe { num() }.min(16);
        let mut out = Vec::new();
        for i in 0..n {
            let mut info = JoyInfoEx {
                size: core::mem::size_of::<JoyInfoEx>() as u32,
                flags: JOY_RETURNALL | JOY_RETURNPOVCTS,
                ..Default::default()
            };
            // SAFETY: `info` is a valid JOYINFOEX with its size set.
            if unsafe { pos(i, &mut info) } != JOYERR_NOERROR {
                continue;
            }
            // SAFETY: JOYCAPSW is plain data; zeroed is a valid value.
            let mut c: JoyCapsW = unsafe { core::mem::zeroed() };
            let ok = unsafe { caps(i as usize, &mut c, core::mem::size_of::<JoyCapsW>() as u32) }
                == JOYERR_NOERROR;
            let (name, ranges, axis_count) = if ok {
                (
                    wide(&c.name),
                    [
                        (c.x_min, c.x_max),
                        (c.y_min, c.y_max),
                        (c.z_min, c.z_max),
                        (c.r_min, c.r_max),
                        (c.u_min, c.u_max),
                        (c.v_min, c.v_max),
                    ],
                    c.num_axes,
                )
            } else {
                (format!("Joystick {}", i + 1), [(0, 65535); 6], 6)
            };
            let raw = [info.x, info.y, info.z, info.r, info.u, info.v];
            let mut axes = [0i32; 6];
            for k in 0..6 {
                axes[k] = axis_percent(raw[k], ranges[k].0, ranges[k].1);
            }
            out.push(Reading {
                index: i,
                name: if name.is_empty() { format!("Joystick {}", i + 1) } else { name },
                vid_pid: if ok { (c.mid, c.pid) } else { (0, 0) },
                axis_count,
                axes,
                buttons: info.buttons,
                pov: (info.pov != POV_CENTERED && info.pov <= 36000).then_some(info.pov),
                caps: if ok {
                    Caps {
                        num_axes: c.num_axes,
                        max_axes: c.max_axes,
                        num_buttons: c.num_buttons,
                        max_buttons: c.max_buttons,
                        flags: c.caps,
                        ranges,
                        reg_key: wide(&c.reg_key),
                        oem: wide(&c.oem_vxd),
                    }
                } else {
                    Caps::default()
                },
            });
        }
        out
    }
}

#[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
mod imp {
    use super::*;
    pub fn available() -> bool {
        false
    }
    pub fn refresh() -> bool {
        false
    }
    pub fn silent_slots() -> Vec<(u32, u32)> {
        Vec::new()
    }
    pub fn read_all() -> Vec<Reading> {
        Vec::new()
    }
}

pub use imp::{available, read_all, refresh, silent_slots};

/// Logs every device's name, ids and current reading (for bug reports).
pub fn log_devices() -> usize {
    let refreshed = refresh();
    let all = read_all();
    viper::log!(
        "aircraft-tools: HOTAS check v{}, {} device(s) (winmm table refreshed: {refreshed})",
        env!("CARGO_PKG_VERSION"),
        all.len()
    );
    for r in &all {
        viper::log!(
            "  #{} '{}' vid={:04x} pid={:04x} axes={} [{}] buttons={:?} pov={:?}{}",
            r.index,
            r.name,
            r.vid_pid.0,
            r.vid_pid.1,
            r.axis_count,
            axes_line(r),
            pressed_buttons(r.buttons),
            r.pov,
            if unmapped(r) { " UNMAPPED: winmm lists it but maps no axes or buttons" } else { "" }
        );
        viper::log!("     {}", caps_line(&r.caps));
    }
    let silent = silent_slots();
    if !silent.is_empty() {
        let v: Vec<String> = silent.iter().map(|(i, e)| format!("#{i}:{e}")).collect();
        viper::log!("  slots without a device (slot:error): {}", v.join(" "));
    }
    all.len() + log_hid()
}

/// Opens every HID game controller again (read-only, shared), reads what they sent and logs their
/// full caps and current values. Returns how many there are.
/// The vendor id of Saitek (now Logitech) sticks and throttles such as the X56.
const SAITEK_VID: u16 = 0x0738;

fn log_hid() -> usize {
    if !hid::available() {
        viper::log!("  HID: hid.dll/setupapi.dll not available");
        return 0;
    }
    // Keep handles that are already open: reopening drops what they read, and a stick or throttle
    // that sends only when a control moves (the X56) then shows no report at all (0.4.5's log).
    let reopened = !hid::is_open();
    if reopened {
        hid::open();
    }
    let devs = if crate::flyloop::reader_running() {
        hid::snapshot()
    } else {
        hid::poll()
    };
    let n = devs.len();
    let scan = hid::scan();
    viper::log!(
        "  HID: {} interface(s) present, {n} read as joysticks ({})",
        scan.len(),
        if reopened { "opened just now: on-change devices show no report yet" } else { "open since the recording started" }
    );
    for (i, f) in scan.iter().enumerate() {
        viper::log!("  HID iface {i}: {}", f.line());
        // Logitech/Saitek (the X56 halves) that were left out: their full caps, to see why.
        if f.vid == SAITEK_VID && !f.accepted {
            if let Some(c) = &f.caps {
                for line in hid::caps_lines(c) {
                    viper::log!("     {line}");
                }
            }
        }
    }
    if !scan.iter().any(|f| f.vid == SAITEK_VID) {
        viper::log!("  HID: no interface with vid {SAITEK_VID:04x} (Logitech/Saitek X56) in the HID list");
    }
    for (i, d) in devs.iter().enumerate() {
        viper::log!(
            "  HID #{i} '{}' maker '{}' vid={:04x} pid={:04x} version={:04x} read: {}{}",
            d.name,
            d.maker,
            d.vid,
            d.pid,
            d.version,
            d.mode.name(),
            if d.note.is_empty() { String::new() } else { format!(" ({})", d.note) }
        );
        for line in hid::caps_lines(&d.caps) {
            viper::log!("     {line}");
        }
        let s = &d.state;
        viper::log!(
            "     now: reports {} axes [{}] hats [{}] buttons {:?}{}",
            s.reports,
            hid::axes_line(&s.axes),
            hid::hats_line(&s.hats),
            s.pressed(),
            match s.last_error {
                Some(e) => format!(" last HidP error {e:08x}"),
                None => String::new(),
            }
        );
        viper::log!("     moved through: {}", hid::travel_line(&s.axes));
        if !d.last_report.is_empty() {
            viper::log!("     last report: {}", hid::hex(&d.last_report));
        }
    }
    devs.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axes_scale_to_percent() {
        assert_eq!(axis_percent(0, 0, 65535), -100);
        assert_eq!(axis_percent(65535, 0, 65535), 100);
        assert_eq!(axis_percent(32767, 0, 65535), 0);
        assert_eq!(axis_percent(70000, 0, 65535), 100);
        assert_eq!(axis_percent(5, 10, 10), 0);
        assert_eq!(pressed_buttons(0b1001), [1, 4]);
        let r = Reading { axis_count: 3, axes: [12, -3, 100, 0, 0, 0], ..Default::default() };
        assert_eq!(axes_line(&r), "X+12 Y-3 Z+100");
        assert!(!unmapped(&r));
    }

    #[test]
    fn x56_as_bobinson_saw_it_reads_as_unmapped() {
        // winmm's answer for both X56 halves: no axes, no buttons, every position 0.
        let x56 = Reading {
            index: 0,
            name: String::from("Microsoft PC-joystick driver"),
            vid_pid: (0x0738, 0x2221),
            axis_count: 0,
            axes: [-100, -100, -100, -100, -100, -100],
            pov: Some(0),
            caps: Caps { ranges: [(0, 65535); 6], ..Default::default() },
            ..Default::default()
        };
        assert!(unmapped(&x56));
        // 0.4.0 printed "X-100" here, as if the stick were pushed fully left.
        assert_eq!(axes_line(&x56), "none");
        let pad = Reading { axis_count: 6, caps: Caps { num_axes: 6, num_buttons: 14, ..Default::default() }, ..Default::default() };
        assert!(!unmapped(&pad));
    }

    #[test]
    fn caps_are_spelled_out() {
        assert_eq!(caps_flags_line(0), "-");
        assert_eq!(caps_flags_line(0x01 | 0x02 | 0x10 | 0x40), "Z R POV POVCTS");
        let c = Caps {
            num_axes: 4,
            max_axes: 6,
            num_buttons: 17,
            max_buttons: 32,
            flags: 0x13,
            ranges: [(0, 65535); 6],
            reg_key: String::from("DINPUT.DLL"),
            oem: String::new(),
        };
        assert_eq!(
            caps_line(&c),
            "axes 4/6 buttons 17/32 caps [Z R POV] ranges [X0..65535 Y0..65535 Z0..65535 R0..65535 U0..65535 V0..65535] regkey 'DINPUT.DLL' oem ''"
        );
    }
}
