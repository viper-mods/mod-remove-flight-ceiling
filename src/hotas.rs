//! HOTAS Check: reads joysticks and throttles (Logitech/Saitek X56 and other DirectInput/HID game
//! controllers) through Windows' joystick API (winmm `joyGetPosEx`) and shows their axes and
//! buttons live. Read-only: it does not steer the aircraft yet. It tells which device and axis is
//! which, the first step towards mapping them to the flight controls.
//!
//! winmm reports up to 6 axes (X, Y, Z, R, U, V) and 32 buttons per device; the X56 stick and
//! throttle show up as two devices.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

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
    let n = (r.axis_count as usize).clamp(1, 6);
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

    // 0 = not tried, 1 = ready, 2 = unavailable.
    static STATE: AtomicU8 = AtomicU8::new(0);
    static FNS: [AtomicUsize; 3] = [AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0)];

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
                    STATE.store(1, Ordering::Release);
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
                let end = c.name.iter().position(|&w| w == 0).unwrap_or(c.name.len());
                (
                    String::from_utf16_lossy(&c.name[..end]),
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
    pub fn read_all() -> Vec<Reading> {
        Vec::new()
    }
}

pub use imp::{available, read_all};

/// Logs every device's name, ids and current reading (for bug reports).
pub fn log_devices() -> usize {
    let all = read_all();
    viper::log!("aircraft-tools: HOTAS check, {} device(s)", all.len());
    for r in &all {
        viper::log!(
            "  #{} '{}' vid={:04x} pid={:04x} axes={} [{}] buttons={:?} pov={:?}",
            r.index,
            r.name,
            r.vid_pid.0,
            r.vid_pid.1,
            r.axis_count,
            axes_line(r),
            pressed_buttons(r.buttons),
            r.pov
        );
    }
    all.len()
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
    }
}
