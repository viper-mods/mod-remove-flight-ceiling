//! HOTAS Flight: what the stick, throttle and their buttons do in an aircraft.
//!
//! This part is plain Rust (no game, no Windows): the bindings and their settings, how they are
//! stored, and how one reading of the devices becomes flight inputs. [`crate::inject`] feeds those
//! inputs to the game, [`crate::flyloop`] reads the devices and runs this about 250 times a second.
//!
//! - **Axes**: roll, pitch, yaw and throttle, each from any axis of any HID game controller, with
//!   invert, a deadzone and a response curve. Roll and pitch go to the game's `VEH_FLY_ROLL_LR` and
//!   `VEH_FLY_PITCH_UD` (-1..1), yaw to `VEH_FLY_YAW_LEFT` / `_RIGHT` (0..1 each), throttle to
//!   `VEH_FLY_THROTTLE_UP` / `_DOWN` (0..1 each), the actions planes and helicopters read.
//! - **Throttle**: in a plane the lever goes from idle (back) to full power (forward). In a
//!   helicopter it is the collective: by default its middle holds altitude, forward climbs, back
//!   descends ("Helicopter: Centre Hovers"); off, the lever works as in a plane.
//! - **Buttons**: any HOTAS button or hat direction can press a controller button (A, B, X, Y,
//!   bumpers, triggers, sticks, View, Menu, D-pad), so it does in the aircraft whatever that pad
//!   button does there (landing gear, weapons, flares, camera...).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::hid::{self, Device};

// --- What can be bound --------------------------------------------------------------------------

/// The flight, camera & aircraft-systems axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Func {
    Roll = 0,
    Pitch = 1,
    Yaw = 2,
    Throttle = 3,
    CamX = 4,
    CamY = 5,
    ThrottleRight = 6,
    Airbrake = 7,
    Flaps = 8,
    RotorRpm = 9,
}

pub const FUNCS: [Func; 10] = [
    Func::Roll,
    Func::Pitch,
    Func::Yaw,
    Func::Throttle,
    Func::ThrottleRight,
    Func::CamX,
    Func::CamY,
    Func::Airbrake,
    Func::Flaps,
    Func::RotorRpm,
];

impl Func {
    pub fn name(self) -> &'static str {
        match self {
            Func::Roll => "Roll",
            Func::Pitch => "Pitch",
            Func::Yaw => "Yaw (Rudder)",
            Func::Throttle => "Throttle (Left)",
            Func::CamX => "Camera Orbit X",
            Func::CamY => "Camera Orbit Y",
            Func::ThrottleRight => "Throttle Right",
            Func::Airbrake => "Airbrake Axis",
            Func::Flaps => "Flaps Axis",
            Func::RotorRpm => "Heli Rotor RPM",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Func::Roll => "roll",
            Func::Pitch => "pitch",
            Func::Yaw => "yaw",
            Func::Throttle => "throttle",
            Func::CamX => "cam_x",
            Func::CamY => "cam_y",
            Func::ThrottleRight => "throttle_right",
            Func::Airbrake => "airbrake",
            Func::Flaps => "flaps",
            Func::RotorRpm => "rotor_rpm",
        }
    }
    /// Whether this axis is a 0..1 lever (not centred around 0).
    pub fn is_lever(self) -> bool {
        matches!(
            self,
            Func::Throttle | Func::ThrottleRight | Func::Airbrake | Func::Flaps | Func::RotorRpm
        )
    }
}

/// Bindable Aircraft Tools / Flight Systems HOTAS button actions (non-gamepad direct actions).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModAction {
    CamFollow = 0,
    Afterburner = 1,
    Airbrake = 2,
    FlapsDown = 3,
    FlapsUp = 4,
    RevThrust = 5,
    Eng1 = 6,
    Eng2 = 7,
    Eng3 = 8,
    Eng4 = 9,
    GlimOverride = 10,
    Flares = 11,
    Chaff = 12,
    HeliGov = 13,
    HeliTailCut = 14,
    EngineMaster = 15,
    TaxiReverse = 16,
}

pub const MOD_ACTIONS: [ModAction; 17] = [
    ModAction::CamFollow,
    ModAction::EngineMaster,
    ModAction::TaxiReverse,
    ModAction::Afterburner,
    ModAction::Airbrake,
    ModAction::FlapsDown,
    ModAction::FlapsUp,
    ModAction::RevThrust,
    ModAction::GlimOverride,
    ModAction::Flares,
    ModAction::Chaff,
    ModAction::HeliGov,
    ModAction::HeliTailCut,
    ModAction::Eng1,
    ModAction::Eng2,
    ModAction::Eng3,
    ModAction::Eng4,
];

impl ModAction {
    pub fn name(self) -> &'static str {
        match self {
            ModAction::CamFollow => "Toggle Follow Camera",
            ModAction::Afterburner => "Afterburner Switch",
            ModAction::Airbrake => "Airbrake",
            ModAction::FlapsDown => "Flaps Down (+1 stage)",
            ModAction::FlapsUp => "Flaps Up (-1 stage)",
            ModAction::RevThrust => "Thrust Reversers",
            ModAction::Eng1 => "Engine 1 Shutoff",
            ModAction::Eng2 => "Engine 2 Shutoff",
            ModAction::Eng3 => "Engine 3 Shutoff",
            ModAction::Eng4 => "Engine 4 Shutoff",
            ModAction::GlimOverride => "G-Limiter Override",
            ModAction::Flares => "Deploy IR Flares",
            ModAction::Chaff => "Deploy Chaff",
            ModAction::HeliGov => "Heli Rotor Governor",
            ModAction::HeliTailCut => "Cut Tail Rotor",
            ModAction::EngineMaster => "Engine Master Switch",
            ModAction::TaxiReverse => "Plane Taxi Reverse Gear",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            ModAction::CamFollow => "cam_follow",
            ModAction::Afterburner => "afterburner",
            ModAction::Airbrake => "airbrake",
            ModAction::FlapsDown => "flaps_down",
            ModAction::FlapsUp => "flaps_up",
            ModAction::RevThrust => "rev_thrust",
            ModAction::Eng1 => "eng1",
            ModAction::Eng2 => "eng2",
            ModAction::Eng3 => "eng3",
            ModAction::Eng4 => "eng4",
            ModAction::GlimOverride => "glim_override",
            ModAction::Flares => "flares",
            ModAction::Chaff => "chaff",
            ModAction::HeliGov => "heli_gov",
            ModAction::HeliTailCut => "heli_tail_cut",
            ModAction::EngineMaster => "engine_master",
            ModAction::TaxiReverse => "taxi_reverse",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            ModAction::CamFollow => "Switches Follow Camera (Auto-Recenter) ON/OFF mid-flight",
            ModAction::Afterburner => "2-stage jet afterburner switch (Dry MIL vs Wet AB; toggle or hold)",
            ModAction::Airbrake => "Deploys/retracts animated airbrakes (toggle or hold)",
            ModAction::FlapsDown => "Extends flaps one stage (0% -> 33% -> 66% -> 100%)",
            ModAction::FlapsUp => "Retracts flaps one stage (100% -> 66% -> 33% -> 0%)",
            ModAction::RevThrust => "Engages airliner/jet thrust reversers (toggle or hold)",
            ModAction::Eng1 => "Shuts down or restarts Engine 1 individually",
            ModAction::Eng2 => "Shuts down or restarts Engine 2 individually",
            ModAction::Eng3 => "Shuts down or restarts Engine 3 individually",
            ModAction::Eng4 => "Shuts down or restarts Engine 4 individually",
            ModAction::GlimOverride => "F-18 stick paddle: disables FBW & rate limiters (hold or toggle)",
            ModAction::Flares => "Launches IR flares salvo & seduces incoming homing missiles",
            ModAction::Chaff => "Launches chaff burst & breaks homing missile radar lock",
            ModAction::HeliGov => "Toggles helicopter Rotor Governor (Auto vs Manual Rotor RPM)",
            ModAction::HeliTailCut => "Cuts/restores helicopter tail rotor for spinout/autorotation practice",
            ModAction::EngineMaster => "Turns helicopter/plane engines ON or OFF (pairs with Manual Cold Start)",
            ModAction::TaxiReverse => "Toggles plane ground Taxi Reverse Gear for backing up on the runway",
        }
    }
    pub fn bit(self) -> u32 {
        1u32 << (self as usize)
    }
}

/// One controller button the HOTAS can press: its name and the game's pad button index
/// (`CPadDevice` bit / `analog[]` slot; 0 and 1 are the triggers, which have no bit).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PadTarget {
    pub name: &'static str,
    pub key: &'static str,
    pub index: u8,
    pub hint: &'static str,
}

/// Every pad button, in the order the Buttons page lists them. Indices from the game's pad update
/// (`Pad_Update`, 0x1407A4150: GameInput button bit -> `Pad_SetButton(pad, index, ...)`).
/// Hints match GTA VI's live-verified aircraft bindings (Scarlett 1.0.2.1).
pub const PAD_TARGETS: [PadTarget; 16] = [
    PadTarget { name: "RB / R1", key: "rb", index: 3, hint: "Fire weapons / target right" },
    PadTarget { name: "LB / L1", key: "lb", index: 2, hint: "Aim / target left / weapon wheel" },
    PadTarget { name: "D-pad Right", key: "dright", index: 13, hint: "Switch weapons / VTOL / lights" },
    PadTarget { name: "Y / Triangle", key: "y", index: 4, hint: "Enter / exit aircraft" },
    PadTarget { name: "L3", key: "l3", index: 9, hint: "Landing gear / horn" },
    PadTarget { name: "X / Square", key: "x", index: 7, hint: "Change camera view / yaw left" },
    PadTarget { name: "R3", key: "r3", index: 10, hint: "Look behind" },
    PadTarget { name: "A / Cross", key: "a", index: 6, hint: "Handbrake / drop projectile" },
    PadTarget { name: "B / Circle", key: "b", index: 5, hint: "Yaw right / duck" },
    PadTarget { name: "LT / L2", key: "lt", index: 0, hint: "Brake / throttle down" },
    PadTarget { name: "RT / R2", key: "rt", index: 1, hint: "Throttle up (aircraft, not weapons)" },
    PadTarget { name: "View / Share", key: "view", index: 8, hint: "Map / View" },
    PadTarget { name: "Menu / Options", key: "menu", index: 11, hint: "Pause menu" },
    PadTarget { name: "D-pad Up", key: "dup", index: 12, hint: "D-pad Up" },
    PadTarget { name: "D-pad Down", key: "ddown", index: 14, hint: "D-pad Down" },
    PadTarget { name: "D-pad Left", key: "dleft", index: 15, hint: "D-pad Left" },
];

/// An axis of a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AxisSrc {
    pub vid: u16,
    pub pid: u16,
    pub page: u16,
    pub usage: u16,
}

/// A button (1..) or a hat direction ([`HAT_BASE`] + 10 x hat + 0 up / 1 right / 2 down / 3 left)
/// of a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BtnSrc {
    pub vid: u16,
    pub pid: u16,
    pub n: u16,
}

pub const HAT_BASE: u16 = 1000;

/// The Logitech / Saitek X-56 Rhino: stick and throttle.
pub const X56_VID: u16 = 0x0738;
pub const X56_STICK: u16 = 0x2221;
pub const X56_THROTTLE: u16 = 0xa221;

/// A device's short name for the menu: the X-56 halves by name, others by product id.
pub fn device_short(vid: u16, pid: u16) -> String {
    match (vid, pid) {
        (X56_VID, X56_STICK) => String::from("Stick"),
        (X56_VID, X56_THROTTLE) => String::from("Throttle"),
        _ => format!("Dev {pid:04x}"),
    }
}

impl AxisSrc {
    pub fn is_x56_throttle_lever(&self) -> bool {
        self.vid == X56_VID
            && self.pid == X56_THROTTLE
            && self.page == hid::PAGE_GENERIC
            && matches!(self.usage, 0x30 | 0x31)
    }
    pub fn label(&self) -> String {
        format!("{} {}", device_short(self.vid, self.pid), hid::axis_name(self.page, self.usage))
    }
    /// Friendly label for menus: names X-56 Stick thumb-stick / twist and Combined vs Split throttle levers.
    pub fn label_for(&self, throttle_combined: bool) -> String {
        if self.vid == X56_VID && self.pid == X56_STICK && self.page == hid::PAGE_GENERIC {
            return match self.usage {
                0x30 => String::from("Stick X"),
                0x31 => String::from("Stick Y"),
                0x33 => String::from("Stick Thumb X"),
                0x34 => String::from("Stick Thumb Y"),
                0x35 => String::from("Stick Twist"),
                _ => self.label(),
            };
        }
        if self.vid == X56_VID && self.pid == X56_THROTTLE && self.page == hid::PAGE_GENERIC {
            return match self.usage {
                0x30 | 0x31 if throttle_combined => String::from("Throttle Combined"),
                0x30 => String::from("Throttle Left"),
                0x31 => String::from("Throttle Right"),
                _ => self.label(),
            };
        }
        self.label()
    }
    fn encode(&self) -> String {
        format!("{:04x}:{:04x}:{:x}:{:x}", self.vid, self.pid, self.page, self.usage)
    }
    fn decode(s: &str) -> Option<Self> {
        let mut p = s.trim().split(':').map(|x| u16::from_str_radix(x, 16));
        let a = AxisSrc { vid: p.next()?.ok()?, pid: p.next()?.ok()?, page: p.next()?.ok()?, usage: p.next()?.ok()? };
        p.next().is_none().then_some(a)
    }
}

pub fn hat_dir_name(d: u16) -> &'static str {
    ["Up", "Right", "Down", "Left"][(d % 4) as usize]
}

impl BtnSrc {
    pub fn label(&self) -> String {
        let dev = device_short(self.vid, self.pid);
        if self.n >= HAT_BASE {
            let h = (self.n - HAT_BASE) / 10;
            let d = (self.n - HAT_BASE) % 10;
            if h == 0 {
                format!("{dev} Hat {}", hat_dir_name(d))
            } else {
                format!("{dev} Hat{} {}", h + 1, hat_dir_name(d))
            }
        } else {
            format!("{dev} {}", self.n)
        }
    }
    fn encode(&self) -> String {
        format!("{:04x}:{:04x}:{}", self.vid, self.pid, self.n)
    }
    fn decode(s: &str) -> Option<Self> {
        let mut p = s.trim().split(':');
        let vid = u16::from_str_radix(p.next()?, 16).ok()?;
        let pid = u16::from_str_radix(p.next()?, 16).ok()?;
        let n = p.next()?.parse().ok()?;
        p.next().is_none().then_some(BtnSrc { vid, pid, n })
    }
}

// --- Settings -----------------------------------------------------------------------------------

/// Deadzone steps the menu cycles through (percent).
pub const DEADZONES: [u8; 7] = [0, 2, 4, 6, 8, 12, 20];
/// Response curves: how much of the cubic is mixed in (0: linear).
pub const CURVES: [(&str, f32); 4] = [("Linear", 0.0), ("Soft", 0.3), ("Softer", 0.55), ("Softest", 0.8)];
/// Sensitivity steps the menu cycles through (percent of the shaped value; the result is capped
/// at full deflection, so above 100 full deflection comes before the end of the travel).
pub const SENSITIVITIES: [u8; 7] = [50, 75, 100, 125, 150, 175, 200];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisCfg {
    pub src: Option<AxisSrc>,
    pub invert: bool,
    /// Percent of the travel (around the centre; at the idle end for a plane's throttle).
    pub deadzone: u8,
    /// Index into [`CURVES`].
    pub curve: u8,
    /// Percent the shaped value is scaled by (capped at full deflection).
    pub sens: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// "Fly with HOTAS": the whole feature.
    pub enabled: bool,
    pub axes: [AxisCfg; 10],
    /// The HOTAS button on each [`PAD_TARGETS`] entry.
    pub buttons: [Option<BtnSrc>; 16],
    /// The HOTAS button on each [`MOD_ACTIONS`] entry.
    pub mod_buttons: [Option<BtnSrc>; 17],
    /// Helicopter throttle: the lever's middle holds altitude (on) or the lever is 0..100% climb
    /// power like a plane's (off).
    pub heli_centre: bool,
    /// X-56 split throttle levers (Left = X / 0x30, Right = Y / 0x31).
    pub throttle_combined: bool,
    /// Follow Camera (Auto-Recenter).
    pub cam_follow: bool,
    // --- Flight Systems (v0.6.0) ---
    pub sys_ab_switch: bool,
    pub sys_ab_hold: bool,
    pub sys_ab_boost: u8,
    pub sys_mach_cone: bool,
    pub sys_mach_speed: u16,
    pub sys_airbrake_hold: bool,
    pub sys_rev_hold: bool,
    // --- Flight Systems Phase 2 (v0.6.1) ---
    pub sys_glim_hold: bool,
    pub sys_overg_break: bool,
    pub sys_overg_limit: u8,
    pub sys_overg_secs: u8,
    pub sys_heli_gov_off: bool,
    pub sys_heli_tail_auth: u8,
    pub sys_cm_all_aircraft: bool,
    pub sys_cm_salvo: u8,
    pub sys_cm_cooldown: u16,
    pub sys_ds_haptics: bool,
    pub sys_cold_start: bool,
    pub sys_no_wpn_zoom: bool,
}

pub const K_ENABLED: &str = "hotas.fly";
pub const K_HELI_CENTRE: &str = "hotas.heli_centre";
pub const K_THROTTLE_COMBINED: &str = "hotas.throttle_combined";
pub const K_CAM_FOLLOW: &str = "hotas.cam_follow";
pub const K_SYS_AB_SWITCH: &str = "sys.ab_switch";
pub const K_SYS_AB_HOLD: &str = "sys.ab_hold";
pub const K_SYS_AB_BOOST: &str = "sys.ab_boost";
pub const K_SYS_MACH_CONE: &str = "sys.mach_cone";
pub const K_SYS_MACH_SPEED: &str = "sys.mach_speed";
pub const K_SYS_AIRBRAKE_HOLD: &str = "sys.airbrake_hold";
pub const K_SYS_REV_HOLD: &str = "sys.rev_hold";
pub const K_SYS_GLIM_HOLD: &str = "sys.glim_hold";
pub const K_SYS_OVERG_BREAK: &str = "sys.overg_break";
pub const K_SYS_OVERG_LIMIT: &str = "sys.overg_limit";
pub const K_SYS_OVERG_SECS: &str = "sys.overg_secs";
pub const K_SYS_HELI_GOV_OFF: &str = "sys.heli_gov_off";
pub const K_SYS_HELI_TAIL_AUTH: &str = "sys.heli_tail_auth";
pub const K_SYS_CM_ALL: &str = "sys.cm_all_aircraft";
pub const K_SYS_CM_SALVO: &str = "sys.cm_salvo";
pub const K_SYS_CM_COOLDOWN: &str = "sys.cm_cooldown";
pub const K_SYS_DS_HAPTICS: &str = "sys.ds_haptics";
pub const K_SYS_COLD_START: &str = "sys.cold_start";
pub const K_SYS_NO_WPN_ZOOM: &str = "sys.no_wpn_zoom";
pub const K_UI_REV: &str = "hotas.ui_rev";
/// Test hook (off unless built with `--features test-hook` and set in store.txt): synthetic device
/// values from `hotas_test.txt`.
#[cfg(feature = "test-hook")]
pub const K_TEST: &str = "hotas.test";

/// Afterburner Wet boost steps the in-game menu cycles through (percent).
pub const AB_BOOST_STEPS: [u8; 5] = [120, 135, 145, 155, 165];
/// Mach cone speed steps the in-game menu cycles through (m/s).
pub const MACH_SPEED_STEPS: [u16; 8] = [65, 75, 80, 90, 105, 130, 180, 260];
/// Over-G threshold steps in tenths of G (6.0G .. 14.0G).
pub const OVERG_LIMIT_STEPS: [u8; 6] = [60, 75, 90, 105, 120, 140];
/// Over-G sustained duration steps in tenths of a second (0.5s .. 5.0s).
pub const OVERG_SECS_STEPS: [u8; 6] = [5, 10, 20, 30, 40, 50];
/// Tail-rotor authority steps (percent).
pub const TAIL_AUTH_STEPS: [u8; 6] = [50, 75, 100, 125, 150, 200];

impl Config {
    /// True when the helicopter configuration is in **Manual Flight (Realistic)** mode
    /// (center-hover assist off and manual rotor RPM / governor control active).
    pub fn heli_is_manual(&self) -> bool {
        !self.heli_centre && self.sys_heli_gov_off
    }

    /// Applies the one-click Helicopter Flight Mode preset:
    /// - `manual = true` (**Manual Flight (Realistic)**): disables center-hover assist, enables
    ///   manual Rotor RPM / Governor control, sets authentic 100% tail-rotor authority, and
    ///   enables Manual Cold Start so you spool up rotors via Engine Master.
    /// - `manual = false` (**Hover Mode (Easy)**): restores center-hover assist, auto rotor
    ///   governor, 100% tail-rotor authority, and automatic engine start.
    pub fn set_heli_flight_mode(&mut self, manual: bool) {
        if manual {
            self.heli_centre = false;
            self.sys_heli_gov_off = true;
            self.sys_heli_tail_auth = 100;
            self.sys_cold_start = true;
        } else {
            self.heli_centre = true;
            self.sys_heli_gov_off = false;
            self.sys_heli_tail_auth = 100;
            self.sys_cold_start = false;
        }
    }

    /// Converts the Flight Systems portion into [`crate::systems::SysConfig`].
    pub fn sys_config(&self) -> crate::systems::SysConfig {
        crate::systems::SysConfig {
            // Only gate Wet AB behind the 2-stage HOTAS switch when Fly with HOTAS is ON
            // so DualSense / gamepad pilots can ALWAYS engage Wet AB at full throttle even if
            // `sys_ab_switch` is saved ON in viper.toml!
            afterburner_switch: self.enabled
                && (self.sys_ab_switch || self.mod_buttons[ModAction::Afterburner as usize].is_some()),
            hotas_enabled: self.enabled,
            afterburner_hold: self.sys_ab_hold,
            afterburner_boost_pct: self.sys_ab_boost,
            mach_cone: self.sys_mach_cone,
            mach_speed_ms: self.sys_mach_speed,
            airbrake_hold: self.sys_airbrake_hold,
            rev_thrust_hold: self.sys_rev_hold,
            glim_hold: self.sys_glim_hold,
            overg_break: self.sys_overg_break,
            overg_limit_tenths: self.sys_overg_limit,
            overg_secs_tenths: self.sys_overg_secs,
            heli_gov_off: self.sys_heli_gov_off,
            heli_tail_auth_pct: self.sys_heli_tail_auth,
            cm_all_aircraft: self.sys_cm_all_aircraft,
            cm_salvo: self.sys_cm_salvo,
            cm_cooldown_ms: self.sys_cm_cooldown,
            ds_haptics: self.sys_ds_haptics,
            cold_start: self.sys_cold_start,
            no_wpn_zoom: self.sys_no_wpn_zoom,
        }
    }

    pub fn x56_default() -> Self {
        let stick = |page, usage| Some(AxisSrc { vid: X56_VID, pid: X56_STICK, page, usage });
        let thr = |usage| Some(AxisSrc { vid: X56_VID, pid: X56_THROTTLE, page: hid::PAGE_GENERIC, usage });
        let axis = |src: Option<AxisSrc>, invert, deadzone, curve| AxisCfg { src, invert, deadzone, curve, sens: 100 };
        let mut buttons = [None; 16];
        for (i, t) in PAD_TARGETS.iter().enumerate() {
            buttons[i] = default_button(t.key);
        }
        Config {
            enabled: false,
            axes: [
                axis(stick(hid::PAGE_GENERIC, 0x30), false, 4, 1),
                axis(stick(hid::PAGE_GENERIC, 0x31), false, 4, 1),
                axis(stick(hid::PAGE_GENERIC, 0x35), false, 8, 1),
                axis(thr(0x30), true, 4, 0),
                axis(stick(hid::PAGE_GENERIC, 0x33), false, 8, 1),
                axis(stick(hid::PAGE_GENERIC, 0x34), false, 8, 1),
                axis(thr(0x31), true, 4, 0),
                axis(None, false, 4, 0),
                axis(None, false, 4, 0),
                axis(None, false, 4, 0),
            ],
            buttons,
            mod_buttons: [None; 17],
            heli_centre: true,
            throttle_combined: true,
            cam_follow: true,
            sys_ab_switch: false,
            sys_ab_hold: false,
            sys_ab_boost: 145,
            sys_mach_cone: true,
            sys_mach_speed: 80,
            sys_airbrake_hold: false,
            sys_rev_hold: false,
            sys_glim_hold: true,
            sys_overg_break: false,
            sys_overg_limit: 90,
            sys_overg_secs: 20,
            sys_heli_gov_off: false,
            sys_heli_tail_auth: 100,
            sys_cm_all_aircraft: true,
            sys_cm_salvo: 3,
            sys_cm_cooldown: 1500,
            sys_ds_haptics: true,
            sys_cold_start: false,
            sys_no_wpn_zoom: true,
        }
    }

    pub fn load(get: impl Fn(&str) -> Option<String>) -> Self {
        let mut c = Self::x56_default();
        let b = |k: &str| get(k).and_then(|v| v.trim().parse::<bool>().ok());
        let n = |k: &str| get(k).and_then(|v| v.trim().parse::<u8>().ok());
        let n16 = |k: &str| get(k).and_then(|v| v.trim().parse::<u16>().ok());
        if let Some(v) = b(K_ENABLED) { c.enabled = v; }
        if let Some(v) = b(K_HELI_CENTRE) { c.heli_centre = v; }
        if let Some(v) = b(K_THROTTLE_COMBINED) { c.throttle_combined = v; }
        if let Some(v) = b(K_CAM_FOLLOW) { c.cam_follow = v; }
        if let Some(v) = b(K_SYS_AB_SWITCH) { c.sys_ab_switch = v; }
        if let Some(v) = b(K_SYS_AB_HOLD) { c.sys_ab_hold = v; }
        if let Some(v) = n(K_SYS_AB_BOOST) { c.sys_ab_boost = v.clamp(115, 165); }
        if let Some(v) = b(K_SYS_MACH_CONE) { c.sys_mach_cone = v; }
        if let Some(v) = n16(K_SYS_MACH_SPEED) { c.sys_mach_speed = v.clamp(55, 340); }
        if let Some(v) = b(K_SYS_AIRBRAKE_HOLD) { c.sys_airbrake_hold = v; }
        if let Some(v) = b(K_SYS_REV_HOLD) { c.sys_rev_hold = v; }
        if let Some(v) = b(K_SYS_GLIM_HOLD) { c.sys_glim_hold = v; }
        if let Some(v) = b(K_SYS_OVERG_BREAK) { c.sys_overg_break = v; }
        if let Some(v) = n(K_SYS_OVERG_LIMIT) { c.sys_overg_limit = v.clamp(60, 140); }
        if let Some(v) = n(K_SYS_OVERG_SECS) { c.sys_overg_secs = v.clamp(5, 50); }
        if let Some(v) = b(K_SYS_HELI_GOV_OFF) { c.sys_heli_gov_off = v; }
        if let Some(v) = n(K_SYS_HELI_TAIL_AUTH) { c.sys_heli_tail_auth = v.min(200); }
        if let Some(v) = b(K_SYS_CM_ALL) { c.sys_cm_all_aircraft = v; }
        if let Some(v) = n(K_SYS_CM_SALVO) { c.sys_cm_salvo = v.clamp(1, 6); }
        if let Some(v) = n16(K_SYS_CM_COOLDOWN) { c.sys_cm_cooldown = v.clamp(500, 5000); }
        if let Some(v) = b(K_SYS_DS_HAPTICS) { c.sys_ds_haptics = v; }
        if let Some(v) = b(K_SYS_COLD_START) { c.sys_cold_start = v; }
        if let Some(v) = b(K_SYS_NO_WPN_ZOOM) { c.sys_no_wpn_zoom = v; }
        for f in FUNCS {
            let a = &mut c.axes[f as usize];
            let k = f.key();
            if let Some(s) = get(&format!("hotas.axis.{k}")) { a.src = AxisSrc::decode(&s); }
            if let Some(v) = b(&format!("hotas.axis.{k}.invert")) { a.invert = v; }
            if let Some(v) = n(&format!("hotas.axis.{k}.deadzone")) { a.deadzone = v.min(50); }
            if let Some(v) = n(&format!("hotas.axis.{k}.curve")) { a.curve = v.min(CURVES.len() as u8 - 1); }
            if let Some(v) = n(&format!("hotas.axis.{k}.sens")) { a.sens = v.clamp(10, 250); }
        }
        for (i, t) in PAD_TARGETS.iter().enumerate() {
            if let Some(s) = get(&format!("hotas.btn.{}", t.key)) { c.buttons[i] = BtnSrc::decode(&s); }
        }
        for a in MOD_ACTIONS {
            if let Some(s) = get(&format!("hotas.btn.{}", a.key())) { c.mod_buttons[a as usize] = BtnSrc::decode(&s); }
        }
        c
    }

    pub fn entries(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        out.push((String::from(K_ENABLED), format!("{}", self.enabled)));
        out.push((String::from(K_HELI_CENTRE), format!("{}", self.heli_centre)));
        out.push((String::from(K_THROTTLE_COMBINED), format!("{}", self.throttle_combined)));
        out.push((String::from(K_CAM_FOLLOW), format!("{}", self.cam_follow)));
        out.push((String::from(K_SYS_AB_SWITCH), format!("{}", self.sys_ab_switch)));
        out.push((String::from(K_SYS_AB_HOLD), format!("{}", self.sys_ab_hold)));
        out.push((String::from(K_SYS_AB_BOOST), format!("{}", self.sys_ab_boost)));
        out.push((String::from(K_SYS_MACH_CONE), format!("{}", self.sys_mach_cone)));
        out.push((String::from(K_SYS_MACH_SPEED), format!("{}", self.sys_mach_speed)));
        out.push((String::from(K_SYS_AIRBRAKE_HOLD), format!("{}", self.sys_airbrake_hold)));
        out.push((String::from(K_SYS_REV_HOLD), format!("{}", self.sys_rev_hold)));
        out.push((String::from(K_SYS_GLIM_HOLD), format!("{}", self.sys_glim_hold)));
        out.push((String::from(K_SYS_OVERG_BREAK), format!("{}", self.sys_overg_break)));
        out.push((String::from(K_SYS_OVERG_LIMIT), format!("{}", self.sys_overg_limit)));
        out.push((String::from(K_SYS_OVERG_SECS), format!("{}", self.sys_overg_secs)));
        out.push((String::from(K_SYS_HELI_GOV_OFF), format!("{}", self.sys_heli_gov_off)));
        out.push((String::from(K_SYS_HELI_TAIL_AUTH), format!("{}", self.sys_heli_tail_auth)));
        out.push((String::from(K_SYS_CM_ALL), format!("{}", self.sys_cm_all_aircraft)));
        out.push((String::from(K_SYS_CM_SALVO), format!("{}", self.sys_cm_salvo)));
        out.push((String::from(K_SYS_CM_COOLDOWN), format!("{}", self.sys_cm_cooldown)));
        out.push((String::from(K_SYS_DS_HAPTICS), format!("{}", self.sys_ds_haptics)));
        out.push((String::from(K_SYS_COLD_START), format!("{}", self.sys_cold_start)));
        out.push((String::from(K_SYS_NO_WPN_ZOOM), format!("{}", self.sys_no_wpn_zoom)));
        for f in FUNCS {
            let a = &self.axes[f as usize];
            let k = f.key();
            out.push((format!("hotas.axis.{k}"), a.src.map(|s| s.encode()).unwrap_or_else(|| String::from("none"))));
            out.push((format!("hotas.axis.{k}.invert"), format!("{}", a.invert)));
            out.push((format!("hotas.axis.{k}.deadzone"), format!("{}", a.deadzone)));
            out.push((format!("hotas.axis.{k}.curve"), format!("{}", a.curve)));
            out.push((format!("hotas.axis.{k}.sens"), format!("{}", a.sens)));
        }
        for (i, t) in PAD_TARGETS.iter().enumerate() {
            out.push((format!("hotas.btn.{}", t.key), self.buttons[i].map(|s| s.encode()).unwrap_or_else(|| String::from("none"))));
        }
        for a in MOD_ACTIONS {
            out.push((
                format!("hotas.btn.{}", a.key()),
                self.mod_buttons[a as usize].map(|s| s.encode()).unwrap_or_else(|| String::from("none")),
            ));
        }
        out
    }

    pub fn apply_launcher_overrides(&mut self, get: impl Fn(&str) -> Option<String>) {
        let b = |k: &str| get(k).and_then(|v| v.trim().parse::<bool>().ok());
        let n = |k: &str| get(k).and_then(|v| v.trim().parse::<u8>().ok());
        let n16 = |k: &str| get(k).and_then(|v| v.trim().parse::<u16>().ok());
        if let Some(v) = b("hotas_fly") { self.enabled = v; }
        if let Some(v) = b("hotas_heli_centre") { self.heli_centre = v; }
        if let Some(v) = b("hotas_throttle_combined") { self.throttle_combined = v; }
        if let Some(v) = b("hotas_cam_follow") { self.cam_follow = v; }
        if let Some(v) = b("sys_ab_switch") { self.sys_ab_switch = v; }
        if let Some(v) = b("sys_ab_hold") { self.sys_ab_hold = v; }
        if let Some(v) = n("sys_ab_boost") { self.sys_ab_boost = v.clamp(115, 165); }
        if let Some(v) = b("sys_mach_cone") { self.sys_mach_cone = v; }
        if let Some(v) = n16("sys_mach_speed") { self.sys_mach_speed = v.clamp(55, 340); }
        if let Some(v) = b("sys_airbrake_hold") { self.sys_airbrake_hold = v; }
        if let Some(v) = b("sys_rev_hold") { self.sys_rev_hold = v; }
        if let Some(v) = b("sys_glim_hold") { self.sys_glim_hold = v; }
        if let Some(v) = b("sys_overg_break") { self.sys_overg_break = v; }
        if let Some(v) = n("sys_overg_limit") { self.sys_overg_limit = v.clamp(60, 140); }
        if let Some(v) = n("sys_overg_secs") { self.sys_overg_secs = v.clamp(5, 50); }
        if let Some(v) = b("sys_heli_gov_off") { self.sys_heli_gov_off = v; }
        if let Some(v) = n("sys_heli_tail_auth") { self.sys_heli_tail_auth = v.min(200); }
        if let Some(v) = b("sys_cm_all_aircraft") { self.sys_cm_all_aircraft = v; }
        if let Some(v) = n("sys_cm_salvo") { self.sys_cm_salvo = v.clamp(1, 6); }
        if let Some(v) = n16("sys_cm_cooldown") { self.sys_cm_cooldown = v.clamp(500, 5000); }
        if let Some(v) = b("sys_ds_haptics") { self.sys_ds_haptics = v; }
        if let Some(v) = b("sys_cold_start") { self.sys_cold_start = v; }
        if let Some(v) = b("sys_no_wpn_zoom") { self.sys_no_wpn_zoom = v; }
        for f in FUNCS {
            let a = &mut self.axes[f as usize];
            let k = f.key();
            if let Some(s) = get(&format!("hotas_axis_{k}")) { a.src = AxisSrc::decode(&s); }
            if let Some(v) = b(&format!("hotas_axis_{k}_invert")) { a.invert = v; }
            if let Some(v) = n(&format!("hotas_axis_{k}_deadzone")) { a.deadzone = v.min(50); }
            if let Some(v) = n(&format!("hotas_axis_{k}_curve")) { a.curve = v.min(CURVES.len() as u8 - 1); }
            if let Some(v) = n(&format!("hotas_axis_{k}_sens")) { a.sens = v.clamp(10, 250); }
        }
        for (i, t) in PAD_TARGETS.iter().enumerate() {
            if let Some(s) = get(&format!("hotas_btn_{}", t.key)) { self.buttons[i] = BtnSrc::decode(&s); }
        }
        for a in MOD_ACTIONS {
            if let Some(s) = get(&format!("hotas_btn_{}", a.key())) { self.mod_buttons[a as usize] = BtnSrc::decode(&s); }
        }
    }

    pub fn launcher_keys() -> Vec<String> {
        let mut out = Vec::new();
        for k in [
            "hotas_fly",
            "hotas_heli_centre",
            "hotas_throttle_combined",
            "hotas_cam_follow",
            "sys_ab_switch",
            "sys_ab_hold",
            "sys_ab_boost",
            "sys_mach_cone",
            "sys_mach_speed",
            "sys_airbrake_hold",
            "sys_rev_hold",
            "sys_glim_hold",
            "sys_overg_break",
            "sys_overg_limit",
            "sys_overg_secs",
            "sys_heli_gov_off",
            "sys_heli_tail_auth",
            "sys_cm_all_aircraft",
            "sys_cm_salvo",
            "sys_cm_cooldown",
            "sys_ds_haptics",
            "sys_cold_start",
            "sys_no_wpn_zoom",
        ] {
            out.push(String::from(k));
        }
        for f in FUNCS {
            let k = f.key();
            out.push(format!("hotas_axis_{k}"));
            out.push(format!("hotas_axis_{k}_invert"));
            out.push(format!("hotas_axis_{k}_deadzone"));
            out.push(format!("hotas_axis_{k}_curve"));
            out.push(format!("hotas_axis_{k}_sens"));
        }
        for t in &PAD_TARGETS {
            out.push(format!("hotas_btn_{}", t.key));
        }
        for a in MOD_ACTIONS {
            out.push(format!("hotas_btn_{}", a.key()));
        }
        out
    }

}

/// The X-56 default for a pad target: stick trigger fires weapons (`RB / R1` = `INPUT_VEH_FLY_ATTACK` /
/// `INPUT_VEH_PLANE_ATTACK`, NOT `RT` which controls aircraft throttle!), and the stick's hat is the D-pad.
fn default_button(key: &str) -> Option<BtnSrc> {
    let stick = |n| Some(BtnSrc { vid: X56_VID, pid: X56_STICK, n });
    match key {
        "rb" => stick(1),
        "dup" => stick(HAT_BASE),
        "dright" => stick(HAT_BASE + 1),
        "ddown" => stick(HAT_BASE + 2),
        "dleft" => stick(HAT_BASE + 3),
        _ => None,
    }
}

// --- From a reading to flight inputs ------------------------------------------------------------

/// What kind of aircraft the player flies (the throttle works differently).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Craft {
    Plane,
    Heli,
}

/// One set of flight inputs, in the game's terms. `None`: that axis isn't bound or its device has
/// sent no value yet (the game keeps its own input there).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Outputs {
    pub roll: Option<f32>,
    pub pitch: Option<f32>,
    pub yaw_left: Option<f32>,
    pub yaw_right: Option<f32>,
    pub throttle_up: Option<f32>,
    pub throttle_down: Option<f32>,
    pub throttle_left: Option<f32>,
    pub throttle_right: Option<f32>,
    pub cam_x: Option<f32>,
    pub cam_y: Option<f32>,
    pub airbrake_axis: Option<f32>,
    pub flaps_axis: Option<f32>,
    pub rotor_rpm_axis: Option<f32>,
    /// Pad buttons to press (bit = pad index, as [`PadTarget::index`]).
    pub pad: u32,
    /// Mod-action HOTAS buttons currently held (bit = [`ModAction`] discriminant).
    pub mod_actions: u32,
}

impl Outputs {
    #[allow(dead_code)]
    pub fn action_down(&self, a: ModAction) -> bool {
        (self.mod_actions & a.bit()) != 0
    }
}

/// -1000..=1000 as -1.0..=1.0.
fn unit(norm: i32) -> f32 {
    (norm as f32 / 1000.0).clamp(-1.0, 1.0)
}

/// A centred axis: invert, deadzone around the centre (the rest rescaled to the full range), then
/// the response curve.
pub fn shape_centred(v: f32, a: &AxisCfg) -> f32 {
    let v = if a.invert { -v } else { v };
    let dz = a.deadzone as f32 / 100.0;
    let mag = v.abs();
    if mag <= dz || dz >= 1.0 {
        return 0.0;
    }
    let m = ((mag - dz) / (1.0 - dz)).min(1.0);
    let k = CURVES[(a.curve as usize).min(CURVES.len() - 1)].1;
    let m = (((1.0 - k) * m + k * m * m * m) * sens(a)).min(1.0);
    if v < 0.0 {
        -m
    } else {
        m
    }
}

/// A lever as 0..=1 (back = 0, forward = 1 after invert), the deadzone at the back end.
pub fn shape_lever(v: f32, a: &AxisCfg) -> f32 {
    let v = if a.invert { -v } else { v };
    let t = ((v + 1.0) / 2.0).clamp(0.0, 1.0);
    let dz = a.deadzone as f32 / 100.0;
    if t <= dz || dz >= 1.0 {
        return 0.0;
    }
    let t = ((t - dz) / (1.0 - dz)).min(1.0);
    let k = CURVES[(a.curve as usize).min(CURVES.len() - 1)].1;
    (((1.0 - k) * t + k * t * t * t) * sens(a)).min(1.0)
}

fn sens(a: &AxisCfg) -> f32 {
    a.sens as f32 / 100.0
}

/// An axis' value (-1..1), if a live device with these ids has sent it.
pub fn axis_value(devs: &[Device], s: AxisSrc) -> Option<f32> {
    devs.iter()
        .filter(|d| (d.vid, d.pid) == (s.vid, s.pid) && d.live())
        .find_map(|d| d.axis(s.page, s.usage))
        .map(unit)
}

/// Reads an axis respecting X-56 combined vs split throttle mode: when `cfg.throttle_combined` is
/// true and `s` is either X-56 throttle lever (`0738:a221` X or Y), both levers combine smoothly
/// (average when both have reported, or whichever lever reported).
pub fn axis_value_for(cfg: &Config, devs: &[Device], s: AxisSrc) -> Option<f32> {
    if cfg.throttle_combined && s.is_x56_throttle_lever() {
        let left = axis_value(devs, AxisSrc { usage: 0x30, ..s });
        let right = axis_value(devs, AxisSrc { usage: 0x31, ..s });
        return match (left, right) {
            (Some(l), Some(r)) => Some((l + r) * 0.5),
            (Some(l), None) => Some(l),
            (None, Some(r)) => Some(r),
            (None, None) => None,
        };
    }
    axis_value(devs, s)
}

/// Whether a button or hat direction is down.
pub fn button_down(devs: &[Device], s: BtnSrc) -> bool {
    devs.iter()
        .filter(|d| (d.vid, d.pid) == (s.vid, s.pid) && d.live())
        .any(|d| {
            if s.n >= HAT_BASE {
                let h = ((s.n - HAT_BASE) / 10) as usize;
                let dir = (s.n - HAT_BASE) % 10;
                d.state.hats.get(h).and_then(|h| h.degrees).is_some_and(|deg| hat_has(deg, dir))
            } else {
                d.state.pressed().contains(&(s.n as u32))
            }
        })
}

/// Whether a hat at `deg` (0 = up, clockwise) points `dir` (0 up, 1 right, 2 down, 3 left);
/// diagonals count for both neighbours.
pub fn hat_has(deg: u16, dir: u16) -> bool {
    let centre = dir as i32 * 90;
    let d = (deg as i32 - centre).rem_euclid(360);
    d <= 45 || d >= 315
}

/// Every button and hat direction down now on `d`.
pub fn buttons_down(d: &Device) -> Vec<BtnSrc> {
    let mut out: Vec<BtnSrc> = d.state.pressed().into_iter().map(|n| BtnSrc { vid: d.vid, pid: d.pid, n: n as u16 }).collect();
    for (h, hat) in d.state.hats.iter().enumerate() {
        if let Some(deg) = hat.degrees {
            for dir in 0..4 {
                if hat_has(deg, dir) {
                    out.push(BtnSrc { vid: d.vid, pid: d.pid, n: HAT_BASE + 10 * h as u16 + dir });
                }
            }
        }
    }
    out
}

/// The flight inputs for one reading.
pub fn compute(cfg: &Config, devs: &[Device], craft: Craft) -> Outputs {
    let mut o = Outputs::default();
    let val = |f: Func| -> Option<(f32, &AxisCfg)> {
        let a = &cfg.axes[f as usize];
        a.src.and_then(|s| axis_value_for(cfg, devs, s)).map(|v| (v, a))
    };
    o.roll = val(Func::Roll).map(|(v, a)| shape_centred(v, a));
    o.pitch = val(Func::Pitch).map(|(v, a)| shape_centred(v, a));
    if let Some((v, a)) = val(Func::Yaw) {
        let y = shape_centred(v, a);
        o.yaw_left = Some((-y).max(0.0));
        o.yaw_right = Some(y.max(0.0));
    }
    if let Some((v, a)) = val(Func::Throttle) {
        if craft == Craft::Heli && cfg.heli_centre {
            let c = shape_centred(v, a);
            o.throttle_up = Some(c.max(0.0));
            o.throttle_down = Some((-c).max(0.0));
        } else {
            let l = shape_lever(v, a);
            o.throttle_up = Some(l);
            o.throttle_left = Some(l);
            o.throttle_down = Some(0.0);
        }
    }
    if !cfg.throttle_combined {
        o.throttle_right = val(Func::ThrottleRight).map(|(v, a)| shape_lever(v, a));
        // In split mode, feed the average lever to the game's base throttle so HUD/single-engine
        // fallback stays live, while `throttle_left` and `throttle_right` keep exact per-lever values
        // for differential multi-engine thrust.
        if craft == Craft::Plane {
            if let (Some(l), Some(r)) = (o.throttle_left, o.throttle_right) {
                o.throttle_up = Some((l + r) * 0.5);
            } else if o.throttle_up.is_none() {
                o.throttle_up = o.throttle_right;
                o.throttle_down = Some(0.0);
            }
        }
    }
    o.cam_x = val(Func::CamX).map(|(v, a)| shape_centred(v, a));
    o.cam_y = val(Func::CamY).map(|(v, a)| shape_centred(v, a));
    o.airbrake_axis = val(Func::Airbrake).map(|(v, a)| shape_lever(v, a));
    o.flaps_axis = val(Func::Flaps).map(|(v, a)| shape_lever(v, a));
    o.rotor_rpm_axis = val(Func::RotorRpm).map(|(v, a)| shape_lever(v, a));
    for (i, t) in PAD_TARGETS.iter().enumerate() {
        if let Some(s) = cfg.buttons[i] {
            if button_down(devs, s) {
                o.pad |= 1 << t.index;
            }
        }
    }
    for a in MOD_ACTIONS {
        if let Some(s) = cfg.mod_buttons[a as usize] {
            if button_down(devs, s) {
                o.mod_actions |= a.bit();
            }
        }
    }
    o
}

/// Safe subset of HOTAS pad buttons forwarded while on foot (or in a non-aircraft vehicle) when
/// "Fly with HOTAS" is ON: `Y / Triangle` (`Enter / exit aircraft`) so a player standing next to an
/// aircraft can board it with their HOTAS button. Keeping other buttons gated avoids held throttle
/// toggle switches interfering with on-foot menus or pause screens.
pub fn compute_on_foot(cfg: &Config, devs: &[Device]) -> u32 {
    let mut mask = 0u32;
    for (i, t) in PAD_TARGETS.iter().enumerate() {
        if t.key == "y" {
            if let Some(s) = cfg.buttons[i] {
                if button_down(devs, s) {
                    mask |= 1 << t.index;
                }
            }
        }
    }
    mask
}

// --- Learning a binding -------------------------------------------------------------------------

/// How far (of 1000) an axis must move from where it was when learning started.
pub const LEARN_TRAVEL: i32 = 450;

/// The axis moved furthest from `start` (at least [`LEARN_TRAVEL`]), if any.
pub fn moved_axis(start: &[Device], now: &[Device]) -> Option<AxisSrc> {
    let mut best: Option<(i32, AxisSrc)> = None;
    for d in now {
        let Some(s0) = start.iter().find(|x| (x.vid, x.pid) == (d.vid, d.pid)) else { continue };
        for a in d.state.axes.iter().filter(|a| a.seen) {
            // An axis with no value at the start (the X-56 sends nothing until moved) counts from
            // the first value seen... which is unknown, so it needs the full travel seen since.
            let from = s0.state.axes.iter().find(|x| (x.page, x.usage) == (a.page, a.usage) && x.seen).map(|x| x.norm());
            let moved = match from {
                Some(f) => (a.norm() - f).abs(),
                None => a.travel.map(|(lo, hi)| hid::norm(hi, a.min, a.max) - hid::norm(lo, a.min, a.max)).unwrap_or(0),
            };
            if moved >= LEARN_TRAVEL && best.is_none_or(|(m, _)| moved > m) {
                best = Some((moved, AxisSrc { vid: d.vid, pid: d.pid, page: a.page, usage: a.usage }));
            }
        }
    }
    best.map(|(_, s)| s)
}

/// A button or hat direction down now that was not down at `start`.
pub fn new_button(start: &[Device], now: &[Device]) -> Option<BtnSrc> {
    let held: Vec<BtnSrc> = start.iter().flat_map(buttons_down).collect();
    now.iter().flat_map(buttons_down).find(|b| !held.contains(b))
}

// --- Synthetic devices (test hook and unit tests) -----------------------------------------------

/// The X-56 halves as bobinson's Log Devices showed them (0.4.8, 2026-12-11): caps only, no
/// values. The test hook fills values in from `hotas_test.txt`; the unit tests decode his
/// recorded reports into them.
#[cfg(any(test, feature = "test-hook"))]
pub fn x56_devices() -> Vec<Device> {
    use hid::{Axis, Buttons, Hat, ReadMode, State};
    let ax = |usage: u16, max: i32, bits: u16| Axis {
        page: hid::PAGE_GENERIC,
        usage,
        min: 0,
        max,
        bit_size: bits,
        ..Default::default()
    };
    let stick = Device {
        name: String::from("Saitek Pro Flight X-56 Rhino Stick"),
        maker: String::from("Mad Catz"),
        vid: X56_VID,
        pid: X56_STICK,
        state: State {
            axes: alloc::vec![ax(0x31, 65535, 16), ax(0x30, 65535, 16), ax(0x35, 4095, 12), ax(0x34, 255, 8), ax(0x33, 255, 8)],
            hats: alloc::vec![Hat { min: 1, max: 8, bit_size: 4, ..Default::default() }],
            buttons: alloc::vec![Buttons { page: hid::PAGE_BUTTON, usage_min: 1, usage_max: 17, ..Default::default() }],
            ..Default::default()
        },
        mode: ReadMode::Reports,
        ..Default::default()
    };
    let throttle = Device {
        name: String::from("Saitek Pro Flight X-56 Rhino Throttle"),
        maker: String::from("Mad Catz"),
        vid: X56_VID,
        pid: X56_THROTTLE,
        state: State {
            axes: alloc::vec![
                ax(0x31, 1023, 10),
                ax(0x30, 1023, 10),
                ax(0x37, 255, 8),
                ax(0x36, 255, 8),
                ax(0x34, 255, 8),
                ax(0x35, 255, 8),
                ax(0x33, 255, 8),
                ax(0x32, 255, 8),
            ],
            buttons: alloc::vec![Buttons { page: hid::PAGE_BUTTON, usage_min: 1, usage_max: 36, ..Default::default() }],
            ..Default::default()
        },
        mode: ReadMode::Reports,
        ..Default::default()
    };
    alloc::vec![stick, throttle]
}

/// Sets an axis of a synthetic device by name (`X`, `Rz`...), raw value in its logical range.
#[cfg(any(test, feature = "test-hook"))]
pub fn set_axis(d: &mut Device, name: &str, raw: i32) -> bool {
    let Some(a) = d.state.axes.iter_mut().find(|a| a.name().eq_ignore_ascii_case(name)) else { return false };
    a.value = raw.clamp(a.min, a.max);
    a.seen = true;
    a.travel = Some(match a.travel {
        Some((lo, hi)) => (lo.min(a.value), hi.max(a.value)),
        None => (a.value, a.value),
    });
    d.state.reports = d.state.reports.max(1);
    true
}

/// Applies `hotas_test.txt` to the synthetic X-56 (each line: `<vid>:<pid> <axis> <raw>`,
/// `<vid>:<pid> button <n>`, `<vid>:<pid> hat <degrees>`; `#` comments). Buttons and hats not
/// listed are up. Returns the lines it could not use.
#[cfg(any(test, feature = "test-hook"))]
pub fn apply_test_file(devs: &mut [Device], text: &str) -> Vec<String> {
    let mut bad = Vec::new();
    for d in devs.iter_mut() {
        for b in d.state.buttons.iter_mut() {
            b.pressed.clear();
        }
        for h in d.state.hats.iter_mut() {
            h.degrees = None;
        }
    }
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let w: Vec<&str> = line.split_whitespace().collect();
        let ok = (|| -> Option<()> {
            let mut ids = w.first()?.split(':');
            let vid = u16::from_str_radix(ids.next()?, 16).ok()?;
            let pid = u16::from_str_radix(ids.next()?, 16).ok()?;
            let d = devs.iter_mut().find(|d| (d.vid, d.pid) == (vid, pid))?;
            let v: i32 = w.get(2)?.parse().ok()?;
            match *w.get(1)? {
                "button" => {
                    let b = d.state.buttons.first_mut()?;
                    b.pressed.push(v as u16);
                    d.state.reports = d.state.reports.max(1);
                }
                "hat" => {
                    d.state.hats.first_mut()?.degrees = Some(v as u16);
                    d.state.reports = d.state.reports.max(1);
                }
                name => {
                    if !set_axis(d, name, v) {
                        return None;
                    }
                }
            }
            Some(())
        })();
        if ok.is_none() {
            bad.push(String::from(line));
        }
    }
    bad
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    /// The X-56 report layouts, read off bobinson's Log Devices (caps order = report order):
    /// stick `[id] Y16 X16 Rz12 Hat4 buttons17+7 Ry8 Rx8`; throttle `[id] Y10 X10 pad4 buttons36
    /// then six 8-bit axes`.
    struct BitParser {
        /// (page, usage) -> (bit offset after the report id, bits)
        fields: Vec<(u16, u16, usize, usize)>,
        buttons: (usize, u16),
    }

    impl BitParser {
        fn stick() -> Self {
            BitParser {
                fields: vec![(1, 0x31, 0, 16), (1, 0x30, 16, 16), (1, 0x35, 32, 12), (1, 0x39, 44, 4), (1, 0x34, 72, 8), (1, 0x33, 80, 8)],
                buttons: (48, 17),
            }
        }
        fn bits(report: &[u8], off: usize, n: usize) -> u32 {
            let mut v = 0u32;
            for i in 0..n {
                let bit = off + i;
                if report[1 + bit / 8] >> (bit % 8) & 1 != 0 {
                    v |= 1 << i;
                }
            }
            v
        }
    }

    impl hid::Parser for BitParser {
        fn usage_value(&self, page: u16, _link: u16, usage: u16, report: &[u8]) -> core::result::Result<u32, u32> {
            let f = self.fields.iter().find(|f| (f.0, f.1) == (page, usage)).ok_or(hid::HIDP_STATUS_USAGE_NOT_FOUND)?;
            Ok(Self::bits(report, f.2, f.3))
        }
        fn usages(&self, _page: u16, report: &[u8]) -> core::result::Result<Vec<u16>, u32> {
            let (off, n) = self.buttons;
            Ok((0..n as usize).filter(|i| Self::bits(report, off + i, 1) != 0).map(|i| i as u16 + 1).collect())
        }
    }

    #[test]
    fn recorded_stick_report_centred_gives_no_input() {
        // bobinson's last stick report (0.4.8 log): stick and twist at rest.
        let report = [0x00, 0xff, 0x7f, 0xff, 0x7f, 0xff, 0x07, 0x00, 0x00, 0x00, 0x7f, 0x7f];
        let mut devs = x56_devices();
        let p = BitParser::stick();
        let s = &mut devs[0];
        // The synthetic stick's hat is read through the same parser.
        s.state.hats[0].bit_size = 4;
        hid::decode(&mut s.state, &p, &report);
        s.state.reports = 1;
        let o = compute(&Config::x56_default(), &devs, Craft::Plane);
        assert_eq!(o.roll, Some(0.0));
        assert_eq!(o.pitch, Some(0.0));
        assert_eq!((o.yaw_left, o.yaw_right), (Some(0.0), Some(0.0)));
        assert_eq!(o.pad, 0, "hat value 0 is its null state: centred");
        // The throttle sent nothing: the game keeps its own throttle.
        assert_eq!(o.throttle_up, None);
    }

    #[test]
    fn stick_full_deflection_and_trigger() {
        let mut devs = x56_devices();
        let p = BitParser::stick();
        // X full right (0xffff), Y full forward (0), twist full left (0), hat up (1), trigger.
        let mut rep = [0u8; 12];
        let mut put = |off: usize, n: usize, v: u32| {
            for i in 0..n {
                if v >> i & 1 != 0 {
                    let bit = off + i;
                    rep[1 + bit / 8] |= 1 << (bit % 8);
                }
            }
        };
        put(0, 16, 0); // Y forward
        put(16, 16, 0xffff); // X right
        put(32, 12, 0); // twist left
        put(44, 4, 1); // hat up
        put(48, 1, 1); // button 1
        put(72, 8, 0x7f);
        put(80, 8, 0x7f);
        hid::decode(&mut devs[0].state, &p, &rep);
        let o = compute(&Config::x56_default(), &devs, Craft::Plane);
        assert!(close(o.roll.unwrap(), 1.0));
        assert!(close(o.pitch.unwrap(), -1.0), "forward is -1 (nose down), like a pad stick pushed up");
        assert!(close(o.yaw_left.unwrap(), 1.0) && o.yaw_right == Some(0.0));
        let rb_btn = PAD_TARGETS.iter().find(|t| t.key == "rb").unwrap().index;
        let dup = PAD_TARGETS.iter().find(|t| t.key == "dup").unwrap().index;
        assert_eq!(o.pad, 1 << rb_btn | 1 << dup, "stick trigger defaults to RB (Fire Weapons), not RT (Throttle)");
        assert_eq!(o.cam_x, Some(0.0));
        assert_eq!(o.cam_y, Some(0.0));
    }

    #[test]
    fn recorded_throttle_report_full_back_is_idle() {
        // bobinson's last throttle report: both levers at 1023 (X-56: pulled fully back), button 31.
        let report = [0x00, 0xff, 0xff, 0x0f, 0x00, 0x00, 0x00, 0x04, 0x00, 0xff, 0xff, 0x68, 0xff, 0xff];
        struct T;
        impl hid::Parser for T {
            fn usage_value(&self, page: u16, _: u16, usage: u16, r: &[u8]) -> core::result::Result<u32, u32> {
                let (off, n) = match (page, usage) {
                    (1, 0x31) => (0, 10),
                    (1, 0x30) => (10, 10),
                    (1, 0x32) => (56, 8),
                    (1, 0x34) => (80, 8),
                    (1, 0x33) | (1, 0x35) | (1, 0x36) | (1, 0x37) => (64, 8),
                    _ => return Err(hid::HIDP_STATUS_USAGE_NOT_FOUND),
                };
                Ok(BitParser::bits(r, off, n))
            }
            fn usages(&self, _: u16, r: &[u8]) -> core::result::Result<Vec<u16>, u32> {
                Ok((0..36).filter(|i| BitParser::bits(r, 20 + i, 1) != 0).map(|i| i as u16 + 1).collect())
            }
        }
        let mut devs = x56_devices();
        hid::decode(&mut devs[1].state, &T, &report);
        assert_eq!(devs[1].state.pressed(), vec![31]);
        assert_eq!(devs[1].axis(1, 0x30), Some(1000));
        assert_eq!(devs[1].axis(1, 0x34).map(|v| v / 10), Some(-18), "Ry -18 as the log showed");
        let cfg = Config::x56_default();
        let plane = compute(&cfg, &devs, Craft::Plane);
        assert_eq!((plane.throttle_up, plane.throttle_down), (Some(0.0), Some(0.0)));
        let heli = compute(&cfg, &devs, Craft::Heli);
        assert_eq!((heli.throttle_up, heli.throttle_down), (Some(0.0), Some(1.0)), "collective fully down");
        // Forward (raw 0 on both locked levers) is full power / full climb.
        set_axis(&mut devs[1], "X", 0);
        set_axis(&mut devs[1], "Y", 0);
        let plane = compute(&cfg, &devs, Craft::Plane);
        assert!(close(plane.throttle_up.unwrap(), 1.0));
        let heli = compute(&cfg, &devs, Craft::Heli);
        assert!(close(heli.throttle_up.unwrap(), 1.0) && heli.throttle_down == Some(0.0));
        // The middle hovers.
        set_axis(&mut devs[1], "X", 512);
        set_axis(&mut devs[1], "Y", 512);
        let heli = compute(&cfg, &devs, Craft::Heli);
        assert_eq!((heli.throttle_up, heli.throttle_down), (Some(0.0), Some(0.0)));
    }

    #[test]
    fn deadzone_and_curve() {
        let a = AxisCfg { src: None, invert: false, deadzone: 10, curve: 0, sens: 100 };
        assert_eq!(shape_centred(0.05, &a), 0.0);
        assert_eq!(shape_centred(-0.1, &a), 0.0);
        assert!(close(shape_centred(0.55, &a), 0.5));
        assert!(close(shape_centred(-1.0, &a), -1.0));
        let soft = AxisCfg { curve: 2, ..a };
        let s = shape_centred(0.55, &soft);
        assert!(s > 0.0 && s < 0.5, "softer near the centre: {s}");
        assert!(close(shape_centred(1.0, &soft), 1.0), "full deflection stays full");
        let inv = AxisCfg { invert: true, ..a };
        assert!(close(shape_centred(1.0, &inv), -1.0));
        let lever = AxisCfg { src: None, invert: false, deadzone: 4, curve: 0, sens: 100 };
        assert_eq!(shape_lever(-1.0, &lever), 0.0);
        assert!(close(shape_lever(1.0, &lever), 1.0));
        // Sensitivity scales and caps at full deflection.
        let low = AxisCfg { sens: 50, ..a };
        assert!(close(shape_centred(1.0, &low), 0.5));
        assert!(close(shape_centred(-0.55, &low), -0.25));
        let high = AxisCfg { sens: 200, ..a };
        assert!(close(shape_centred(0.55, &high), 1.0));
        assert!(close(shape_centred(0.325, &high), 0.5));
        assert!(close(shape_lever(0.0, &AxisCfg { sens: 150, ..lever }), 1.5 * (0.5 - 0.04) / 0.96), "half lever x 1.5");
    }

    #[test]
    fn hats_and_diagonals() {
        assert!(hat_has(0, 0) && !hat_has(0, 1));
        assert!(hat_has(45, 0) && hat_has(45, 1));
        assert!(hat_has(270, 3) && hat_has(315, 3) && hat_has(315, 0));
        assert!(!hat_has(180, 0));
    }

    #[test]
    fn settings_round_trip() {
        let mut c = Config::x56_default();
        c.axes[Func::Yaw as usize].src = None;
        c.axes[Func::Pitch as usize].invert = true;
        c.axes[Func::Roll as usize].deadzone = 12;
        c.axes[Func::Yaw as usize].sens = 150;
        c.buttons[0] = Some(BtnSrc { vid: X56_VID, pid: X56_THROTTLE, n: 31 });
        c.buttons[7] = None;
        c.heli_centre = false;
        let e = c.entries();
        let back = Config::load(|k| e.iter().find(|(kk, _)| kk == k).map(|(_, v)| v.clone()));
        assert_eq!(back, c);
        // Nothing stored: the X-56 defaults.
        assert_eq!(Config::load(|_| None), Config::x56_default());
    }

    #[test]
    fn learning_picks_the_moved_axis_and_the_new_button() {
        let mut start = x56_devices();
        set_axis(&mut start[0], "X", 32767);
        set_axis(&mut start[0], "Y", 32767);
        let mut now = start.clone();
        set_axis(&mut now[0], "Y", 33000); // a little: not enough
        assert_eq!(moved_axis(&start, &now), None);
        set_axis(&mut now[0], "X", 0);
        assert_eq!(moved_axis(&start, &now).map(|a| a.usage), Some(0x30));
        // An axis never seen at the start needs its full travel since.
        set_axis(&mut now[1], "Rx", 255);
        set_axis(&mut now[1], "Rx", 0);
        let got = moved_axis(&start, &now).unwrap();
        assert!(got.pid == X56_THROTTLE && got.usage == 0x33 || got.usage == 0x30);
        let _ = apply_test_file(&mut start, "0738:2221 button 2");
        let _ = apply_test_file(&mut now, "0738:2221 button 2\n0738:a221 button 5");
        assert_eq!(new_button(&start, &now), Some(BtnSrc { vid: X56_VID, pid: X56_THROTTLE, n: 5 }));
        let _ = apply_test_file(&mut now, "0738:2221 hat 90");
        assert_eq!(new_button(&start, &now).map(|b| b.label()), Some(String::from("Stick Hat Right")));
    }

    #[test]
    fn test_file_lines() {
        let mut d = x56_devices();
        let bad = apply_test_file(&mut d, "# comment\n0738:2221 X 65535\n0738:a221 X 0\n0738:2221 button 1\nnonsense\n0738:2221 Q 3");
        assert_eq!(bad, vec![String::from("nonsense"), String::from("0738:2221 Q 3")]);
        let o = compute(&Config::x56_default(), &d, Craft::Plane);
        assert!(close(o.roll.unwrap(), 1.0));
        assert!(close(o.throttle_up.unwrap(), 1.0));
        assert_ne!(o.pad, 0);
        assert_eq!(BtnSrc { vid: X56_VID, pid: X56_STICK, n: 1 }.label(), "Stick 1");
        assert_eq!(AxisSrc { vid: X56_VID, pid: X56_THROTTLE, page: 1, usage: 0x30 }.label(), "Throttle X");
    }

    #[test]
    fn default_config_is_opt_in() {
        let c = Config::x56_default();
        assert!(!c.enabled, "HOTAS flight must be opt-in so non-HOTAS players never hook input or open HID");
        assert!(c.heli_centre);
        assert_eq!(c.axes[Func::Roll as usize].src, Some(AxisSrc { vid: X56_VID, pid: X56_STICK, page: 1, usage: 0x30 }));
        assert_eq!(c.axes[Func::Pitch as usize].src, Some(AxisSrc { vid: X56_VID, pid: X56_STICK, page: 1, usage: 0x31 }));
        assert_eq!(c.axes[Func::Yaw as usize].src, Some(AxisSrc { vid: X56_VID, pid: X56_STICK, page: 1, usage: 0x35 }));
        assert_eq!(c.axes[Func::Throttle as usize].src, Some(AxisSrc { vid: X56_VID, pid: X56_THROTTLE, page: 1, usage: 0x30 }));
        assert!(c.axes[Func::Throttle as usize].invert);
    }

    #[test]
    fn generic_hid_device_bindings_and_per_device_persistence() {
        use hid::{Axis, Buttons, ReadMode, State};
        let vid = 0x044f;
        let pid = 0xb10a;
        let mut dev = Device {
            name: String::from("T.16000M"),
            vid,
            pid,
            state: State {
                axes: vec![
                    Axis { page: 1, usage: 0x30, min: 0, max: 16383, bit_size: 14, ..Default::default() },
                    Axis { page: 1, usage: 0x36, min: 0, max: 255, bit_size: 8, ..Default::default() },
                ],
                buttons: vec![Buttons { page: hid::PAGE_BUTTON, usage_min: 1, usage_max: 16, pressed: vec![3], ..Default::default() }],
                ..Default::default()
            },
            mode: ReadMode::Reports,
            ..Default::default()
        };
        set_axis(&mut dev, "X", 16383);
        set_axis(&mut dev, "Slider", 0);
        // X-56 defaults ignore unrelated devices.
        let o_default = compute(&Config::x56_default(), core::slice::from_ref(&dev), Craft::Plane);
        assert_eq!(o_default.roll, None);
        assert_eq!(o_default.throttle_up, None);
        assert_eq!(o_default.pad, 0);

        // Bind to the third-party device and verify round-trip + compute.
        let mut c = Config::x56_default();
        c.enabled = true;
        c.axes[Func::Roll as usize].src = Some(AxisSrc { vid, pid, page: 1, usage: 0x30 });
        c.axes[Func::Throttle as usize].src = Some(AxisSrc { vid, pid, page: 1, usage: 0x36 });
        let l3 = PAD_TARGETS.iter().position(|t| t.key == "l3").unwrap();
        c.buttons[l3] = Some(BtnSrc { vid, pid, n: 3 });
        assert_eq!(c.axes[Func::Roll as usize].src.unwrap().label(), "Dev b10a X");
        assert_eq!(c.buttons[l3].unwrap().label(), "Dev b10a 3");
        let entries = c.entries();
        let loaded = Config::load(|k| entries.iter().find(|(kk, _)| kk == k).map(|(_, v)| v.clone()));
        assert_eq!(loaded, c);
        let o = compute(&loaded, &[dev], Craft::Plane);
        assert!(close(o.roll.unwrap(), 1.0));
        assert!(close(o.throttle_up.unwrap(), 1.0));
        assert_eq!(o.pad, 1 << PAD_TARGETS[l3].index);
    }

    #[test]
    fn heli_collective_off_and_multi_collection_device() {
        let mut devs = x56_devices();
        // Add an empty sibling collection with the same VID:PID before the real throttle.
        let mut sibling = devs[1].clone();
        sibling.state.axes.clear();
        devs.insert(1, sibling);
        set_axis(&mut devs[2], "X", 512); // mid lever
        let mut c = Config::x56_default();
        c.heli_centre = false;
        let o = compute(&c, &devs, Craft::Heli);
        assert!(o.throttle_up.unwrap() > 0.4 && o.throttle_up.unwrap() < 0.6);
        assert_eq!(o.throttle_down, Some(0.0));
    }

    #[test]
    fn launcher_toml_overrides_apply_and_unbind() {
        let mut c = Config::x56_default();
        let toml = [
            ("hotas_fly", "true"),
            ("hotas_heli_centre", "false"),
            ("hotas_axis_roll", "044f:b10a:1:30"),
            ("hotas_axis_roll_invert", "true"),
            ("hotas_axis_roll_deadzone", "12"),
            ("hotas_axis_roll_curve", "2"),
            ("hotas_axis_roll_sens", "150"),
            ("hotas_axis_yaw", "none"),
            ("hotas_btn_l3", "0738:a221:7"),
            ("hotas_btn_rt", "none"),
            ("hotas_btn_dright", "0738:2221:1001"),
        ];
        c.apply_launcher_overrides(|k| {
            toml.iter().find(|(kk, _)| *kk == k).map(|(_, v)| String::from(*v))
        });
        assert!(c.enabled);
        assert!(!c.heli_centre);
        assert_eq!(c.axes[Func::Roll as usize].src, Some(AxisSrc { vid: 0x044f, pid: 0xb10a, page: 1, usage: 0x30 }));
        assert!(c.axes[Func::Roll as usize].invert);
        assert_eq!(c.axes[Func::Roll as usize].deadzone, 12);
        assert_eq!(c.axes[Func::Roll as usize].curve, 2);
        assert_eq!(c.axes[Func::Roll as usize].sens, 150);
        assert_eq!(c.axes[Func::Yaw as usize].src, None);
        let l3 = PAD_TARGETS.iter().position(|t| t.key == "l3").unwrap();
        let rt = PAD_TARGETS.iter().position(|t| t.key == "rt").unwrap();
        let dr = PAD_TARGETS.iter().position(|t| t.key == "dright").unwrap();
        assert_eq!(c.buttons[l3], Some(BtnSrc { vid: X56_VID, pid: X56_THROTTLE, n: 7 }));
        assert_eq!(c.buttons[rt], None);
        assert_eq!(c.buttons[dr], Some(BtnSrc { vid: X56_VID, pid: X56_STICK, n: HAT_BASE + 1 }));
        // Verify launcher_keys() covers every key we applied.
        let keys = Config::launcher_keys();
        for (k, _) in &toml {
            assert!(keys.iter().any(|x| x == k), "missing launcher key {k}");
        }
    }

    #[test]
    fn x56_stick_twist_thumb_and_split_vs_combined_throttle() {
        let mut devs = x56_devices();
        // Move X-56 stick thumb mini-stick (Rx=0x33, Ry=0x34) to extremes; must NOT affect yaw/roll/pitch or D-pad.
        set_axis(&mut devs[0], "X", 32767);
        set_axis(&mut devs[0], "Y", 32767);
        set_axis(&mut devs[0], "Rz", 2047);
        set_axis(&mut devs[0], "Rx", 255);
        set_axis(&mut devs[0], "Ry", 0);
        let cfg = Config::x56_default();
        let o0 = compute(&cfg, &devs, Craft::Plane);
        assert_eq!(o0.roll, Some(0.0));
        assert_eq!(o0.pitch, Some(0.0));
        assert_eq!((o0.yaw_left, o0.yaw_right), (Some(0.0), Some(0.0)));
        assert_eq!(o0.pad, 0, "thumb stick must not trigger pad/D-pad");
        // Thumb stick (Rx=255 -> +1.0, Ry=0 -> -1.0) drives Camera Orbit X/Y by default!
        assert!(close(o0.cam_x.unwrap(), 1.0), "thumb stick Rx drives Camera Orbit X: {:?}", o0.cam_x);
        assert!(close(o0.cam_y.unwrap(), -1.0), "thumb stick Ry drives Camera Orbit Y: {:?}", o0.cam_y);

        // Twisting the stick (Rz=0x35) maps to Yaw/Rudder and NEVER to D-pad.
        set_axis(&mut devs[0], "Rz", 4095);
        let o1 = compute(&cfg, &devs, Craft::Plane);
        assert!(close(o1.yaw_right.unwrap(), 1.0) && o1.yaw_left == Some(0.0));
        assert_eq!(o1.pad, 0, "stick twist must never press D-pad");
        assert_eq!(cfg.axes[Func::Yaw as usize].src.unwrap().label_for(true), "Stick Twist");
        assert_eq!(
            AxisSrc { vid: X56_VID, pid: X56_STICK, page: 1, usage: 0x33 }.label_for(true),
            "Stick Thumb X"
        );
        assert_eq!(
            AxisSrc { vid: X56_VID, pid: X56_STICK, page: 1, usage: 0x34 }.label_for(true),
            "Stick Thumb Y"
        );

        // Combined throttle (default): moving ONLY right lever (Y=0x31) still drives throttle;
        // when both levers report, they average cleanly.
        let mut devs_thr = x56_devices();
        set_axis(&mut devs_thr[1], "Y", 0); // right lever full forward (inverted -> 1.0)
        assert_eq!(cfg.axes[Func::Throttle as usize].src.unwrap().label_for(true), "Throttle Combined");
        let o_comb_r = compute(&cfg, &devs_thr, Craft::Plane);
        assert!(close(o_comb_r.throttle_up.unwrap(), 1.0), "combined mode follows right lever if left unseen");
        set_axis(&mut devs_thr[1], "X", 1023); // left full back, right full forward -> average ~0.5
        let o_comb_avg = compute(&cfg, &devs_thr, Craft::Plane);
        assert!(o_comb_avg.throttle_up.unwrap() > 0.45 && o_comb_avg.throttle_up.unwrap() < 0.55);

        // Split throttle (throttle_combined = false): left (X=0x30) and right (Y=0x31) are independent.
        let mut split = Config::x56_default();
        split.throttle_combined = false;
        assert_eq!(split.axes[Func::Throttle as usize].src.unwrap().label_for(false), "Throttle Left");
        assert_eq!(split.axes[Func::ThrottleRight as usize].src.unwrap().label_for(false), "Throttle Right");
        let o_split = compute(&split, &devs_thr, Craft::Plane);
        // Right lever is 0 (1.0 forward), left lever is 1023 (0.0 idle): throttle_right = 1.0, avg = 0.5.
        assert!(close(o_split.throttle_right.unwrap(), 1.0), "split mode reads right lever independently");
        assert!(o_split.throttle_up.unwrap() > 0.45 && o_split.throttle_up.unwrap() < 0.55);
        // On a helicopter in split mode, left lever alone drives collective.
        let mut split_heli = split.clone();
        split_heli.heli_centre = false;
        let o_split_h = compute(&split_heli, &devs_thr, Craft::Heli);
        assert_eq!(o_split_h.throttle_up, Some(0.0));
        // Round-trip throttle_combined via store and launcher overrides.
        let entries = split.entries();
        assert_eq!(Config::load(|k| entries.iter().find(|(kk, _)| kk == k).map(|(_, v)| v.clone())).throttle_combined, false);
        let mut from_toml = Config::x56_default();
        from_toml.apply_launcher_overrides(|k| (k == "hotas_throttle_combined").then(|| String::from("false")));
        assert!(!from_toml.throttle_combined);
    }

    #[test]
    fn camera_orbit_follow_cam_and_on_foot_buttons() {
        let mut c = Config::x56_default();
        assert!(c.cam_follow, "Follow Camera (Auto-Recenter) defaults to ON");
        assert_eq!(c.axes[Func::CamX as usize].src, Some(AxisSrc { vid: X56_VID, pid: X56_STICK, page: 1, usage: 0x33 }));
        assert_eq!(c.axes[Func::CamY as usize].src, Some(AxisSrc { vid: X56_VID, pid: X56_STICK, page: 1, usage: 0x34 }));
        assert_eq!(c.buttons[PAD_TARGETS.iter().position(|t| t.key == "rb").unwrap()], Some(BtnSrc { vid: X56_VID, pid: X56_STICK, n: 1 }));
        assert_eq!(c.buttons[PAD_TARGETS.iter().position(|t| t.key == "rt").unwrap()], None, "RT (Throttle) must NOT default to stick trigger");

        // Bind Enter Aircraft (Y), Change View (X), Landing Gear (L3), and Toggle Follow Camera + Flight Systems buttons.
        let y_i = PAD_TARGETS.iter().position(|t| t.key == "y").unwrap();
        let x_i = PAD_TARGETS.iter().position(|t| t.key == "x").unwrap();
        let l3_i = PAD_TARGETS.iter().position(|t| t.key == "l3").unwrap();
        c.buttons[y_i] = Some(BtnSrc { vid: X56_VID, pid: X56_STICK, n: 4 });
        c.buttons[x_i] = Some(BtnSrc { vid: X56_VID, pid: X56_STICK, n: 5 });
        c.buttons[l3_i] = Some(BtnSrc { vid: X56_VID, pid: X56_STICK, n: 6 });
        c.mod_buttons[ModAction::CamFollow as usize] = Some(BtnSrc { vid: X56_VID, pid: X56_STICK, n: 7 });
        c.mod_buttons[ModAction::Afterburner as usize] = Some(BtnSrc { vid: X56_VID, pid: X56_THROTTLE, n: 5 });
        c.mod_buttons[ModAction::Airbrake as usize] = Some(BtnSrc { vid: X56_VID, pid: X56_THROTTLE, n: 6 });

        let mut devs = x56_devices();
        let _ = apply_test_file(&mut devs, "0738:2221 button 1\n0738:2221 button 4\n0738:2221 button 5\n0738:2221 button 6\n0738:2221 button 7\n0738:a221 button 5");
        let o_air = compute(&c, &devs, Craft::Plane);
        assert!(o_air.action_down(ModAction::CamFollow));
        assert!(o_air.action_down(ModAction::Afterburner));
        assert!(!o_air.action_down(ModAction::Airbrake));
        assert_ne!(o_air.pad & (1 << PAD_TARGETS[l3_i].index), 0);
        assert_ne!(o_air.pad & (1 << PAD_TARGETS[x_i].index), 0);

        // On foot: ONLY Y (Enter Aircraft) passes through; L3, X, and RB stay gated.
        let on_foot = compute_on_foot(&c, &devs);
        assert_eq!(on_foot, 1 << PAD_TARGETS[y_i].index);

        // Round-trip cam_follow + flight-systems config + mod_buttons via store and launcher TOML overrides.
        c.cam_follow = false;
        c.sys_ab_switch = true;
        c.sys_ab_boost = 155;
        c.sys_mach_speed = 110;
        let entries = c.entries();
        let loaded = Config::load(|k| entries.iter().find(|(kk, _)| kk == k).map(|(_, v)| v.clone()));
        assert_eq!(loaded, c);

        let toml = [
            ("hotas_cam_follow", "false"),
            ("hotas_btn_cam_follow", "0738:a221:12"),
            ("hotas_btn_afterburner", "0738:a221:15"),
            ("hotas_btn_flaps_down", "0738:a221:16"),
            ("hotas_btn_rev_thrust", "0738:a221:17"),
            ("hotas_btn_eng1", "0738:a221:18"),
            ("hotas_axis_cam_x", "0738:a221:1:33"),
            ("hotas_axis_cam_y_invert", "true"),
            ("hotas_axis_airbrake", "0738:a221:1:36"),
            ("hotas_axis_flaps", "0738:a221:1:37"),
            ("sys_ab_switch", "true"),
            ("sys_ab_hold", "true"),
            ("sys_ab_boost", "160"),
            ("sys_mach_cone", "false"),
            ("sys_mach_speed", "140"),
            ("sys_airbrake_hold", "true"),
            ("sys_rev_hold", "true"),
        ];
        let mut from_toml = Config::x56_default();
        from_toml.apply_launcher_overrides(|k| toml.iter().find(|(kk, _)| *kk == k).map(|(_, v)| String::from(*v)));
        assert!(!from_toml.cam_follow);
        assert_eq!(from_toml.mod_buttons[ModAction::CamFollow as usize], Some(BtnSrc { vid: X56_VID, pid: X56_THROTTLE, n: 12 }));
        assert_eq!(from_toml.mod_buttons[ModAction::Afterburner as usize], Some(BtnSrc { vid: X56_VID, pid: X56_THROTTLE, n: 15 }));
        assert_eq!(from_toml.mod_buttons[ModAction::FlapsDown as usize], Some(BtnSrc { vid: X56_VID, pid: X56_THROTTLE, n: 16 }));
        assert_eq!(from_toml.mod_buttons[ModAction::RevThrust as usize], Some(BtnSrc { vid: X56_VID, pid: X56_THROTTLE, n: 17 }));
        assert_eq!(from_toml.mod_buttons[ModAction::Eng1 as usize], Some(BtnSrc { vid: X56_VID, pid: X56_THROTTLE, n: 18 }));
        assert_eq!(from_toml.axes[Func::CamX as usize].src, Some(AxisSrc { vid: X56_VID, pid: X56_THROTTLE, page: 1, usage: 0x33 }));
        assert!(from_toml.axes[Func::CamY as usize].invert);
        assert_eq!(from_toml.axes[Func::Airbrake as usize].src, Some(AxisSrc { vid: X56_VID, pid: X56_THROTTLE, page: 1, usage: 0x36 }));
        assert_eq!(from_toml.axes[Func::Flaps as usize].src, Some(AxisSrc { vid: X56_VID, pid: X56_THROTTLE, page: 1, usage: 0x37 }));
        assert!(from_toml.sys_ab_switch && from_toml.sys_ab_hold && from_toml.sys_ab_boost == 160);
        assert!(!from_toml.sys_mach_cone && from_toml.sys_mach_speed == 140);
        assert!(from_toml.sys_airbrake_hold && from_toml.sys_rev_hold);
        let keys = Config::launcher_keys();
        for (k, _) in &toml {
            assert!(keys.iter().any(|x| x == k), "missing launcher key {k}");
        }
    }

    #[test]
    fn phase2_launcher_keys_and_actions_round_trip() {
        let toml = [
            ("sys_glim_hold", "false"),
            ("sys_overg_break", "true"),
            ("sys_overg_limit", "115"),
            ("sys_overg_secs", "35"),
            ("sys_heli_gov_off", "true"),
            ("sys_heli_tail_auth", "140"),
            ("sys_cm_all_aircraft", "false"),
            ("sys_cm_salvo", "5"),
            ("sys_cm_cooldown", "2250"),
            ("sys_ds_haptics", "false"),
            ("sys_cold_start", "true"),
            ("hotas_axis_rotor_rpm", "0738:a221:1:35"),
            ("hotas_axis_rotor_rpm_invert", "true"),
            ("hotas_btn_glim_override", "0738:2221:4"),
            ("hotas_btn_flares", "0738:2221:5"),
            ("hotas_btn_chaff", "0738:2221:6"),
            ("hotas_btn_heli_gov", "0738:a221:7"),
            ("hotas_btn_heli_tail_cut", "0738:a221:8"),
            ("hotas_btn_engine_master", "0738:a221:9"),
        ];
        let mut cfg = Config::x56_default();
        cfg.apply_launcher_overrides(|k| toml.iter().find(|(kk, _)| *kk == k).map(|(_, v)| String::from(*v)));
        assert!(!cfg.sys_glim_hold);
        assert!(cfg.sys_overg_break);
        assert_eq!(cfg.sys_overg_limit, 115);
        assert_eq!(cfg.sys_overg_secs, 35);
        assert!(cfg.sys_heli_gov_off);
        assert_eq!(cfg.sys_heli_tail_auth, 140);
        assert!(!cfg.sys_cm_all_aircraft);
        assert_eq!(cfg.sys_cm_salvo, 5);
        assert_eq!(cfg.sys_cm_cooldown, 2250);
        assert!(!cfg.sys_ds_haptics);
        assert!(cfg.sys_cold_start);
        assert_eq!(
            cfg.axes[Func::RotorRpm as usize].src,
            Some(AxisSrc { vid: X56_VID, pid: X56_THROTTLE, page: 1, usage: 0x35 })
        );
        assert!(cfg.axes[Func::RotorRpm as usize].invert);
        assert_eq!(cfg.mod_buttons[ModAction::GlimOverride as usize], Some(BtnSrc { vid: X56_VID, pid: X56_STICK, n: 4 }));
        assert_eq!(cfg.mod_buttons[ModAction::Flares as usize], Some(BtnSrc { vid: X56_VID, pid: X56_STICK, n: 5 }));
        assert_eq!(cfg.mod_buttons[ModAction::Chaff as usize], Some(BtnSrc { vid: X56_VID, pid: X56_STICK, n: 6 }));
        assert_eq!(cfg.mod_buttons[ModAction::HeliGov as usize], Some(BtnSrc { vid: X56_VID, pid: X56_THROTTLE, n: 7 }));
        assert_eq!(cfg.mod_buttons[ModAction::HeliTailCut as usize], Some(BtnSrc { vid: X56_VID, pid: X56_THROTTLE, n: 8 }));
        assert_eq!(cfg.mod_buttons[ModAction::EngineMaster as usize], Some(BtnSrc { vid: X56_VID, pid: X56_THROTTLE, n: 9 }));

        let entries = cfg.entries();
        let reloaded = Config::load(|k| entries.iter().find(|(kk, _)| kk == k).map(|(_, v)| v.clone()));
        assert_eq!(reloaded, cfg);

        let keys = Config::launcher_keys();
        for (k, _) in &toml {
            assert!(keys.iter().any(|x| x == k), "missing launcher key {k}");
        }

        // Verify compute() delivers rotor_rpm_axis and new mod_actions cleanly.
        let mut devs = x56_devices();
        let bad = apply_test_file(&mut devs, "0738:a221 Rz 64\n0738:2221 button 4\n0738:2221 button 5\n0738:a221 button 8");
        assert!(bad.is_empty(), "bad lines: {bad:?}");
        let o = compute(&cfg, &devs, Craft::Heli);
        assert!(o.rotor_rpm_axis.unwrap_or(0.0) > 0.7); // inverted raw 64/255 (~-0.5 -> +0.5 -> ~0.75)
        assert!(o.action_down(ModAction::GlimOverride));
        assert!(o.action_down(ModAction::Flares));
        assert!(!o.action_down(ModAction::Chaff));
        assert!(o.action_down(ModAction::HeliTailCut));
    }

    #[test]
    fn heli_flight_mode_preset_toggles_all_manual_settings() {
        let mut c = Config::x56_default();
        assert!(!c.heli_is_manual());
        c.set_heli_flight_mode(true);
        assert!(c.heli_is_manual());
        assert!(!c.heli_centre);
        assert!(c.sys_heli_gov_off);
        assert!(c.sys_cold_start);
        assert_eq!(c.sys_heli_tail_auth, 100);
        c.set_heli_flight_mode(false);
        assert!(!c.heli_is_manual());
        assert!(c.heli_centre);
        assert!(!c.sys_heli_gov_off);
        assert!(!c.sys_cold_start);
    }
}
