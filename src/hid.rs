//! HOTAS Check, second backend: reads joysticks, throttles and gamepads straight from HID
//! (hid.dll + SetupAPI), for devices that Windows' old joystick API (winmm) lists but maps nothing
//! on, such as the Logitech/Saitek X56 (0.4.2: winmm gave 0 axes and no buttons for both halves).
//!
//! Read-only by design: devices are opened with shared read/write sharing (other apps and the game
//! keep working), input reports are read without blocking (overlapped `ReadFile`, with
//! `HidD_GetInputReport` as a fallback), nothing is ever written, no output or feature report is
//! sent, and every handle is closed when the HOTAS page closes or the mod unloads. hid.dll,
//! setupapi.dll and the kernel32 calls are resolved at run time like winmm (no static imports).
//!
//! The decoding (caps to axes, buttons and hats; ranges; hat angles) is plain Rust over the
//! [`Parser`] trait, so it is unit-tested with synthetic caps and reports; on Windows the parser
//! is hid.dll's `HidP_GetUsageValue` / `HidP_GetUsages`.
//!
//! For flying with a stick later: [`snapshot`] gives each open device's axes with
//! [`Axis::norm`] (-1000..=1000) and [`Device::axis`] finds one by usage.

// Off Windows only the decoding is used (tests).
#![cfg_attr(not(all(target_os = "windows", target_arch = "x86_64")), allow(dead_code))]

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

// --- HID usages -------------------------------------------------------------------------------

pub const PAGE_GENERIC: u16 = 0x01;
pub const PAGE_SIMULATION: u16 = 0x02;
pub const PAGE_BUTTON: u16 = 0x09;
pub const USAGE_JOYSTICK: u16 = 0x04;
pub const USAGE_GAMEPAD: u16 = 0x05;
pub const USAGE_MULTI_AXIS: u16 = 0x08;
pub const USAGE_HAT: u16 = 0x39;

pub const HIDP_STATUS_SUCCESS: u32 = 0x0011_0000;
#[allow(dead_code)]
pub const HIDP_STATUS_USAGE_NOT_FOUND: u32 = 0xC011_0004;
pub const HIDP_STATUS_INCOMPATIBLE_REPORT_ID: u32 = 0xC011_000A;

/// Whether a top-level collection is a game controller: Generic Desktop joystick, gamepad or
/// multi-axis controller (keyboards, mice and vendor collections are never opened for reading).
pub fn is_game_controller(usage_page: u16, usage: u16) -> bool {
    usage_page == PAGE_GENERIC && matches!(usage, USAGE_JOYSTICK | USAGE_GAMEPAD | USAGE_MULTI_AXIS)
}

/// A collection that is never opened for reading, whatever values it has: pointers, mice,
/// keyboards, keypads, system controls, consumer controls (media keys) and digitizers.
pub fn never_read(usage_page: u16, usage: u16) -> Option<&'static str> {
    match (usage_page, usage) {
        (PAGE_GENERIC, 0x01) => Some("pointer"),
        (PAGE_GENERIC, 0x02) => Some("mouse"),
        (PAGE_GENERIC, 0x06) => Some("keyboard"),
        (PAGE_GENERIC, 0x07) => Some("keypad"),
        (PAGE_GENERIC, 0x80) => Some("system control"),
        (0x0C, _) => Some("consumer control"),
        (0x0D, _) => Some("digitizer"),
        _ => None,
    }
}

/// How many distinct axes a device has: Generic Desktop X, Y, Z, Rx, Ry, Rz, Slider, Dial, Wheel
/// (0x30..0x38) and any Simulation page usage (rudder, throttle, ...).
pub fn axis_count(c: &DeviceCaps) -> usize {
    let mut seen: Vec<(u16, u16)> = Vec::new();
    for v in &c.values {
        for u in v.usage_min..=v.usage_max.max(v.usage_min) {
            let axis = (v.page == PAGE_GENERIC && (0x30..=0x38).contains(&u)) || v.page == PAGE_SIMULATION;
            if axis && !seen.contains(&(v.page, u)) {
                seen.push((v.page, u));
            }
        }
    }
    seen.len()
}

/// Whether a collection is read as a joystick, and why (or why not). A Generic Desktop joystick,
/// gamepad or multi-axis controller always is; any other collection that has at least two axes is
/// too (some sticks and throttles, such as the X56 halves, may report a vendor or blank top-level
/// usage), except the kinds [`never_read`] lists.
pub fn accept(c: &DeviceCaps) -> Result<&'static str, String> {
    if is_game_controller(c.usage_page, c.usage) {
        return Ok("game controller");
    }
    if let Some(kind) = never_read(c.usage_page, c.usage) {
        return Err(format!("skipped: {kind}"));
    }
    match axis_count(c) {
        n if n >= 2 => Ok("joystick-like (axes, non-standard usage)"),
        n => Err(format!("skipped: {n} axis value(s), not a joystick")),
    }
}

/// `vid_XXXX` / `pid_XXXX` from a HID device path (so interfaces that can't be opened still show
/// whose they are).
pub fn vid_pid_from_path(path: &str) -> (u16, u16) {
    let low = path.to_ascii_lowercase();
    let hex4 = |key: &str| {
        low.find(key)
            .and_then(|i| low.get(i + key.len()..i + key.len() + 4))
            .and_then(|h| u16::from_str_radix(h, 16).ok())
            .unwrap_or(0)
    };
    (hex4("vid_"), hex4("pid_"))
}

/// The part of a HID device path that names the interface and collection
/// (`vid_0738&pid_2221&mi_00&col01`), without the instance id.
pub fn path_tag(path: &str) -> String {
    let low = path.to_ascii_lowercase();
    let start = low.find("vid_").unwrap_or(0);
    let rest = &low[start..];
    let end = rest.find('#').unwrap_or(rest.len());
    String::from(&rest[..end])
}

/// One HID interface the last scan saw, and what became of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Iface {
    pub tag: String,
    pub vid: u16,
    pub pid: u16,
    /// Its caps, when they could be read.
    pub caps: Option<DeviceCaps>,
    /// Whether it is on the HOTAS page.
    pub accepted: bool,
    /// What happened: "game controller", "skipped: keyboard", "probe open failed (error 5)", ...
    pub verdict: String,
}

impl Iface {
    /// One line for the log.
    pub fn line(&self) -> String {
        let caps = match &self.caps {
            Some(c) => format!(
                "collection {:02x}:{:02x} ({}) in {} out {} feat {} bytes, {} value caps ({} axes), {} button caps",
                c.usage_page,
                c.usage,
                collection_name(c.usage_page, c.usage),
                c.input_len,
                c.output_len,
                c.feature_len,
                c.values.len(),
                axis_count(c),
                c.buttons.len()
            ),
            None => String::from("no caps"),
        };
        format!("{:04x}:{:04x} {} {}: {}", self.vid, self.pid, self.tag, caps, self.verdict)
    }
}

/// What kind of controller the top-level collection says it is.
pub fn collection_name(usage_page: u16, usage: u16) -> &'static str {
    match (usage_page, usage) {
        (PAGE_GENERIC, USAGE_JOYSTICK) => "Joystick",
        (PAGE_GENERIC, USAGE_GAMEPAD) => "Gamepad",
        (PAGE_GENERIC, USAGE_MULTI_AXIS) => "Multi-axis",
        _ => "Other",
    }
}

/// An axis' name, e.g. `X`, `Rz`, `Slider`, `Rudder`; `p:u` in hex for anything else.
pub fn axis_name(page: u16, usage: u16) -> String {
    let n = match (page, usage) {
        (PAGE_GENERIC, 0x30) => "X",
        (PAGE_GENERIC, 0x31) => "Y",
        (PAGE_GENERIC, 0x32) => "Z",
        (PAGE_GENERIC, 0x33) => "Rx",
        (PAGE_GENERIC, 0x34) => "Ry",
        (PAGE_GENERIC, 0x35) => "Rz",
        (PAGE_GENERIC, 0x36) => "Slider",
        (PAGE_GENERIC, 0x37) => "Dial",
        (PAGE_GENERIC, 0x38) => "Wheel",
        (PAGE_GENERIC, USAGE_HAT) => "Hat",
        (PAGE_SIMULATION, 0xB0) => "Aileron",
        (PAGE_SIMULATION, 0xB8) => "Elevator",
        (PAGE_SIMULATION, 0xBA) => "Rudder",
        (PAGE_SIMULATION, 0xBB) => "Throttle",
        (PAGE_SIMULATION, 0xC4) => "Accel",
        (PAGE_SIMULATION, 0xC5) => "Brake",
        (PAGE_SIMULATION, 0xC8) => "Steering",
        _ => return format!("{page:02x}:{usage:02x}"),
    };
    String::from(n)
}

// --- Caps (what the device says it has) -------------------------------------------------------

/// One input value capability (`HIDP_VALUE_CAPS`), flattened.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ValueCap {
    pub page: u16,
    pub report_id: u8,
    pub link: u16,
    pub is_range: bool,
    pub usage_min: u16,
    pub usage_max: u16,
    pub bit_size: u16,
    pub report_count: u16,
    pub logical_min: i32,
    pub logical_max: i32,
    pub physical_min: i32,
    pub physical_max: i32,
    pub units: u32,
    pub units_exp: u32,
    pub has_null: bool,
    pub absolute: bool,
}

/// One input button capability (`HIDP_BUTTON_CAPS`), flattened.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ButtonCap {
    pub page: u16,
    pub report_id: u8,
    pub link: u16,
    pub is_range: bool,
    pub usage_min: u16,
    pub usage_max: u16,
}

/// A device's input capabilities (`HidP_GetCaps` + value and button caps).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeviceCaps {
    pub usage_page: u16,
    pub usage: u16,
    pub input_len: u16,
    pub output_len: u16,
    pub feature_len: u16,
    pub link_nodes: u16,
    pub values: Vec<ValueCap>,
    pub buttons: Vec<ButtonCap>,
}

/// `HIDP_CAPS` as hid.dll fills it (64 bytes).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RawCaps {
    pub usage: u16,
    pub usage_page: u16,
    pub input_len: u16,
    pub output_len: u16,
    pub feature_len: u16,
    pub reserved: [u16; 17],
    pub link_nodes: u16,
    pub input_button_caps: u16,
    pub input_value_caps: u16,
    pub input_data_indices: u16,
    pub output_button_caps: u16,
    pub output_value_caps: u16,
    pub output_data_indices: u16,
    pub feature_button_caps: u16,
    pub feature_value_caps: u16,
    pub feature_data_indices: u16,
}

/// `HIDP_VALUE_CAPS` (72 bytes). `u` is the Range/NotRange union: UsageMin (or Usage) at 0,
/// UsageMax at 1.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RawValueCaps {
    pub usage_page: u16,
    pub report_id: u8,
    pub is_alias: u8,
    pub bit_field: u16,
    pub link_collection: u16,
    pub link_usage: u16,
    pub link_usage_page: u16,
    pub is_range: u8,
    pub is_string_range: u8,
    pub is_designator_range: u8,
    pub is_absolute: u8,
    pub has_null: u8,
    pub reserved: u8,
    pub bit_size: u16,
    pub report_count: u16,
    pub reserved2: [u16; 5],
    pub units_exp: u32,
    pub units: u32,
    pub logical_min: i32,
    pub logical_max: i32,
    pub physical_min: i32,
    pub physical_max: i32,
    pub u: [u16; 8],
}

/// `HIDP_BUTTON_CAPS` (72 bytes), same union layout as [`RawValueCaps`].
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RawButtonCaps {
    pub usage_page: u16,
    pub report_id: u8,
    pub is_alias: u8,
    pub bit_field: u16,
    pub link_collection: u16,
    pub link_usage: u16,
    pub link_usage_page: u16,
    pub is_range: u8,
    pub is_string_range: u8,
    pub is_designator_range: u8,
    pub is_absolute: u8,
    pub report_count: u16,
    pub reserved2: u16,
    pub reserved: [u32; 9],
    pub u: [u16; 8],
}

impl From<&RawValueCaps> for ValueCap {
    fn from(r: &RawValueCaps) -> Self {
        let range = r.is_range != 0;
        ValueCap {
            page: r.usage_page,
            report_id: r.report_id,
            link: r.link_collection,
            is_range: range,
            usage_min: r.u[0],
            usage_max: if range { r.u[1] } else { r.u[0] },
            bit_size: r.bit_size,
            report_count: r.report_count,
            logical_min: r.logical_min,
            logical_max: r.logical_max,
            physical_min: r.physical_min,
            physical_max: r.physical_max,
            units: r.units,
            units_exp: r.units_exp,
            has_null: r.has_null != 0,
            absolute: r.is_absolute != 0,
        }
    }
}

impl From<&RawButtonCaps> for ButtonCap {
    fn from(r: &RawButtonCaps) -> Self {
        let range = r.is_range != 0;
        ButtonCap {
            page: r.usage_page,
            report_id: r.report_id,
            link: r.link_collection,
            is_range: range,
            usage_min: r.u[0],
            usage_max: if range { r.u[1] } else { r.u[0] },
        }
    }
}

impl DeviceCaps {
    pub fn from_raw(c: &RawCaps, values: &[RawValueCaps], buttons: &[RawButtonCaps]) -> Self {
        DeviceCaps {
            usage_page: c.usage_page,
            usage: c.usage,
            input_len: c.input_len,
            output_len: c.output_len,
            feature_len: c.feature_len,
            link_nodes: c.link_nodes,
            values: values.iter().map(ValueCap::from).collect(),
            buttons: buttons.iter().map(ButtonCap::from).collect(),
        }
    }

    /// The input report ids the device uses (just `[0]` when it uses none).
    pub fn report_ids(&self) -> Vec<u8> {
        let mut ids: Vec<u8> = self
            .values
            .iter()
            .map(|v| v.report_id)
            .chain(self.buttons.iter().map(|b| b.report_id))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            ids.push(0);
        }
        ids
    }
}

/// Whether a value cap's usages are axes we show (Generic Desktop and Simulation pages; vendor
/// pages are only logged). Arrays (`report_count > 1` without a range) are only logged too.
fn shows_value(v: &ValueCap) -> bool {
    matches!(v.page, PAGE_GENERIC | PAGE_SIMULATION) && (v.is_range || v.report_count <= 1)
}

/// The logical range as it is really meant. Some descriptors give an unsigned 16-bit range as
/// 0..-1 (the max read back as a signed number); that is 0..65535.
pub fn effective_range(v: &ValueCap) -> (i32, i32) {
    let (lo, hi) = (v.logical_min, v.logical_max);
    if lo >= 0 && hi < lo && v.bit_size > 0 && v.bit_size < 32 {
        let mask = (1u32 << v.bit_size) - 1;
        return (lo, (hi as u32 & mask) as i32);
    }
    (lo, hi)
}

/// The raw bits `HidP_GetUsageValue` returns, as the value the descriptor means: sign-extended
/// from `bit_size` when the logical range is signed.
pub fn raw_to_value(raw: u32, v: &ValueCap) -> i32 {
    let (lo, _) = effective_range(v);
    let bits = v.bit_size as u32;
    if lo < 0 && bits > 0 && bits < 32 {
        let shift = 32 - bits;
        ((raw << shift) as i32) >> shift
    } else {
        raw as i32
    }
}

/// `value` within `lo..=hi` as -1000..=1000 (centre 0), clamped.
pub fn norm(value: i32, lo: i32, hi: i32) -> i32 {
    if hi <= lo {
        return 0;
    }
    let v = value.clamp(lo, hi) as i64;
    let span = hi as i64 - lo as i64;
    (((v - lo as i64) * 2000 + span / 2) / span - 1000) as i32
}

/// A hat value as degrees clockwise from up (0, 45, ... 315), or `None` when centred (outside the
/// logical range, the HID null state).
pub fn hat_degrees(value: i32, lo: i32, hi: i32) -> Option<u16> {
    if hi < lo || value < lo || value > hi {
        return None;
    }
    let positions = (hi - lo + 1) as i64;
    Some((((value - lo) as i64 * 360) / positions) as u16)
}

// --- Live state ---------------------------------------------------------------------------------

/// One axis and its latest value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Axis {
    pub page: u16,
    pub usage: u16,
    pub report_id: u8,
    pub link: u16,
    pub min: i32,
    pub max: i32,
    pub bit_size: u16,
    /// Latest value in `min..=max` (sign-extended); 0 until a report carried it.
    pub value: i32,
    pub seen: bool,
    /// The lowest and highest value reports carried since the device was opened (Log Devices
    /// shows how far each control was moved while it recorded).
    pub travel: Option<(i32, i32)>,
}

impl Axis {
    pub fn name(&self) -> String {
        axis_name(self.page, self.usage)
    }
    /// -1000..=1000, centre 0.
    pub fn norm(&self) -> i32 {
        norm(self.value, self.min, self.max)
    }
    /// -100..=100 (what the menu shows).
    pub fn percent(&self) -> i32 {
        let n = self.norm();
        (n + if n >= 0 { 5 } else { -5 }) / 10
    }
}

/// One hat switch and its latest direction.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hat {
    pub report_id: u8,
    pub link: u16,
    pub min: i32,
    pub max: i32,
    pub bit_size: u16,
    pub degrees: Option<u16>,
}

/// One run of buttons (one button cap) and which of them are down.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Buttons {
    pub page: u16,
    pub report_id: u8,
    pub usage_min: u16,
    pub usage_max: u16,
    pub pressed: Vec<u16>,
}

/// A device's latest input, built from its caps and updated by every input report.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub axes: Vec<Axis>,
    pub hats: Vec<Hat>,
    pub buttons: Vec<Buttons>,
    pub reports: u32,
    /// The status of the last failed HidP call, for the log.
    pub last_error: Option<u32>,
}

impl State {
    pub fn new(caps: &DeviceCaps) -> Self {
        let mut s = State::default();
        for v in caps.values.iter().filter(|v| shows_value(v)) {
            let (min, max) = effective_range(v);
            for usage in v.usage_min..=v.usage_max.max(v.usage_min) {
                if v.page == PAGE_GENERIC && usage == USAGE_HAT {
                    s.hats.push(Hat { report_id: v.report_id, link: v.link, min, max, bit_size: v.bit_size, degrees: None });
                } else {
                    s.axes.push(Axis {
                        page: v.page,
                        usage,
                        report_id: v.report_id,
                        link: v.link,
                        min,
                        max,
                        bit_size: v.bit_size,
                        value: 0,
                        seen: false,
                        travel: None,
                    });
                }
            }
        }
        for b in &caps.buttons {
            s.buttons.push(Buttons {
                page: b.page,
                report_id: b.report_id,
                usage_min: b.usage_min,
                usage_max: b.usage_max.max(b.usage_min),
                pressed: Vec::new(),
            });
        }
        s
    }

    /// How many buttons the device has.
    pub fn button_count(&self) -> u32 {
        self.buttons.iter().map(|b| (b.usage_max - b.usage_min) as u32 + 1).sum()
    }

    /// The pressed buttons, numbered from 1 in caps order (on the Button page that is the button
    /// number; other pages continue the count).
    pub fn pressed(&self) -> Vec<u32> {
        let mut out = Vec::new();
        let mut base = 0u32;
        for b in &self.buttons {
            for &u in &b.pressed {
                if b.page == PAGE_BUTTON && base == 0 {
                    out.push(u as u32);
                } else {
                    out.push(base + (u - b.usage_min) as u32 + 1);
                }
            }
            base += (b.usage_max - b.usage_min) as u32 + 1;
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// What reads values out of a raw input report: hid.dll's HidP_* on Windows, a synthetic layout
/// in the tests.
pub trait Parser {
    /// `HidP_GetUsageValue`: the raw bits of `usage`, or the HIDP status on failure.
    fn usage_value(&self, page: u16, link: u16, usage: u16, report: &[u8]) -> Result<u32, u32>;
    /// `HidP_GetUsages`: every pressed usage of `page` in the report (all link collections).
    fn usages(&self, page: u16, report: &[u8]) -> Result<Vec<u16>, u32>;
}

/// Applies one input report to `state`. Only the parts whose report id matches the report's
/// first byte change; the rest keep their last value (devices with several input reports).
pub fn decode(state: &mut State, parser: &impl Parser, report: &[u8]) {
    let Some(&id) = report.first() else { return };
    state.reports = state.reports.wrapping_add(1);
    for a in state.axes.iter_mut().filter(|a| a.report_id == id) {
        let cap = ValueCap { logical_min: a.min, logical_max: a.max, bit_size: a.bit_size, ..Default::default() };
        match parser.usage_value(a.page, a.link, a.usage, report) {
            Ok(raw) => {
                a.value = raw_to_value(raw, &cap);
                a.seen = true;
                a.travel = Some(match a.travel {
                    Some((lo, hi)) => (lo.min(a.value), hi.max(a.value)),
                    None => (a.value, a.value),
                });
            }
            Err(HIDP_STATUS_INCOMPATIBLE_REPORT_ID) => {}
            Err(e) => state.last_error = Some(e),
        }
    }
    for h in state.hats.iter_mut().filter(|h| h.report_id == id) {
        let cap = ValueCap { logical_min: h.min, logical_max: h.max, bit_size: h.bit_size, ..Default::default() };
        match parser.usage_value(PAGE_GENERIC, h.link, USAGE_HAT, report) {
            Ok(raw) => h.degrees = hat_degrees(raw_to_value(raw, &cap), h.min, h.max),
            Err(HIDP_STATUS_INCOMPATIBLE_REPORT_ID) => {}
            Err(e) => state.last_error = Some(e),
        }
    }
    // One HidP_GetUsages per page, shared by that page's button caps.
    let mut pages: Vec<u16> = state.buttons.iter().filter(|b| b.report_id == id).map(|b| b.page).collect();
    pages.sort_unstable();
    pages.dedup();
    for page in pages {
        match parser.usages(page, report) {
            Ok(down) => {
                for b in state.buttons.iter_mut().filter(|b| b.page == page && b.report_id == id) {
                    b.pressed = down.iter().copied().filter(|u| (b.usage_min..=b.usage_max).contains(u)).collect();
                    b.pressed.sort_unstable();
                    b.pressed.dedup();
                }
            }
            Err(HIDP_STATUS_INCOMPATIBLE_REPORT_ID) => {}
            Err(e) => state.last_error = Some(e),
        }
    }
}

// --- Devices --------------------------------------------------------------------------------------

/// How a device is being read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReadMode {
    /// Overlapped `ReadFile` (input reports as the device sends them).
    #[default]
    Reports,
    /// `HidD_GetInputReport` (overlapped reads failed).
    Polled,
    /// Opened for its caps only (no read access, or reads keep failing).
    CapsOnly,
    /// Unplugged since it was opened.
    Gone,
}

impl ReadMode {
    pub fn name(self) -> &'static str {
        match self {
            ReadMode::Reports => "input reports",
            ReadMode::Polled => "polled",
            ReadMode::CapsOnly => "caps only",
            ReadMode::Gone => "unplugged",
        }
    }
}

/// One open HID game controller, as the HOTAS page and (later) the flight controls see it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub name: String,
    pub maker: String,
    pub vid: u16,
    pub pid: u16,
    pub version: u16,
    pub caps: DeviceCaps,
    pub state: State,
    pub mode: ReadMode,
    /// Why the device can't be read, when `mode` is CapsOnly or Gone.
    pub note: String,
    /// The latest input report's bytes (first 64), for the log.
    pub last_report: Vec<u8>,
}

// `live` and `axis` are the API the flight controls will use (not wired up yet).
#[allow(dead_code)]
impl Device {
    /// Whether values come from the device (read access and at least one report so far).
    pub fn live(&self) -> bool {
        matches!(self.mode, ReadMode::Reports | ReadMode::Polled) && self.state.reports > 0
    }
    /// The axis with this usage, -1000..=1000 (for mapping to flight controls later).
    pub fn axis(&self, page: u16, usage: u16) -> Option<i32> {
        self.state.axes.iter().find(|a| a.page == page && a.usage == usage && a.seen).map(Axis::norm)
    }
    /// A short label: product string, else `HID vvvv:pppp`.
    pub fn label(&self) -> String {
        if self.name.trim().is_empty() {
            format!("HID {:04x}:{:04x}", self.vid, self.pid)
        } else {
            String::from(self.name.trim())
        }
    }
}

/// An axis' value for display: `+12`, or `--` until a report carried it.
pub fn axis_value(a: &Axis) -> String {
    if a.seen {
        format!("{:+}", a.percent())
    } else {
        String::from("--")
    }
}

/// Axes as `X+12 Y-3 Rz+100` (`X--` for one no report carried yet; `none` without axes).
pub fn axes_line(axes: &[Axis]) -> String {
    if axes.is_empty() {
        return String::from("none");
    }
    axes.iter().map(|a| format!("{}{}", a.name(), axis_value(a))).collect::<Vec<_>>().join(" ")
}

/// The range each axis moved through since the device was opened, as `X 0..65535`; `none` when
/// no report carried a value.
pub fn travel_line(axes: &[Axis]) -> String {
    let v: Vec<String> = axes
        .iter()
        .filter_map(|a| a.travel.map(|(lo, hi)| format!("{} {lo}..{hi}", a.name())))
        .collect();
    if v.is_empty() {
        String::from("none")
    } else {
        v.join(" ")
    }
}

/// Hats as `45` / `centred`, space separated.
pub fn hats_line(hats: &[Hat]) -> String {
    hats.iter()
        .map(|h| match h.degrees {
            Some(d) => format!("{d}"),
            None => String::from("centred"),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn usage_span(page: u16, lo: u16, hi: u16) -> String {
    if lo == hi {
        format!("{page:02x}:{lo:02x}")
    } else {
        format!("{page:02x}:{lo:02x}-{hi:02x}")
    }
}

/// The full caps of a device, one line per cap (for Log Devices).
pub fn caps_lines(c: &DeviceCaps) -> Vec<String> {
    let mut out = vec![format!(
        "collection {:02x}:{:02x} ({}) input {} output {} feature {} bytes, link nodes {}, report ids {:?}, {} value caps, {} button caps",
        c.usage_page,
        c.usage,
        collection_name(c.usage_page, c.usage),
        c.input_len,
        c.output_len,
        c.feature_len,
        c.link_nodes,
        c.report_ids(),
        c.values.len(),
        c.buttons.len()
    )];
    for v in &c.values {
        let names = if v.is_range {
            format!("{}..{}", axis_name(v.page, v.usage_min), axis_name(v.page, v.usage_max))
        } else {
            axis_name(v.page, v.usage_min)
        };
        let (lo, hi) = effective_range(v);
        out.push(format!(
            "value {} {} id {} link {} bits {}x{} logical {}..{}{} physical {}..{} units {:x}e{} null {} abs {}{}",
            usage_span(v.page, v.usage_min, v.usage_max),
            names,
            v.report_id,
            v.link,
            v.bit_size,
            v.report_count,
            v.logical_min,
            v.logical_max,
            if (lo, hi) != (v.logical_min, v.logical_max) { format!(" (read as {lo}..{hi})") } else { String::new() },
            v.physical_min,
            v.physical_max,
            v.units,
            v.units_exp,
            v.has_null as u8,
            v.absolute as u8,
            if shows_value(v) { "" } else { " (not shown)" }
        ));
    }
    for b in &c.buttons {
        out.push(format!(
            "buttons {} id {} link {} ({} buttons)",
            usage_span(b.page, b.usage_min, b.usage_max),
            b.report_id,
            b.link,
            (b.usage_max.max(b.usage_min) - b.usage_min) as u32 + 1
        ));
    }
    out
}

/// Bytes as hex, space separated.
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

// --- Which backend shows which device ---------------------------------------------------------

/// One entry of the HOTAS page: a winmm slot, a HID device, or a winmm slot nothing can read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Winmm(usize),
    Hid(usize),
    Unreadable(usize),
}

/// Chooses a backend per device. winmm stays when it reads the device; a device winmm lists but
/// maps nothing on is shown through HID instead (all HID collections with its vid:pid); HID game
/// controllers winmm doesn't list at all are added at the end. winmm may list one device twice
/// (the X56 stick: an unmapped slot and a working one): an unmapped entry whose ids another,
/// working winmm entry has is left out, so it never shows next to (or instead of) the working one.
pub fn choose(winmm: &[(u16, u16, bool)], hid: &[(u16, u16)]) -> Vec<Pick> {
    let working: Vec<(u16, u16)> = winmm.iter().filter(|w| w.2).map(|w| (w.0, w.1)).collect();
    // HID collections of a device winmm reads are covered by winmm.
    let mut used: Vec<bool> = hid.iter().map(|h| *h != (0, 0) && working.contains(h)).collect();
    let mut out = Vec::new();
    for (i, &(vid, pid, mapped)) in winmm.iter().enumerate() {
        if mapped {
            out.push(Pick::Winmm(i));
            continue;
        }
        if (vid, pid) != (0, 0) && working.contains(&(vid, pid)) {
            continue;
        }
        let same: Vec<usize> = (0..hid.len()).filter(|&k| hid[k] == (vid, pid) && (vid, pid) != (0, 0)).collect();
        // Nothing with its vid:pid: unreadable, unless an identical device already brought its
        // HID collections in.
        if same.is_empty() {
            out.push(Pick::Unreadable(i));
        }
        for k in same {
            if !used[k] {
                used[k] = true;
                out.push(Pick::Hid(k));
            }
        }
    }
    for (k, u) in used.iter().enumerate() {
        if !u {
            out.push(Pick::Hid(k));
        }
    }
    out
}

// --- Windows ------------------------------------------------------------------------------------

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod imp {
    use super::*;
    use alloc::boxed::Box;
    use core::cell::UnsafeCell;
    use core::ffi::c_void;
    use core::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
    use viper::host::{find_export, find_module, resolve_proc};

    type Handle = *mut c_void;
    const INVALID: Handle = usize::MAX as Handle;

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        event: Handle,
    }

    #[repr(C)]
    struct DevIfData {
        size: u32,
        class: [u8; 16],
        flags: u32,
        reserved: usize,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Attributes {
        size: u32,
        vid: u16,
        pid: u16,
        version: u16,
    }

    const GENERIC_READ: u32 = 0x8000_0000;
    const FILE_SHARE_READ_WRITE: u32 = 0x1 | 0x2;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
    const DIGCF_PRESENT: u32 = 0x2;
    const DIGCF_DEVICEINTERFACE: u32 = 0x10;
    const ERROR_IO_INCOMPLETE: u32 = 996;
    const ERROR_IO_PENDING: u32 = 997;
    const ERROR_NO_MORE_ITEMS: u32 = 259;
    const HIDP_INPUT: u32 = 0;
    /// Reports drained per device per poll (the driver keeps up to 32 by default).
    const MAX_DRAIN: usize = 64;
    /// Polled-mode failures in a row before giving up on a device.
    const MAX_POLL_FAILS: u32 = 3;

    // kernel32
    type LoadLibraryW = unsafe extern "system" fn(*const u16) -> *const u8;
    type CreateFileW = unsafe extern "system" fn(*const u16, u32, u32, *mut c_void, u32, u32, Handle) -> Handle;
    type ReadFile = unsafe extern "system" fn(Handle, *mut u8, u32, *mut u32, *mut Overlapped) -> i32;
    type GetOverlappedResult = unsafe extern "system" fn(Handle, *mut Overlapped, *mut u32, i32) -> i32;
    type CancelIoEx = unsafe extern "system" fn(Handle, *mut Overlapped) -> i32;
    type CloseHandle = unsafe extern "system" fn(Handle) -> i32;
    type CreateEventW = unsafe extern "system" fn(*mut c_void, i32, i32, *const u16) -> Handle;
    type GetLastError = unsafe extern "system" fn() -> u32;
    // setupapi
    type GetClassDevsW = unsafe extern "system" fn(*const [u8; 16], *const u16, Handle, u32) -> Handle;
    type EnumDeviceInterfaces = unsafe extern "system" fn(Handle, *mut c_void, *const [u8; 16], u32, *mut DevIfData) -> i32;
    type GetDeviceInterfaceDetailW = unsafe extern "system" fn(Handle, *mut DevIfData, *mut u8, u32, *mut u32, *mut c_void) -> i32;
    type DestroyDeviceInfoList = unsafe extern "system" fn(Handle) -> i32;
    // hid
    type GetHidGuid = unsafe extern "system" fn(*mut [u8; 16]);
    type GetAttributes = unsafe extern "system" fn(Handle, *mut Attributes) -> u8;
    type GetPreparsedData = unsafe extern "system" fn(Handle, *mut *mut c_void) -> u8;
    type FreePreparsedData = unsafe extern "system" fn(*mut c_void) -> u8;
    type GetString = unsafe extern "system" fn(Handle, *mut u16, u32) -> u8;
    type GetInputReport = unsafe extern "system" fn(Handle, *mut u8, u32) -> u8;
    type GetCaps = unsafe extern "system" fn(*mut c_void, *mut RawCaps) -> u32;
    type GetValueCaps = unsafe extern "system" fn(u32, *mut RawValueCaps, *mut u16, *mut c_void) -> u32;
    type GetButtonCaps = unsafe extern "system" fn(u32, *mut RawButtonCaps, *mut u16, *mut c_void) -> u32;
    type GetUsageValue = unsafe extern "system" fn(u32, u16, u16, u16, *mut u32, *mut c_void, *mut u8, u32) -> u32;
    type GetUsages = unsafe extern "system" fn(u32, u16, u16, *mut u16, *mut u32, *mut c_void, *mut u8, u32) -> u32;
    type MaxUsageListLength = unsafe extern "system" fn(u32, u16, *mut c_void) -> u32;

    struct Api {
        create_file: CreateFileW,
        read_file: ReadFile,
        overlapped_result: GetOverlappedResult,
        cancel_io: CancelIoEx,
        close: CloseHandle,
        create_event: CreateEventW,
        last_error: GetLastError,
        class_devs: GetClassDevsW,
        enum_ifaces: EnumDeviceInterfaces,
        iface_detail: GetDeviceInterfaceDetailW,
        destroy_list: DestroyDeviceInfoList,
        hid_guid: GetHidGuid,
        attributes: GetAttributes,
        preparsed: GetPreparsedData,
        free_preparsed: FreePreparsedData,
        product: GetString,
        maker: GetString,
        input_report: GetInputReport,
        caps: GetCaps,
        value_caps: GetValueCaps,
        button_caps: GetButtonCaps,
        usage_value: GetUsageValue,
        usages: GetUsages,
        max_usages: MaxUsageListLength,
    }

    // 0 = not tried, 1 = ready, 2 = unavailable.
    static API_STATE: AtomicU8 = AtomicU8::new(0);
    static API: AtomicUsize = AtomicUsize::new(0);

    unsafe fn kernel(name: &str) -> Option<*const c_void> {
        resolve_proc("kernelbase.dll", name).or_else(|| resolve_proc("kernel32.dll", name))
    }

    unsafe fn module(name: &str) -> Option<*const u8> {
        if let Some(b) = find_module(name) {
            return Some(b);
        }
        let load: LoadLibraryW = core::mem::transmute::<*const c_void, LoadLibraryW>(kernel("LoadLibraryW")?);
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let b = load(wide.as_ptr());
        (!b.is_null()).then_some(b)
    }

    #[allow(clippy::missing_transmute_annotations)] // each target type is the Api field it fills
    unsafe fn load_api() -> Option<Api> {
        let hid = module("hid.dll")?;
        let setup = module("setupapi.dll")?;
        macro_rules! k {
            ($n:literal) => {
                core::mem::transmute::<*const c_void, _>(kernel($n)?)
            };
        }
        macro_rules! h {
            ($n:literal) => {
                core::mem::transmute::<*const c_void, _>(find_export(hid, $n)?)
            };
        }
        macro_rules! s {
            ($n:literal) => {
                core::mem::transmute::<*const c_void, _>(find_export(setup, $n)?)
            };
        }
        Some(Api {
            create_file: k!("CreateFileW"),
            read_file: k!("ReadFile"),
            overlapped_result: k!("GetOverlappedResult"),
            cancel_io: k!("CancelIoEx"),
            close: k!("CloseHandle"),
            create_event: k!("CreateEventW"),
            last_error: k!("GetLastError"),
            class_devs: s!("SetupDiGetClassDevsW"),
            enum_ifaces: s!("SetupDiEnumDeviceInterfaces"),
            iface_detail: s!("SetupDiGetDeviceInterfaceDetailW"),
            destroy_list: s!("SetupDiDestroyDeviceInfoList"),
            hid_guid: h!("HidD_GetHidGuid"),
            attributes: h!("HidD_GetAttributes"),
            preparsed: h!("HidD_GetPreparsedData"),
            free_preparsed: h!("HidD_FreePreparsedData"),
            product: h!("HidD_GetProductString"),
            maker: h!("HidD_GetManufacturerString"),
            input_report: h!("HidD_GetInputReport"),
            caps: h!("HidP_GetCaps"),
            value_caps: h!("HidP_GetValueCaps"),
            button_caps: h!("HidP_GetButtonCaps"),
            usage_value: h!("HidP_GetUsageValue"),
            usages: h!("HidP_GetUsages"),
            max_usages: h!("HidP_MaxUsageListLength"),
        })
    }

    fn api() -> Option<&'static Api> {
        // Loaded on VIper's home thread ([`available`] before the HOTAS flight reader starts); the
        // reader thread only ever finds it loaded.
        if API_STATE.load(Ordering::Acquire) == 0 {
            match unsafe { load_api() } {
                Some(a) => {
                    API.store(Box::into_raw(Box::new(a)) as usize, Ordering::Relaxed);
                    API_STATE.store(1, Ordering::Release);
                }
                None => {
                    viper::log!("aircraft-tools: HID API (hid.dll/setupapi.dll) not available");
                    API_STATE.store(2, Ordering::Release);
                }
            }
        }
        if API_STATE.load(Ordering::Acquire) != 1 {
            return None;
        }
        // SAFETY: set once above and never freed (a few hundred bytes for the process lifetime).
        Some(unsafe { &*(API.load(Ordering::Relaxed) as *const Api) })
    }

    pub fn available() -> bool {
        api().is_some()
    }

    /// The pending overlapped read. Boxed so the kernel's pointers into it stay valid while the
    /// read is in flight.
    struct Pending {
        ov: Overlapped,
        buf: Vec<u8>,
        in_flight: bool,
    }

    struct Open {
        /// Shared-read, overlapped (or the zero-access probe handle when CapsOnly).
        handle: Handle,
        event: Handle,
        /// Shared-read, synchronous: only for the HidD_GetInputReport fallback, opened on demand.
        sync: Handle,
        path: Vec<u16>,
        preparsed: *mut c_void,
        pending: Box<Pending>,
        poll_fails: u32,
        /// Whether the current values were asked for once after opening (see [`seed`]).
        seeded: bool,
        dev: Device,
    }

    struct HidParser<'a> {
        api: &'a Api,
        preparsed: *mut c_void,
    }

    impl Parser for HidParser<'_> {
        fn usage_value(&self, page: u16, link: u16, usage: u16, report: &[u8]) -> Result<u32, u32> {
            let mut v = 0u32;
            // SAFETY: HidP_GetUsageValue only reads the report (the pointer is non-const in its
            // signature only); `preparsed` is this device's.
            let st = unsafe {
                (self.api.usage_value)(HIDP_INPUT, page, link, usage, &mut v, self.preparsed, report.as_ptr() as *mut u8, report.len() as u32)
            };
            if st == HIDP_STATUS_SUCCESS {
                Ok(v)
            } else {
                Err(st)
            }
        }
        fn usages(&self, page: u16, report: &[u8]) -> Result<Vec<u16>, u32> {
            // SAFETY: as above.
            let max = unsafe { (self.api.max_usages)(HIDP_INPUT, page, self.preparsed) }.max(1);
            let mut list = vec![0u16; max as usize];
            let mut n = max;
            let st = unsafe {
                (self.api.usages)(HIDP_INPUT, page, 0, list.as_mut_ptr(), &mut n, self.preparsed, report.as_ptr() as *mut u8, report.len() as u32)
            };
            if st == HIDP_STATUS_SUCCESS {
                list.truncate(n as usize);
                Ok(list)
            } else {
                Err(st)
            }
        }
    }

    /// Single-threaded cell for the open devices: only VIper's home thread touches it (menu tick,
    /// menu events, unload); the flag catches re-entry instead of aliasing.
    struct HomeCell<T> {
        busy: AtomicBool,
        v: UnsafeCell<T>,
    }
    // SAFETY: see above; every access goes through `use_cell`, which refuses re-entry.
    unsafe impl<T> Sync for HomeCell<T> {}
    static OPEN: HomeCell<Option<Vec<Open>>> = HomeCell { busy: AtomicBool::new(false), v: UnsafeCell::new(None) };
    /// Every interface the last scan saw (for Log Devices and the HOTAS page).
    static SCAN: HomeCell<Vec<Iface>> = HomeCell { busy: AtomicBool::new(false), v: UnsafeCell::new(Vec::new()) };

    fn use_cell<T, R>(cell: &HomeCell<T>, f: impl FnOnce(&mut T) -> R) -> Option<R> {
        if cell.busy.swap(true, Ordering::Acquire) {
            return None;
        }
        // SAFETY: exclusive while `busy` is set.
        let r = f(unsafe { &mut *cell.v.get() });
        cell.busy.store(false, Ordering::Release);
        Some(r)
    }

    fn with<R>(f: impl FnOnce(&mut Option<Vec<Open>>) -> R) -> Option<R> {
        use_cell(&OPEN, f)
    }

    /// Every HID interface the last scan saw and what became of it.
    pub fn scan() -> Vec<Iface> {
        use_cell(&SCAN, |v| v.clone()).unwrap_or_default()
    }

    fn wide(w: &[u16]) -> String {
        let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
        String::from_utf16_lossy(&w[..end])
    }

    /// The device paths of every present HID interface.
    unsafe fn paths(a: &Api) -> Vec<Vec<u16>> {
        let mut guid = [0u8; 16];
        (a.hid_guid)(&mut guid);
        let set = (a.class_devs)(&guid, core::ptr::null(), core::ptr::null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
        if set == INVALID || set.is_null() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for i in 0..256u32 {
            let mut ifd = DevIfData { size: core::mem::size_of::<DevIfData>() as u32, class: [0; 16], flags: 0, reserved: 0 };
            if (a.enum_ifaces)(set, core::ptr::null_mut(), &guid, i, &mut ifd) == 0 {
                if (a.last_error)() != ERROR_NO_MORE_ITEMS {
                    viper::log!("aircraft-tools: HID enumeration stopped at {i}");
                }
                break;
            }
            let mut need = 0u32;
            (a.iface_detail)(set, &mut ifd, core::ptr::null_mut(), 0, &mut need, core::ptr::null_mut());
            if !(8..=4096).contains(&need) {
                continue;
            }
            // SP_DEVICE_INTERFACE_DETAIL_DATA_W: cbSize (8 on x64) then the path. u64 storage
            // keeps it aligned.
            let mut buf = vec![0u64; (need as usize).div_ceil(8)];
            let p = buf.as_mut_ptr() as *mut u8;
            *(p as *mut u32) = 8;
            if (a.iface_detail)(set, &mut ifd, p, need, core::ptr::null_mut(), core::ptr::null_mut()) == 0 {
                continue;
            }
            let chars = (need as usize - 4) / 2;
            let s = core::slice::from_raw_parts(p.add(4) as *const u16, chars);
            let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
            let mut path: Vec<u16> = s[..end].to_vec();
            path.push(0);
            out.push(path);
        }
        (a.destroy_list)(set);
        out
    }

    unsafe fn caps_of(a: &Api, pp: *mut c_void) -> Option<DeviceCaps> {
        let mut c = RawCaps::default();
        if (a.caps)(pp, &mut c) != HIDP_STATUS_SUCCESS {
            return None;
        }
        let mut values = vec![RawValueCaps::default(); c.input_value_caps as usize];
        let mut n = c.input_value_caps;
        if n > 0 && (a.value_caps)(HIDP_INPUT, values.as_mut_ptr(), &mut n, pp) == HIDP_STATUS_SUCCESS {
            values.truncate(n as usize);
        } else {
            values.clear();
        }
        let mut buttons = vec![RawButtonCaps::default(); c.input_button_caps as usize];
        let mut n = c.input_button_caps;
        if n > 0 && (a.button_caps)(HIDP_INPUT, buttons.as_mut_ptr(), &mut n, pp) == HIDP_STATUS_SUCCESS {
            buttons.truncate(n as usize);
        } else {
            buttons.clear();
        }
        Some(DeviceCaps::from_raw(&c, &values, &buttons))
    }

    /// Opens one HID interface if it is a joystick ([`accept`]). The caps are read through a
    /// handle with no access at all (any HID device allows that), so keyboards, mice and vendor
    /// devices are never opened for reading; a joystick is then opened again for shared read.
    /// `info` records what happened, for the log.
    unsafe fn open_one(a: &Api, path: &[u16], info: &mut Iface) -> Option<Open> {
        let null = core::ptr::null_mut();
        let text = wide(path);
        (info.vid, info.pid) = vid_pid_from_path(&text);
        info.tag = path_tag(&text);
        let probe = (a.create_file)(path.as_ptr(), 0, FILE_SHARE_READ_WRITE, null, OPEN_EXISTING, 0, null);
        if probe == INVALID {
            info.verdict = format!("probe open failed (error {})", (a.last_error)());
            return None;
        }
        let mut at = Attributes { size: core::mem::size_of::<Attributes>() as u32, ..Default::default() };
        if (a.attributes)(probe, &mut at) != 0 {
            (info.vid, info.pid) = (at.vid, at.pid);
        }
        let mut pp: *mut c_void = null;
        if (a.preparsed)(probe, &mut pp) == 0 || pp.is_null() {
            info.verdict = format!("no preparsed data (error {})", (a.last_error)());
            (a.close)(probe);
            return None;
        }
        let Some(caps) = caps_of(a, pp) else {
            info.verdict = String::from("HidP_GetCaps failed");
            (a.free_preparsed)(pp);
            (a.close)(probe);
            return None;
        };
        info.caps = Some(caps.clone());
        match accept(&caps) {
            Ok(why) => info.verdict = String::from(why),
            Err(why) => {
                info.verdict = why;
                (a.free_preparsed)(pp);
                (a.close)(probe);
                return None;
            }
        }
        info.accepted = true;
        let mut name = [0u16; 128];
        let mut maker = [0u16; 128];
        if (a.product)(probe, name.as_mut_ptr(), 256) == 0 {
            name[0] = 0;
        }
        if (a.maker)(probe, maker.as_mut_ptr(), 256) == 0 {
            maker[0] = 0;
        }
        // The preparsed data is the device's, not the handle's: it outlives the probe handle.
        let h = (a.create_file)(path.as_ptr(), GENERIC_READ, FILE_SHARE_READ_WRITE, null, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, null);
        let (handle, event, mode, note) = if h == INVALID {
            let e = (a.last_error)();
            info.verdict = format!("{}; read open failed (error {e}): caps only", info.verdict);
            (probe, null, ReadMode::CapsOnly, format!("no read access (error {e})"))
        } else {
            (a.close)(probe);
            let event = (a.create_event)(null, 1, 0, core::ptr::null());
            if event.is_null() {
                (h, null, ReadMode::CapsOnly, String::from("no event for overlapped reads"))
            } else {
                (h, event, ReadMode::Reports, String::new())
            }
        };
        let len = (caps.input_len as usize).max(1);
        Some(Open {
            handle,
            event,
            sync: INVALID,
            path: path.to_vec(),
            preparsed: pp,
            pending: Box::new(Pending {
                ov: Overlapped { internal: 0, internal_high: 0, offset: 0, offset_high: 0, event },
                buf: vec![0u8; len],
                in_flight: false,
            }),
            poll_fails: 0,
            seeded: false,
            dev: Device {
                name: wide(&name),
                maker: wide(&maker),
                vid: at.vid,
                pid: at.pid,
                version: at.version,
                state: State::new(&caps),
                caps,
                mode,
                note,
                last_report: Vec::new(),
            },
        })
    }

    unsafe fn close_one(a: &Api, o: &mut Open) {
        if o.pending.in_flight {
            // Cancel and wait for the cancellation, so the kernel never writes into freed memory.
            (a.cancel_io)(o.handle, &mut o.pending.ov);
            let mut n = 0u32;
            (a.overlapped_result)(o.handle, &mut o.pending.ov, &mut n, 1);
            o.pending.in_flight = false;
        }
        if !o.preparsed.is_null() {
            (a.free_preparsed)(o.preparsed);
            o.preparsed = core::ptr::null_mut();
        }
        if !o.event.is_null() {
            (a.close)(o.event);
            o.event = core::ptr::null_mut();
        }
        if o.handle != INVALID {
            (a.close)(o.handle);
            o.handle = INVALID;
        }
        if o.sync != INVALID {
            (a.close)(o.sync);
            o.sync = INVALID;
        }
    }

    fn take_report(a: &Api, o: &mut Open, len: usize) {
        let report: Vec<u8> = o.pending.buf[..len.min(o.pending.buf.len())].to_vec();
        let parser = HidParser { api: a, preparsed: o.preparsed };
        decode(&mut o.dev.state, &parser, &report);
        o.dev.last_report = report.iter().copied().take(64).collect();
    }

    /// Drains the queued input reports (keeping the newest values) and leaves one read pending.
    unsafe fn poll_reports(a: &Api, o: &mut Open) {
        for _ in 0..MAX_DRAIN {
            let mut n = 0u32;
            if o.pending.in_flight {
                if (a.overlapped_result)(o.handle, &mut o.pending.ov, &mut n, 0) == 0 {
                    let e = (a.last_error)();
                    if e == ERROR_IO_INCOMPLETE {
                        return;
                    }
                    o.pending.in_flight = false;
                    fail(o, e);
                    return;
                }
                o.pending.in_flight = false;
                take_report(a, o, n as usize);
            }
            let p = &mut *o.pending;
            p.ov.internal = 0;
            p.ov.internal_high = 0;
            p.ov.offset = 0;
            p.ov.offset_high = 0;
            let len = p.buf.len() as u32;
            let buf = p.buf.as_mut_ptr();
            if (a.read_file)(o.handle, buf, len, core::ptr::null_mut(), &mut p.ov) != 0 {
                // Completed at once: the result is read back through GetOverlappedResult above.
                p.in_flight = true;
                continue;
            }
            let e = (a.last_error)();
            if e == ERROR_IO_PENDING {
                p.in_flight = true;
                return;
            }
            fail(o, e);
            return;
        }
    }

    fn fail(o: &mut Open, e: u32) {
        // 995 ERROR_OPERATION_ABORTED: overlapped read cancelled (e.g., if a thread that issued
        // a read exited). Stay in Reports mode so the reader thread re-arms cleanly next poll.
        if e == 995 {
            o.dev.note = String::from("overlapped read cancelled (995), retrying");
            return;
        }
        // 1167 ERROR_DEVICE_NOT_CONNECTED, 2 ERROR_FILE_NOT_FOUND (gone), 1 ERROR_INVALID_FUNCTION.
        if e == 1167 || e == 2 {
            o.dev.mode = ReadMode::Gone;
            o.dev.note = String::from("unplugged");
            viper::log!(
                "aircraft-tools: HID {:04x}:{:04x} ({}) disconnected (error {e})",
                o.dev.vid,
                o.dev.pid,
                o.dev.label()
            );
        } else {
            o.dev.mode = ReadMode::Polled;
            o.dev.note = format!("ReadFile error {e}, polling with HidD_GetInputReport");
            viper::log!(
                "aircraft-tools: HID {:04x}:{:04x} ({}) ReadFile error {e}, falling back to HidD_GetInputReport",
                o.dev.vid,
                o.dev.pid,
                o.dev.label()
            );
        }
    }

    /// Fallback: asks for each input report by id (`HidD_GetInputReport`, a GET_REPORT request;
    /// nothing is written to the device). It is synchronous, so it runs on its own non-overlapped
    /// handle and is given up after a few failures in a row.
    unsafe fn poll_get_report(a: &Api, o: &mut Open) {
        if o.sync == INVALID {
            let null = core::ptr::null_mut();
            o.sync = (a.create_file)(o.path.as_ptr(), GENERIC_READ, FILE_SHARE_READ_WRITE, null, OPEN_EXISTING, 0, null);
            if o.sync == INVALID {
                o.dev.mode = ReadMode::CapsOnly;
                o.dev.note = format!("{}; reopening for HidD_GetInputReport failed (error {})", o.dev.note, (a.last_error)());
                return;
            }
        }
        let mut ok = false;
        for id in o.dev.caps.report_ids() {
            let p = &mut *o.pending;
            p.buf.iter_mut().for_each(|b| *b = 0);
            p.buf[0] = id;
            if (a.input_report)(o.sync, p.buf.as_mut_ptr(), p.buf.len() as u32) != 0 {
                ok = true;
                let len = p.buf.len();
                take_report(a, o, len);
            }
        }
        if ok {
            o.poll_fails = 0;
        } else {
            o.poll_fails += 1;
            if o.poll_fails >= MAX_POLL_FAILS {
                o.dev.mode = ReadMode::CapsOnly;
                let err = (a.last_error)();
                o.dev.note = format!("no input: ReadFile and HidD_GetInputReport both failed (error {err})");
                viper::log!(
                    "aircraft-tools: HID {:04x}:{:04x} ({}) stopped reading: {}",
                    o.dev.vid,
                    o.dev.pid,
                    o.dev.label(),
                    o.dev.note
                );
            }
        }
    }

    /// Right after opening: asks the device once for its current input report(s)
    /// (`HidD_GetInputReport`, a GET_REPORT request; nothing is written). Sticks and throttles
    /// such as the X56 send a report only when a control moves, so without this a device at rest
    /// shows no values until it is touched. A device that refuses is simply read as it sends.
    unsafe fn seed(a: &Api, o: &mut Open) {
        o.seeded = true;
        if o.sync == INVALID {
            let null = core::ptr::null_mut();
            o.sync = (a.create_file)(o.path.as_ptr(), GENERIC_READ, FILE_SHARE_READ_WRITE, null, OPEN_EXISTING, 0, null);
            if o.sync == INVALID {
                o.dev.note = format!("current values not asked (error {}): move a control", (a.last_error)());
                return;
            }
        }
        let mut ok = 0;
        let mut err = 0;
        let mut buf = vec![0u8; o.pending.buf.len()];
        for id in o.dev.caps.report_ids() {
            buf.iter_mut().for_each(|b| *b = 0);
            buf[0] = id;
            if (a.input_report)(o.sync, buf.as_mut_ptr(), buf.len() as u32) != 0 {
                ok += 1;
                let parser = HidParser { api: a, preparsed: o.preparsed };
                decode(&mut o.dev.state, &parser, &buf);
                o.dev.last_report = buf.iter().copied().take(64).collect();
            } else {
                err = (a.last_error)();
            }
        }
        o.dev.note = if ok > 0 {
            String::from("current values asked once: ok")
        } else {
            format!("current values not given (error {err}): values show once a control moves")
        };
    }

    /// Opens every HID game controller (closing what was open first).
    pub fn open() -> usize {
        let Some(a) = api() else { return 0 };
        with(|slot| {
            if let Some(list) = slot.as_mut() {
                for o in list.iter_mut() {
                    unsafe { close_one(a, o) };
                }
            }
            let mut seen = Vec::new();
            let mut list = Vec::new();
            for p in unsafe { paths(a) } {
                let mut info = Iface::default();
                if let Some(o) = unsafe { open_one(a, &p, &mut info) } {
                    list.push(o);
                }
                seen.push(info);
            }
            use_cell(&SCAN, |v| *v = seen);
            let n = list.len();
            *slot = Some(list);
            n
        })
        .unwrap_or(0)
    }

    /// Opens every HID game controller if none are open yet (no-op if already open, so calling
    /// from the menu or timer never closes and reopens devices the reader thread is polling).
    pub fn ensure_open() {
        let Some(a) = api() else { return };
        with(|slot| {
            if slot.is_some() {
                return;
            }
            let mut seen = Vec::new();
            let mut list = Vec::new();
            for p in unsafe { paths(a) } {
                let mut info = Iface::default();
                if let Some(o) = unsafe { open_one(a, &p, &mut info) } {
                    list.push(o);
                }
                seen.push(info);
            }
            use_cell(&SCAN, |v| *v = seen);
            *slot = Some(list);
        });
    }

    /// Whether the devices are open (reads keep their reports and the travel seen so far).
    pub fn is_open() -> bool {
        with(|slot| slot.is_some()).unwrap_or(false)
    }

    /// Reads what the open devices sent since the last call and returns their state. Opens them
    /// first if nothing is open.
    pub fn poll() -> Vec<Device> {
        let Some(a) = api() else { return Vec::new() };
        ensure_open();
        with(|slot| {
            let Some(list) = slot.as_mut() else { return Vec::new() };
            for o in list.iter_mut() {
                unsafe {
                    match o.dev.mode {
                        ReadMode::Reports => {
                            if !o.seeded {
                                seed(a, o);
                            }
                            poll_reports(a, o)
                        }
                        ReadMode::Polled => poll_get_report(a, o),
                        ReadMode::CapsOnly | ReadMode::Gone => {}
                    }
                }
            }
            list.iter().map(|o| o.dev.clone()).collect()
        })
        .unwrap_or_default()
    }

    /// The last state of the open devices, without reading (for the menu's live rows).
    #[allow(dead_code)]
    pub fn snapshot() -> Vec<Device> {
        for _ in 0..64 {
            if let Some(v) = with(|slot| slot.as_ref().map(|l| l.iter().map(|o| o.dev.clone()).collect()).unwrap_or_default()) {
                return v;
            }
            core::hint::spin_loop();
        }
        Vec::new()
    }

    /// While set, [`close`] keeps the devices open: HOTAS flight reads them all the time, and the
    /// X-56 tells its values only when a control moves, so a closed and reopened device would
    /// read nothing until then.
    static KEEP_OPEN: AtomicBool = AtomicBool::new(false);

    pub fn set_keep_open(on: bool) {
        KEEP_OPEN.store(on, Ordering::Release);
    }

    /// Closes every handle (HOTAS page closed, menu closed), unless HOTAS flight keeps them open.
    pub fn close() {
        if KEEP_OPEN.load(Ordering::Acquire) {
            return;
        }
        force_close();
    }

    /// Closes every handle (mod unloading).
    pub fn force_close() {
        if API_STATE.load(Ordering::Acquire) != 1 {
            return;
        }
        let Some(a) = api() else { return };
        with(|slot| {
            if let Some(mut list) = slot.take() {
                for o in list.iter_mut() {
                    unsafe { close_one(a, o) };
                }
            }
        });
    }
}

#[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
mod imp {
    use super::*;
    pub fn available() -> bool {
        false
    }
    pub fn open() -> usize {
        0
    }
    pub fn ensure_open() {}
    pub fn is_open() -> bool {
        false
    }
    pub fn poll() -> Vec<Device> {
        Vec::new()
    }
    pub fn snapshot() -> Vec<Device> {
        Vec::new()
    }
    pub fn scan() -> Vec<Iface> {
        Vec::new()
    }
    pub fn close() {}
    pub fn force_close() {}
    pub fn set_keep_open(_: bool) {}
}

#[allow(unused_imports)]
pub use imp::{available, close, ensure_open, force_close, is_open, open, poll, scan, set_keep_open, snapshot};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn travel_shows_how_far_each_axis_moved() {
        let mut a = Axis { min: 0, max: 65535, ..Default::default() };
        assert_eq!(travel_line(core::slice::from_ref(&a)), "none");
        a.travel = Some((120, 64000));
        let line = travel_line(core::slice::from_ref(&a));
        assert!(line.ends_with(" 120..64000"), "{line}");
    }

    /// A synthetic report layout standing in for hid.dll: fields at bit offsets of the report
    /// (byte 0 is the report id, as Windows hands reports over).
    struct Layout {
        values: Vec<(u8, u16, u16, usize, usize)>, // report id, page, usage, bit offset, bits
        buttons: Vec<(u8, u16, u16, usize, usize)>, // report id, page, first usage, bit offset, count
    }

    fn bits(report: &[u8], off: usize, n: usize) -> u32 {
        (0..n).fold(0u32, |v, i| {
            let b = off + i;
            v | ((((report[b / 8] >> (b % 8)) & 1) as u32) << i)
        })
    }

    fn put(report: &mut [u8], off: usize, n: usize, v: u32) {
        for i in 0..n {
            let b = off + i;
            if v >> i & 1 != 0 {
                report[b / 8] |= 1 << (b % 8);
            } else {
                report[b / 8] &= !(1 << (b % 8));
            }
        }
    }

    impl Parser for Layout {
        fn usage_value(&self, page: u16, _link: u16, usage: u16, report: &[u8]) -> Result<u32, u32> {
            let mut wrong_id = false;
            for &(id, p, u, off, n) in &self.values {
                if (p, u) == (page, usage) {
                    if id != report[0] {
                        wrong_id = true;
                        continue;
                    }
                    return Ok(bits(report, off, n));
                }
            }
            Err(if wrong_id { HIDP_STATUS_INCOMPATIBLE_REPORT_ID } else { HIDP_STATUS_USAGE_NOT_FOUND })
        }
        fn usages(&self, page: u16, report: &[u8]) -> Result<Vec<u16>, u32> {
            let mut out = Vec::new();
            let mut any = false;
            for &(id, p, first, off, count) in &self.buttons {
                if p != page || id != report[0] {
                    continue;
                }
                any = true;
                for k in 0..count {
                    if bits(report, off + k, 1) == 1 {
                        out.push(first + k as u16);
                    }
                }
            }
            if any {
                Ok(out)
            } else {
                Err(HIDP_STATUS_INCOMPATIBLE_REPORT_ID)
            }
        }
    }

    fn vcap(id: u8, page: u16, usage: u16, bits: u16, lo: i32, hi: i32) -> ValueCap {
        ValueCap { page, report_id: id, usage_min: usage, usage_max: usage, bit_size: bits, report_count: 1, logical_min: lo, logical_max: hi, absolute: true, ..Default::default() }
    }

    fn bcap(id: u8, lo: u16, hi: u16) -> ButtonCap {
        ButtonCap { page: PAGE_BUTTON, report_id: id, is_range: true, usage_min: lo, usage_max: hi, ..Default::default() }
    }

    #[test]
    fn raw_struct_layouts_match_hidpi_h() {
        assert_eq!(core::mem::size_of::<RawCaps>(), 64);
        assert_eq!(core::mem::size_of::<RawValueCaps>(), 72);
        assert_eq!(core::mem::size_of::<RawButtonCaps>(), 72);
        // A HIDP_VALUE_CAPS for X (16 bits, 0..65535, report 1) as hid.dll lays it out in bytes.
        let mut b = [0u8; 72];
        b[0..2].copy_from_slice(&1u16.to_le_bytes()); // UsagePage
        b[2] = 1; // ReportID
        b[6..8].copy_from_slice(&3u16.to_le_bytes()); // LinkCollection
        b[12] = 0; // IsRange
        b[15] = 1; // IsAbsolute
        b[16] = 0; // HasNull
        b[18..20].copy_from_slice(&16u16.to_le_bytes()); // BitSize
        b[20..22].copy_from_slice(&1u16.to_le_bytes()); // ReportCount
        b[40..44].copy_from_slice(&0i32.to_le_bytes()); // LogicalMin
        b[44..48].copy_from_slice(&(-1i32).to_le_bytes()); // LogicalMax (the 0..-1 quirk)
        b[56..58].copy_from_slice(&0x30u16.to_le_bytes()); // NotRange.Usage
        // SAFETY: plain data of the same size.
        let raw: RawValueCaps = unsafe { core::ptr::read_unaligned(b.as_ptr() as *const RawValueCaps) };
        let v = ValueCap::from(&raw);
        assert_eq!((v.page, v.report_id, v.link, v.usage_min, v.usage_max, v.bit_size), (1, 1, 3, 0x30, 0x30, 16));
        assert!(v.absolute && !v.is_range && !v.has_null);
        assert_eq!(effective_range(&v), (0, 65535));
        // HIDP_BUTTON_CAPS: buttons 1..17 on page 9, report 2.
        let mut b = [0u8; 72];
        b[0..2].copy_from_slice(&9u16.to_le_bytes());
        b[2] = 2;
        b[12] = 1; // IsRange
        b[56..58].copy_from_slice(&1u16.to_le_bytes()); // Range.UsageMin
        b[58..60].copy_from_slice(&17u16.to_le_bytes()); // Range.UsageMax
        let raw: RawButtonCaps = unsafe { core::ptr::read_unaligned(b.as_ptr() as *const RawButtonCaps) };
        assert_eq!(ButtonCap::from(&raw), ButtonCap { page: 9, report_id: 2, link: 0, is_range: true, usage_min: 1, usage_max: 17 });
        // HIDP_CAPS: usage, page, input length and the input cap counts.
        let mut b = [0u8; 64];
        b[0..2].copy_from_slice(&4u16.to_le_bytes());
        b[2..4].copy_from_slice(&1u16.to_le_bytes());
        b[4..6].copy_from_slice(&15u16.to_le_bytes());
        b[46..48].copy_from_slice(&2u16.to_le_bytes()); // NumberInputButtonCaps
        b[48..50].copy_from_slice(&6u16.to_le_bytes()); // NumberInputValueCaps
        let raw: RawCaps = unsafe { core::ptr::read_unaligned(b.as_ptr() as *const RawCaps) };
        assert_eq!((raw.usage, raw.usage_page, raw.input_len, raw.input_button_caps, raw.input_value_caps), (4, 1, 15, 2, 6));
    }

    #[test]
    fn only_game_controllers_are_opened() {
        assert!(is_game_controller(1, 4));
        assert!(is_game_controller(1, 5));
        assert!(is_game_controller(1, 8));
        assert!(!is_game_controller(1, 2)); // mouse
        assert!(!is_game_controller(1, 6)); // keyboard
        assert!(!is_game_controller(0xFF00, 4)); // vendor
        assert!(!is_game_controller(0x0C, 1)); // consumer control
    }

    #[test]
    fn axis_names() {
        let n: Vec<String> = (0x30..=0x39).map(|u| axis_name(1, u)).collect();
        assert_eq!(n, ["X", "Y", "Z", "Rx", "Ry", "Rz", "Slider", "Dial", "Wheel", "Hat"]);
        assert_eq!(axis_name(2, 0xBA), "Rudder");
        assert_eq!(axis_name(2, 0xBB), "Throttle");
        assert_eq!(axis_name(0xFF00, 0x21), "ff00:21");
    }

    #[test]
    fn ranges_signs_and_scaling() {
        // Unsigned 16-bit given as 0..-1.
        let x = vcap(0, 1, 0x30, 16, 0, -1);
        assert_eq!(effective_range(&x), (0, 65535));
        assert_eq!(raw_to_value(65535, &x), 65535);
        assert_eq!(norm(0, 0, 65535), -1000);
        assert_eq!(norm(65535, 0, 65535), 1000);
        assert_eq!(norm(32768, 0, 65535), 0);
        // Signed 8-bit, -127..127.
        let s = vcap(0, 1, 0x31, 8, -127, 127);
        assert_eq!(raw_to_value(0x81, &s), -127);
        assert_eq!(raw_to_value(0xFF, &s), -1);
        assert_eq!(raw_to_value(0x7F, &s), 127);
        // Signed 12-bit, -2048..2047.
        let t = vcap(0, 1, 0x35, 12, -2048, 2047);
        assert_eq!(raw_to_value(0x800, &t), -2048);
        assert_eq!(norm(-2048, -2048, 2047), -1000);
        // Out of range clamps; a bad range reads 0.
        assert_eq!(norm(70000, 0, 65535), 1000);
        assert_eq!(norm(5, 10, 10), 0);
        let a = Axis { min: 0, max: 1023, value: 1023, ..Default::default() };
        assert_eq!(a.percent(), 100);
        let a = Axis { min: 0, max: 1023, value: 0, ..Default::default() };
        assert_eq!(a.percent(), -100);
    }

    #[test]
    fn hats() {
        // 8 directions 0..7, null 8 or 15.
        assert_eq!(hat_degrees(0, 0, 7), Some(0));
        assert_eq!(hat_degrees(1, 0, 7), Some(45));
        assert_eq!(hat_degrees(6, 0, 7), Some(270));
        assert_eq!(hat_degrees(8, 0, 7), None);
        assert_eq!(hat_degrees(15, 0, 7), None);
        // 1-based 8 directions (null 0), and 4 directions.
        assert_eq!(hat_degrees(0, 1, 8), None);
        assert_eq!(hat_degrees(3, 1, 8), Some(90));
        assert_eq!(hat_degrees(3, 0, 3), Some(270));
    }

    /// A stick shaped like a HOTAS stick: X/Y 16-bit, Rz 12-bit, one 4-bit hat (null 15), 17
    /// buttons, a vendor value (logged only); no report ids.
    fn stick() -> (DeviceCaps, Layout) {
        let mut hat = vcap(0, 1, USAGE_HAT, 4, 0, 7);
        hat.has_null = true;
        let caps = DeviceCaps {
            usage_page: 1,
            usage: 4,
            input_len: 10,
            values: vec![
                vcap(0, 1, 0x30, 16, 0, -1),
                vcap(0, 1, 0x31, 16, 0, -1),
                vcap(0, 1, 0x35, 12, 0, 4095),
                hat,
                vcap(0, 0xFF00, 0x01, 4, 0, 15),
            ],
            buttons: vec![bcap(0, 1, 17)],
            ..Default::default()
        };
        let layout = Layout {
            values: vec![(0, 1, 0x30, 8, 16), (0, 1, 0x31, 24, 16), (0, 1, 0x35, 40, 12), (0, 1, USAGE_HAT, 52, 4), (0, 0xFF00, 1, 56, 4)],
            buttons: vec![(0, 9, 1, 60, 17)],
        };
        (caps, layout)
    }

    #[test]
    fn stick_report_decodes() {
        let (caps, layout) = stick();
        let mut s = State::new(&caps);
        assert_eq!(s.axes.iter().map(|a| a.name()).collect::<Vec<_>>(), ["X", "Y", "Rz"]);
        assert_eq!(s.hats.len(), 1);
        assert_eq!(s.button_count(), 17);
        let mut r = vec![0u8; 10];
        put(&mut r, 8, 16, 65535); // X full right
        put(&mut r, 24, 16, 32768); // Y centre
        put(&mut r, 40, 12, 0); // Rz full left
        put(&mut r, 52, 4, 2); // hat right
        put(&mut r, 60, 1, 1); // button 1 (trigger)
        put(&mut r, 60 + 16, 1, 1); // button 17
        decode(&mut s, &layout, &r);
        assert_eq!(axes_line(&s.axes), "X+100 Y+0 Rz-100");
        assert_eq!(hats_line(&s.hats), "90");
        assert_eq!(s.pressed(), [1, 17]);
        assert_eq!(s.last_error, None);
        // Next report: hat released (null), buttons up.
        let mut r2 = vec![0u8; 10];
        put(&mut r2, 52, 4, 15);
        put(&mut r2, 24, 16, 0);
        decode(&mut s, &layout, &r2);
        assert_eq!(hats_line(&s.hats), "centred");
        assert!(s.pressed().is_empty());
        assert_eq!(s.axes[1].percent(), -100);
        assert_eq!(s.reports, 2);
        let d = Device { state: s, mode: ReadMode::Reports, ..Default::default() };
        assert_eq!(d.axis(1, 0x31), Some(-1000));
        assert_eq!(d.axis(1, 0x36), None);
        assert!(d.live());
    }

    /// A throttle shaped like a HOTAS throttle, with two input reports: report 1 carries the
    /// axes (one ranged cap X..Rz plus Slider and Dial), report 2 carries 36 buttons in two caps.
    fn throttle() -> (DeviceCaps, Layout) {
        let ranged = ValueCap { page: 1, report_id: 1, is_range: true, usage_min: 0x30, usage_max: 0x35, bit_size: 10, report_count: 6, logical_min: 0, logical_max: 1023, ..Default::default() };
        let caps = DeviceCaps {
            usage_page: 1,
            usage: 4,
            input_len: 11,
            values: vec![ranged, vcap(1, 1, 0x36, 8, 0, 255), vcap(1, 1, 0x37, 8, 0, 255)],
            buttons: vec![bcap(2, 1, 32), bcap(2, 33, 36)],
            ..Default::default()
        };
        let mut values: Vec<(u8, u16, u16, usize, usize)> = (0..6).map(|k| (1, 1, 0x30 + k as u16, 8 + k * 10, 10)).collect();
        values.push((1, 1, 0x36, 68, 8));
        values.push((1, 1, 0x37, 76, 8));
        let layout = Layout { values, buttons: vec![(2, 9, 1, 8, 32), (2, 9, 33, 40, 4)] };
        (caps, layout)
    }

    #[test]
    fn throttle_reports_merge_by_id() {
        let (caps, layout) = throttle();
        assert_eq!(caps.report_ids(), [1, 2]);
        let mut s = State::new(&caps);
        assert_eq!(axes_line(&s.axes), "X-- Y-- Z-- Rx-- Ry-- Rz-- Slider-- Dial--");
        assert_eq!(s.button_count(), 36);
        let mut r1 = vec![0u8; 11];
        r1[0] = 1;
        put(&mut r1, 8, 10, 1023); // left throttle (X) forward
        put(&mut r1, 18, 10, 512); // right throttle (Y) half
        put(&mut r1, 68, 8, 255); // slider
        decode(&mut s, &layout, &r1);
        assert_eq!(s.axes[0].percent(), 100);
        assert_eq!(s.axes[1].percent(), 0);
        assert_eq!(s.axes[6].percent(), 100);
        let mut r2 = vec![0u8; 11];
        r2[0] = 2;
        put(&mut r2, 8 + 4, 1, 1); // button 5
        put(&mut r2, 40 + 3, 1, 1); // button 36
        decode(&mut s, &layout, &r2);
        // Report 2 has no axes: report 1's values stay.
        assert_eq!(s.axes[0].percent(), 100);
        assert_eq!(s.pressed(), [5, 36]);
        assert_eq!(s.last_error, None);
        // Report 1 again does not clear report 2's buttons.
        decode(&mut s, &layout, &r1);
        assert_eq!(s.pressed(), [5, 36]);
    }

    #[test]
    fn caps_log_lines() {
        let (caps, _) = stick();
        let l = caps_lines(&caps);
        assert_eq!(l.len(), 1 + 5 + 1);
        assert_eq!(l[0], "collection 01:04 (Joystick) input 10 output 0 feature 0 bytes, link nodes 0, report ids [0], 5 value caps, 1 button caps");
        assert_eq!(l[1], "value 01:30 X id 0 link 0 bits 16x1 logical 0..-1 (read as 0..65535) physical 0..0 units 0e0 null 0 abs 1");
        assert!(l[5].ends_with("(not shown)"), "{}", l[5]);
        assert_eq!(l[6], "buttons 09:01-11 id 0 link 0 (17 buttons)");
        assert_eq!(hex(&[0, 0xff, 0x10]), "00 ff 10");
    }

    #[test]
    fn backend_choice() {
        // bobinson's set-up: X56 stick and throttle unmapped in winmm, DualSense mapped.
        let winmm = [(0x0738, 0x2221, false), (0x0738, 0xa221, false), (0x054c, 0x0ce6, true)];
        let hid = [(0x054c, 0x0ce6), (0x0738, 0x2221), (0x0738, 0xa221)];
        assert_eq!(choose(&winmm, &hid), [Pick::Hid(1), Pick::Hid(2), Pick::Winmm(2)]);
        // No HID path for an unmapped device: say so.
        assert_eq!(choose(&winmm[..1], &[]), [Pick::Unreadable(0)]);
        // A HID-only device is added; a zero vid:pid never matches.
        assert_eq!(choose(&[(0, 0, false)], &[(0, 0)]), [Pick::Unreadable(0), Pick::Hid(0)]);
        // Two identical unmapped devices: their HID collections are listed once.
        assert_eq!(choose(&[(1, 2, false), (1, 2, false)], &[(1, 2), (1, 2)]), [Pick::Hid(0), Pick::Hid(1)]);
        // bobinson's second X56 log: winmm #0 stick unmapped, #2 throttle unmapped, #3 stick
        // working, #5 DualSense; HID has the DualSense, the stick and the throttle. The stick shows
        // once (winmm #3), the throttle through HID, the DualSense through winmm.
        let winmm = [(0x0738, 0x2221, false), (0x0738, 0xa221, false), (0x0738, 0x2221, true), (0x054c, 0x0df2, true)];
        let hid = [(0x054c, 0x0df2), (0x0738, 0x2221), (0x0738, 0xa221)];
        assert_eq!(choose(&winmm, &hid), [Pick::Hid(2), Pick::Winmm(2), Pick::Winmm(3)]);
        // Same, but HID doesn't see the stick: no "not readable" entry next to the working one.
        assert_eq!(choose(&winmm, &hid[..1]), [Pick::Unreadable(1), Pick::Winmm(2), Pick::Winmm(3)]);
    }

    fn caps_with(page: u16, usage: u16, axes: &[u16]) -> DeviceCaps {
        DeviceCaps {
            usage_page: page,
            usage,
            values: axes.iter().map(|&u| vcap(1, PAGE_GENERIC, u, 16, 0, 65535)).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn accepts_standard_and_joystick_like_collections() {
        assert!(accept(&caps_with(PAGE_GENERIC, USAGE_JOYSTICK, &[])).is_ok());
        assert!(accept(&caps_with(PAGE_GENERIC, USAGE_GAMEPAD, &[0x30])).is_ok());
        // A stick whose top-level usage is vendor-defined or blank, with X/Y: read.
        assert!(accept(&caps_with(0xff00, 0x01, &[0x30, 0x31])).is_ok());
        assert!(accept(&caps_with(PAGE_GENERIC, 0x00, &[0x30, 0x31, 0x35])).is_ok());
        // A throttle with only a simulation-page throttle and a slider.
        let mut t = caps_with(0xff00, 0x00, &[0x36]);
        t.values.push(vcap(1, PAGE_SIMULATION, 0xbb, 16, 0, 1023));
        assert!(accept(&t).is_ok());
        // Mice, keyboards and consumer controls never, even with X/Y.
        assert!(accept(&caps_with(PAGE_GENERIC, 0x02, &[0x30, 0x31])).is_err());
        assert!(accept(&caps_with(PAGE_GENERIC, 0x06, &[])).is_err());
        assert!(accept(&caps_with(0x0C, 0x01, &[0x30, 0x31])).is_err());
        // A vendor collection with one value: not a joystick.
        assert!(accept(&caps_with(0xff00, 0x01, &[0x30])).is_err());
    }

    #[test]
    fn axis_count_counts_distinct_axes_in_ranges() {
        let mut c = caps_with(0xff00, 0x01, &[0x30, 0x30]);
        c.values.push(ValueCap { page: PAGE_GENERIC, is_range: true, usage_min: 0x33, usage_max: 0x35, ..Default::default() });
        c.values.push(vcap(1, PAGE_GENERIC, USAGE_HAT, 4, 0, 7));
        assert_eq!(axis_count(&c), 4);
    }

    #[test]
    fn ids_and_tag_come_from_the_path() {
        let p = "\\?\\HID#VID_0738&PID_2221&MI_00&Col02#8&2c3f1a&0&0001#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(vid_pid_from_path(p), (0x0738, 0x2221));
        assert_eq!(path_tag(p), "vid_0738&pid_2221&mi_00&col02");
        assert_eq!(vid_pid_from_path("\\?\\hid#something"), (0, 0));
    }
}
