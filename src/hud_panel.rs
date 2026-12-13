//! Live 60 Hz Scaleform Aircraft Instrument Panel HUD (`movie/aircraft_hud.gfx`).
//!
//! Displays real-time Airspeed (kts & m/s), Mach (scaled to tuned transonic threshold), G-Load,
//! Altitude MSL / AGL, Vertical Speed, per-engine live RPM % bars (`E1..E4` straight from
//! `Comp18->engines[i]`), Airbrake %, Flaps %, and Flight Systems badges (`AB:MIL/ARM/WET`,
//! `REV THR`, `TAXI REV`, `GLIM`, `ENG OFF`, `RWR!`, `TAIL OUT`).

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering::*};

use crate::systems::SysStatus;

/// HUD anchor corner (`0 = Bottom-Right`, `1 = Top-Right`, `2 = Bottom-Left`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudPos {
    BottomRight = 0,
    TopRight = 1,
    BottomLeft = 2,
}

impl HudPos {
    pub fn from_i64(v: i64) -> Self {
        match v {
            1 => Self::TopRight,
            2 => Self::BottomLeft,
            _ => Self::BottomRight,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::BottomRight => Self::TopRight,
            Self::TopRight => Self::BottomLeft,
            Self::BottomLeft => Self::BottomRight,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::BottomRight => "Bottom-Right",
            Self::TopRight => "Top-Right",
            Self::BottomLeft => "Bottom-Left",
        }
    }
}

/// Snapshot of live telemetry fed to `aircraft_hud.gfx`.
#[derive(Clone, Debug)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct HudData {
    pub speed_ms: f32,
    pub alt_msl: f32,
    pub alt_agl: f32,
    pub vs_ms: f32,
    pub ceiling_removed: bool,
    pub mach_speed_ms: u16,
    pub ab_switch_cfg: bool,
    pub sys: SysStatus,
    pub engines: [(u8, u8); 4], // (pct 0..150, state: 0=off, 1=norm, 2=wet, 3=rev)
    pub engine_count: u8,
}

/// Packs per-engine states (`2 bits` each in bits `0..7`), `abMode` (`bits 8..11`), and
/// `revMode` (`bits 12..15`) for `root.setEngines` in `aircraft_hud.gfx`.
pub fn pack_engine_states_ab_rev(d: &HudData) -> i32 {
    let mut v = 0i32;
    for i in 0..4 {
        v |= ((d.engines[i].1 & 3) as i32) << (i * 2);
    }
    v |= (ab_mode(d) & 0xF) << 8;
    v |= (rev_mode(d) & 0xF) << 12;
    v
}

/// Packs active status flags bitmask for `aircraft_hud.gfx`:
/// `1=glim, 2=eng_off, 4=rwr, 8=tail_out, 16=ceil_unlim`.
pub fn pack_flags(d: &HudData) -> i32 {
    let mut f = 0i32;
    if d.sys.glim_override {
        f |= 1;
    }
    if d.sys.engine_master_off {
        f |= 2;
    }
    if d.sys.rwr_active {
        f |= 4;
    }
    if d.sys.heli_tail_cut {
        f |= 8;
    }
    if d.ceiling_removed {
        f |= 16;
    }
    f
}

/// Computes `abMode` (`0=none, 1=MIL, 2=ARM, 3=WET`).
pub fn ab_mode(d: &HudData) -> i32 {
    if !d.sys.is_plane || !d.sys.is_jet || !d.ab_switch_cfg {
        return 0;
    }
    if d.sys.ab_wet_active {
        3
    } else if d.sys.ab_switch_on {
        2
    } else {
        1
    }
}

/// Computes `revMode` (`0=none, 1=REV THR, 2=TAXI REV`).
pub fn rev_mode(d: &HudData) -> i32 {
    if !d.sys.is_plane {
        return 0;
    }
    if d.sys.taxi_rev_on {
        2
    } else if d.sys.rev_thrust_on {
        1
    } else {
        0
    }
}

/// Diagnostic stats for test-hook logs.
static PANEL_LOAD_OK: AtomicBool = AtomicBool::new(false);
static PANEL_VISIBLE: AtomicBool = AtomicBool::new(false);
static PANEL_PUSHES: AtomicU32 = AtomicU32::new(0);
static PANEL_LAST_MS: AtomicU64 = AtomicU64::new(0);
static PANEL_POS_MODE: AtomicU8 = AtomicU8::new(0);

#[cfg(feature = "test-hook")]
pub fn diag_stats() -> (bool, bool, u32) {
    (
        PANEL_LOAD_OK.load(Relaxed),
        PANEL_VISIBLE.load(Relaxed),
        PANEL_PUSHES.load(Relaxed),
    )
}

pub fn hide() {
    imp::hide();
}

pub fn shutdown() {
    imp::shutdown();
}

pub fn update(now_ms: u64, pos: HudPos, data: &HudData) {
    imp::update(now_ms, pos, data);
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod imp {
    use super::*;
    use alloc::format;
    use core::cell::UnsafeCell;
    use viper_rt::link;
    use viper_rt::ui::{self, Arg as MovieArg};

    const HUD_GFX: &[u8] = include_bytes!("../movie/aircraft_hud.gfx");
    const MIN_PUSH_MS: u64 = 33; // ~30 Hz live Scaleform pushes (bar animation interpolates at 60 FPS inside SWF)

    struct MovieSlot(UnsafeCell<Option<ui::Movie>>);
    unsafe impl Sync for MovieSlot {}

    static LOCK: AtomicBool = AtomicBool::new(false);
    static SLOT: MovieSlot = MovieSlot(UnsafeCell::new(None));
    static FAILED: AtomicBool = AtomicBool::new(false);
    static LAST_UI_W: AtomicU32 = AtomicU32::new(0);
    static LAST_UI_H: AtomicU32 = AtomicU32::new(0);

    fn with_movie<R>(f: impl FnOnce(&mut Option<ui::Movie>) -> R) -> Option<R> {
        if LOCK.swap(true, Acquire) {
            return None;
        }
        // SAFETY: exclusive under spin/try-lock `LOCK`.
        let r = f(unsafe { &mut *SLOT.0.get() });
        LOCK.store(false, Release);
        Some(r)
    }

    pub fn hide() {
        if !PANEL_VISIBLE.swap(false, AcqRel) {
            return;
        }
        let _ = with_movie(|slot| {
            if let Some(mv) = slot.as_mut() {
                let _ = mv.call("root.setVisible", &[MovieArg::Bool(false)]);
                mv.hide();
            }
        });
    }

    pub fn shutdown() {
        hide();
        let _ = with_movie(|slot| {
            if let Some(mv) = slot.take() {
                mv.park();
            }
        });
        PANEL_LOAD_OK.store(false, Release);
        FAILED.store(false, Release);
    }

    pub fn update(now_ms: u64, pos: HudPos, d: &HudData) {
        if FAILED.load(Acquire) {
            return;
        }
        let need_load = with_movie(|slot| slot.is_none()).unwrap_or(false);
        if need_load {
            let (slot_idx, _) = link::slot();
            // SAFETY: called on VIper's home thread; `HUD_GFX` is embedded valid GFX.
            match unsafe { ui::Movie::load_bytes(HUD_GFX, slot_idx) } {
                Ok(mv) => {
                    let _ = with_movie(|slot| *slot = Some(mv));
                    PANEL_LOAD_OK.store(true, Release);
                    LAST_UI_W.store(0, Relaxed);
                    LAST_UI_H.store(0, Relaxed);
                    viper::log!("aircraft-tools: Scaleform Instrument Panel loaded ({} bytes)", HUD_GFX.len());
                }
                Err(e) => {
                    viper::log!("aircraft-tools: failed to load aircraft_hud.gfx: {e}");
                    FAILED.store(true, Release);
                    return;
                }
            }
            return;
        }

        let last_ms = PANEL_LAST_MS.load(Relaxed);
        let was_visible = PANEL_VISIBLE.load(Acquire);
        if was_visible && now_ms.saturating_sub(last_ms) < MIN_PUSH_MS {
            return;
        }

        // SAFETY: called on VIper's home thread.
        let (ui_w, ui_h) = unsafe { ui::ui_size() }.unwrap_or((1920.0, 1080.0));
        let prev_w = f32::from_bits(LAST_UI_W.load(Relaxed));
        let prev_h = f32::from_bits(LAST_UI_H.load(Relaxed));
        let pos_u8 = pos as u8;
        let need_layout = (ui_w - prev_w).abs() > 0.5
            || (ui_h - prev_h).abs() > 0.5
            || PANEL_POS_MODE.load(Relaxed) != pos_u8;

        let spd_ms = if d.speed_ms.is_finite() { d.speed_ms.max(0.0) } else { 0.0 };
        let spd_kts = (spd_ms * 1.943844 + 0.5) as i32;
        let spd_ms_i = (spd_ms + 0.5) as i32;
        let mach_ref = (d.mach_speed_ms as f32).max(50.0);
        let mach_x100 = ((spd_ms / mach_ref).clamp(0.0, 9.99) * 100.0 + 0.5) as i32;

        let g_val = if d.sys.g_load.is_finite() { d.sys.g_load } else { 1.0 };
        let g_state = if d.sys.overg_warn {
            2
        } else if g_val.abs() >= 6.0 {
            1
        } else {
            0
        };
        let g_str = if d.sys.overg_warn {
            format!("{:.1}G!", g_val)
        } else {
            format!("{:.1}G", g_val)
        };

        let alt_i = if d.alt_msl.is_finite() { d.alt_msl as i32 } else { 0 };
        let agl_i = if d.alt_agl.is_finite() { d.alt_agl as i32 } else { alt_i };
        let vs_i = if d.vs_ms.is_finite() { d.vs_ms as i32 } else { 0 };
        let alt_str = format!("ALT {alt_i}m");
        let agl_str = format!("AGL {agl_i}m");
        let vs_str = format!("V/S {vs_i:+} m/s");
        let vs_sign = if vs_i > 1 { 1 } else if vs_i < -1 { -1 } else { 0 };
        let num_eng = d.engine_count.min(4) as i32;

        let brk_pct = (d.sys.airbrake.clamp(0.0, 1.0) * 100.0 + 0.5) as i32;
        let flp_pct = (d.sys.flaps.clamp(0.0, 1.0) * 100.0 + 0.5) as i32;
        let eng_packed = pack_engine_states_ab_rev(d);
        let flags = pack_flags(d);

        let res = with_movie(|slot| {
            let Some(mv) = slot.as_mut() else {
                return (false, false, false);
            };
            if !mv.ready() {
                return (false, false, false);
            }
            let l_ok = if need_layout {
                match mv.call(
                    "root.setLayout",
                    &[
                        MovieArg::Num(ui_w as f64),
                        MovieArg::Num(ui_h as f64),
                        MovieArg::Int(pos_u8 as i32),
                    ],
                ) {
                    Ok(_) => true,
                    Err(e) => {
                        viper::log!("aircraft-tools: HUD setLayout err: {e:?}");
                        false
                    }
                }
            } else {
                false
            };
            let s_ok = if !was_visible {
                if let Err(e) = mv.show() {
                    viper::log!("aircraft-tools: HUD show err: {e:?}");
                    return (l_ok, false, false);
                }
                if let Err(e) = mv.call("root.setVisible", &[MovieArg::Bool(true)]) {
                    viper::log!("aircraft-tools: HUD setVisible err: {e:?}");
                }
                true
            } else {
                false
            };
            let f_ok = mv.call(
                "root.setFlight",
                &[
                    MovieArg::Int(spd_kts),
                    MovieArg::Int(spd_ms_i),
                    MovieArg::Int(mach_x100),
                    MovieArg::Str(&g_str),
                    MovieArg::Int(g_state),
                    MovieArg::Str(&alt_str),
                ],
            );
            let c_ok = mv.call(
                "root.setClimb",
                &[
                    MovieArg::Str(&agl_str),
                    MovieArg::Str(&vs_str),
                    MovieArg::Int(vs_sign),
                    MovieArg::Int(brk_pct),
                    MovieArg::Int(flp_pct),
                    MovieArg::Int(flags),
                ],
            );
            let e_ok = mv.call(
                "root.setEngines",
                &[
                    MovieArg::Int(d.engines[0].0 as i32),
                    MovieArg::Int(d.engines[1].0 as i32),
                    MovieArg::Int(d.engines[2].0 as i32),
                    MovieArg::Int(d.engines[3].0 as i32),
                    MovieArg::Int(eng_packed),
                    MovieArg::Int(num_eng),
                ],
            );
            let u_ok = match (f_ok, c_ok, e_ok) {
                (Ok(_), Ok(_), Ok(_)) => true,
                (fr, cr, er) => {
                    if PANEL_PUSHES.load(Relaxed) == 0 && !was_visible {
                        viper::log!(
                            "aircraft-tools: HUD call err: flight={:?} climb={:?} engines={:?}",
                            fr.err(),
                            cr.err(),
                            er.err()
                        );
                    }
                    false
                }
            };
            (l_ok, s_ok, u_ok)
        });

        if let Some((l_ok, s_ok, u_ok)) = res {
            if l_ok {
                LAST_UI_W.store(ui_w.to_bits(), Relaxed);
                LAST_UI_H.store(ui_h.to_bits(), Relaxed);
                PANEL_POS_MODE.store(pos_u8, Relaxed);
            }
            if s_ok {
                PANEL_VISIBLE.store(true, Release);
            }
            if u_ok {
                PANEL_LAST_MS.store(now_ms, Relaxed);
                PANEL_PUSHES.fetch_add(1, Relaxed);
            }
        }
    }
}

#[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
mod imp {
    use super::*;
    pub fn hide() {
        PANEL_VISIBLE.store(false, Release);
    }
    pub fn shutdown() {
        hide();
    }
    pub fn update(now_ms: u64, pos: HudPos, _d: &HudData) {
        PANEL_LOAD_OK.store(true, Release);
        PANEL_VISIBLE.store(true, Release);
        PANEL_POS_MODE.store(pos as u8, Relaxed);
        PANEL_LAST_MS.store(now_ms, Relaxed);
        PANEL_PUSHES.fetch_add(1, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_states_and_flags_pack_cleanly() {
        let engs = [(85, 1), (0, 0), (100, 2), (60, 3)];
        let mut sys = SysStatus::default();
        sys.is_plane = true;
        sys.is_jet = true;
        sys.ab_wet_active = true;
        sys.taxi_rev_on = true;
        sys.glim_override = true;
        sys.rwr_active = true;
        let d = HudData {
            speed_ms: 82.0,
            alt_msl: 400.0,
            alt_agl: 350.0,
            vs_ms: 5.0,
            ceiling_removed: true,
            mach_speed_ms: 80,
            ab_switch_cfg: true,
            sys,
            engines: engs,
            engine_count: 2,
        };
        assert_eq!(ab_mode(&d), 3);
        assert_eq!(rev_mode(&d), 2);
        assert_eq!(pack_flags(&d), 1 | 4 | 16);
        let packed = pack_engine_states_ab_rev(&d);
        assert_eq!(packed & 3, 1);
        assert_eq!((packed >> 2) & 3, 0);
        assert_eq!((packed >> 4) & 3, 2);
        assert_eq!((packed >> 6) & 3, 3);
        assert_eq!((packed >> 8) & 0xF, 3);
        assert_eq!((packed >> 12) & 0xF, 2);
    }
}
