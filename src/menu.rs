//! The Aircraft Tools menu: a top page with one section per feature group. Each section's first
//! row switches the whole group on or off.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

use viper::menu::{Event, Input, Menu, MenuHandler, Page, Row};
use viper::{Flow, Game, Result};

use crate::fly::{self, Func, ModAction, FUNCS, MOD_ACTIONS, PAD_TARGETS};
use crate::{current_vehicle, flight, flyloop, hangar, hid, hotas, systems, with_target_vehicle, State};

const PAGE_MAIN: u32 = 0;
const PAGE_FLIGHT: u32 = 1;
// 2-7 were the Weaponized Aircraft pages (removed in 0.4.0).
const PAGE_HANGAR: u32 = 8;
const PAGE_OWNED: u32 = 9;
const PAGE_SPOTS: u32 = 10;
const PAGE_SPOT: u32 = 11;
const PAGE_HOTAS: u32 = 12;
const PAGE_FLY: u32 = 13;
const PAGE_AXES: u32 = 14;
const PAGE_AXIS: u32 = 15;
const PAGE_BUTTONS: u32 = 16;
const PAGE_SYSTEMS: u32 = 17;
const PAGE_SYS_FIGHTER: u32 = 18;
const PAGE_SYS_AIRLINER: u32 = 19;
const PAGE_SYS_HELI: u32 = 20;
const PAGE_HELI_TUTORIAL: u32 = 21;
const PAGE_SYS_COMBAT: u32 = 22;

// Flight Systems hub page.
const ROW_SYS_HUB_STATUS: usize = 0;
const ROW_SYS_HUB_FIGHTER: usize = 1;
const ROW_SYS_HUB_AIRLINER: usize = 2;
const ROW_SYS_HUB_HELI: usize = 3;
const ROW_SYS_HUB_COMBAT: usize = 4;
const ROW_SYS_HUB_HUD: usize = 5;

// Fixed-Wing & Fighter sub-page.
const ROW_FGT_AB_SWITCH: usize = 0;
const ROW_FGT_AB_LIVE: usize = 1;
const ROW_FGT_AB_HOLD: usize = 2;
const ROW_FGT_AB_BOOST: usize = 3;
const ROW_FGT_MACH_CONE: usize = 4;
const ROW_FGT_MACH_SPEED: usize = 5;
const ROW_FGT_AIRBRAKE_LIVE: usize = 6;
const ROW_FGT_AIRBRAKE_HOLD: usize = 7;
const ROW_FGT_FLAPS_STAGE: usize = 8;
const ROW_FGT_GLIM_LIVE: usize = 9;
const ROW_FGT_GLIM_HOLD: usize = 10;
const ROW_FGT_OVERG_BREAK: usize = 11;
const ROW_FGT_OVERG_LIMIT: usize = 12;
const ROW_FGT_OVERG_SECS: usize = 13;
const ROW_FGT_NO_WPN_ZOOM: usize = 14;

// Multi-Engine & Airliner sub-page.
const ROW_AIR_ENG_MASTER: usize = 0;
const ROW_AIR_COLD_START: usize = 1;
const ROW_AIR_SPLIT_THR: usize = 2;
const ROW_AIR_REV_LIVE: usize = 3;
const ROW_AIR_REV_HOLD: usize = 4;
const ROW_AIR_TAXI_REV: usize = 5;
const ROW_AIR_ENG1: usize = 6;
const ROW_AIR_ENG2: usize = 7;
const ROW_AIR_ENG3: usize = 8;
const ROW_AIR_ENG4: usize = 9;

// Helicopter Flight sub-page.
const ROW_HELI_MODE: usize = 0;
const ROW_HELI_TUTORIAL: usize = 1;
const ROW_HELI_CENTRE: usize = 2;
const ROW_HELI_GOV: usize = 3;
const ROW_HELI_RPM: usize = 4;
const ROW_HELI_TAIL_AUTH: usize = 5;
const ROW_HELI_TAIL_CUT: usize = 6;
const ROW_HELI_ENG_MASTER: usize = 7;
const ROW_HELI_COLD_START: usize = 8;

// Countermeasures & Haptics sub-page.
const ROW_CMB_FLARES_NOW: usize = 0;
const ROW_CMB_CHAFF_NOW: usize = 1;
const ROW_CMB_CM_ALL: usize = 2;
const ROW_CMB_DS_HAPTICS: usize = 3;

// HOTAS page.
const ROW_FLY_ON: usize = 0;
const ROW_FLY_STATUS: usize = 1;
const ROW_FLY_AXES: usize = 2;
const ROW_FLY_BUTTONS: usize = 3;
const ROW_FLY_HELI_CENTRE: usize = 4;
const ROW_FLY_THROTTLE_COMBINED: usize = 5;
const ROW_FLY_CAM_FOLLOW: usize = 6;
const ROW_FLY_CHECK: usize = 7;
const ROW_FLY_RESET: usize = 8;

// One axis.
const ROW_AXIS_LEARN: usize = 0;
const ROW_AXIS_INVERT: usize = 1;
const ROW_AXIS_DEADZONE: usize = 2;
const ROW_AXIS_CURVE: usize = 3;
const ROW_AXIS_SENS: usize = 4;
const ROW_AXIS_CLEAR: usize = 6;

/// How long a Learn waits for a control to move or a button to be pressed.
const LEARN_MS: u64 = 8_000;

/// What a Learn binds.
#[derive(Clone, Copy, PartialEq)]
enum LearnFor {
    Axis(Func),
    Button(usize),
    ModAction(ModAction),
}

// Top page.
const ROW_FLIGHT: usize = 0;
const ROW_SYSTEMS: usize = 1;
const ROW_HANGAR: usize = 2;
const ROW_HOTAS: usize = 3;

// Section pages: row 0 is the section's on/off switch.
const ROW_SECTION_ON: usize = 0;

// Flight Ceiling & Altitude HUD page.
const ROW_TOGGLE_CEILING: usize = 1;
const ROW_TOGGLE_HUD: usize = 2;
const ROW_HUD_POS: usize = 3;
const ROW_HUD_VEHICLE_ONLY: usize = 4;
const ROW_SILENCE_STALL: usize = 5;
const ROW_CLIMB_BOOST: usize = 6;
const ROW_BOOST_500M: usize = 7;

// My Hangar page.
const ROW_REGISTER: usize = 1;
const ROW_PARK_HERE: usize = 2;
const ROW_SPOTS: usize = 3;
const ROW_BLIPS: usize = 4;
const ROW_AUTO_GET_IN: usize = 5;
const ROW_FIRST_OWNED: usize = 6;

// One owned aircraft.
const ROW_GET_IN: usize = 0;
const ROW_SEND_TO_SPOT: usize = 1;
const ROW_ASSIGN_SPOT: usize = 2;
const ROW_MARK_MAP: usize = 3;
const ROW_UNREGISTER: usize = 4;

// One parking spot.
const ROW_SPOT_WAYPOINT: usize = 0;
const ROW_SPOT_RENAME: usize = 1;
const ROW_SPOT_DELETE: usize = 2;

// HOTAS Check.
const ROW_HOTAS_LOG: usize = 0;
/// Log Devices records this long, reading every device this often, before it writes the log
/// (0.4.6: 5 s, too short to move every axis and press every button of an X-56).
const LOG_RECORD_MS: u64 = 20_000;
const LOG_POLL_MS: u64 = 50;
/// While Log Devices records: the game time it ends (0: not recording). The devices stay open until
/// then, even when the menu is closed so both hands are free for the HOTAS.
static RECORD_UNTIL: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
/// Whole seconds left of the recording, for the HOTAS page's first row (0: not recording).
static RECORD_SECS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

fn recording_left_ms(now: u64) -> Option<u64> {
    let until = RECORD_UNTIL.load(core::sync::atomic::Ordering::Relaxed);
    (until > now).then(|| until - now)
}
/// How often the HOTAS page refreshes its readout.
const HOTAS_REFRESH_MS: u64 = 100;

/// What picking a spot on the Parking Spots page does.
#[derive(Clone, Copy, PartialEq)]
enum SpotMode {
    Manage,
    /// Gives the spot to this owned aircraft.
    Assign(u32),
}

pub struct ToolsMenu {
    state: Rc<RefCell<State>>,
    /// Owned aircraft ids in the order the hangar page lists them.
    owned_rows: Vec<u32>,
    /// Spot ids in the order the spots page lists them.
    spot_rows: Vec<u32>,
    spot_mode: SpotMode,
    open_owned: u32,
    open_spot: u32,
    hotas_due: u64,
    open_axis: Func,
    /// A Learn in progress: what for, when it ends, the devices when it started.
    learn: Option<(LearnFor, u64, Option<Vec<hid::Device>>)>,
}

impl ToolsMenu {
    pub fn new(state: Rc<RefCell<State>>) -> Self {
        Self {
            state,
            owned_rows: Vec::new(),
            spot_rows: Vec::new(),
            spot_mode: SpotMode::Manage,
            open_owned: 0,
            open_spot: 0,
            hotas_due: 0,
            open_axis: Func::Roll,
            learn: None,
        }
    }

    fn build_main(&self, g: &Game<'_>) -> Page {
        // Titles fit about 440 px of 40 px bold (some 17 characters) and row labels about 270 px
        // of 19 px text (some 28): live values go in a row's detail instead.
        let sys = systems::status();
        let sys_detail = if !sys.is_plane {
            String::from("plane")
        } else if sys.is_jet {
            if sys.ab_wet_active {
                String::from("WET AB")
            } else {
                String::from("jet")
            }
        } else {
            format!("{} eng", sys.num_engines.max(1))
        };
        Page::new(
            PAGE_MAIN,
            "Aircraft Tools",
            vec![
                Row::submenu("Flight Ceiling & HUD")
                    .detail(altitude_hint(g))
                    .description("Root ceiling removal, no stalls, altitude readout, lift boost"),
                Row::submenu("Flight Systems")
                    .detail(sys_detail)
                    .description("Afterburner switch, Mach vapor cone, airbrake, flaps, split engines & reversers"),
                Row::submenu("My Hangar")
                    .description("Own aircraft and park them on spots where they wait for you"),
                Row::submenu("HOTAS")
                    .detail(if self.flyer_cfg().enabled { "on" } else { "off" })
                    .description("Fly planes and helicopters with a joystick and throttle (X-56 and others)"),
            ],
        )
    }

    fn build_flight(&self, g: &Game<'_>) -> Page {
        let st = self.state.borrow();
        let mut rows = vec![
            Row::toggle("Flight Ceiling & HUD", st.flight_enabled)
                .description("Switches this whole section on or off"),
        ];
        if st.flight_enabled {
            rows.extend([
                Row::toggle("Remove Flight Ceiling", st.ceiling_removed)
                    .description("Bypasses the ~850m aircraft ceiling, engine stall cut-out, and lift clamp"),
                Row::toggle("Instrument Panel HUD", st.hud_enabled)
                    .description("Live Scaleform flight panel: Airspeed, Mach, G-Load, Alt, V/S, per-engine RPMs & systems"),
                Row::action("HUD Panel Position")
                    .detail(st.hud_pos.label())
                    .description("Moves the live Instrument Panel corner (Bottom-Right / Top-Right / Bottom-Left)"),
                Row::toggle("HUD: Aircraft Only", st.hud_vehicle_only)
                    .description("Shows the Instrument Panel only inside planes & helis (never shown in cars)"),
                Row::toggle("Silence Stall Warnings", st.silence_stall)
                    .description("Mutes high-altitude stall warning alarms"),
                Row::action("High-Altitude Lift Boost")
                    .detail(st.climb_boost.label())
                    .description("Cycles climb thrust compensation above 700m (Normal 1x / Fast 2x / Stratosphere 3x)"),
                Row::action("Climb +500m (Quick Boost)")
                    .detail(format!("now {}", altitude_hint(g)))
                    .description("Instantly lifts your current aircraft +500m higher to fly past 850m"),
            ]);
        }
        Page::new(
            PAGE_FLIGHT,
            "Ceiling & HUD",
            rows,
        )
    }

    fn build_hangar(&mut self, g: &Game<'_>) -> Page {
        let st = self.state.borrow();
        let hg = &st.hangar;
        let mut rows = vec![Row::toggle("My Hangar", hg.enabled)
            .description("Switches owned aircraft and parking spots on or off")];
        self.owned_rows.clear();
        if hg.enabled {
            let target = with_target_vehicle(g, |v| {
                hg.owned_id_of(v)
                    .and_then(|id| hg.owned(id))
                    .map(|o| short(&o.label, 12))
                    .unwrap_or_else(|| String::from("not yours"))
            })
            .unwrap_or_else(|| String::from("none"));
            rows.extend([
                Row::action("Register This Aircraft")
                    .detail(target)
                    .description("Makes the aircraft you're in (or within 35 m of) yours"),
                Row::action("Park It Here (New Spot)")
                    .description("Saves where this aircraft stands as its parking spot; it waits there"),
                Row::submenu(format!("Parking Spots ({})", hg.spots.len()))
                    .description("Rename, delete or find your parking spots"),
                Row::toggle("Map Blips for Spots", hg.blips_on)
                    .description("Shows each parked aircraft's spot on the map"),
                Row::toggle("Enter Button Gets You In", hg.auto_get_in)
                    .description("Enter/Triangle at your aircraft's door, facing it, seats you"),
            ]);
            if hg.owned.is_empty() {
                rows.push(Row::action("No aircraft yet").description(
                    "Get in an aircraft and pick Register This Aircraft or Park It Here",
                ));
            }
            for o in &hg.owned {
                let out = hg.live_vehicle(g, o.id).is_some();
                rows.push(
                    Row::action(short(&o.label, 26))
                        .detail(short(&hg.spot_name(o.spot), 12))
                        .description(if out {
                            "Out in the world now. Pick to send it to its spot, assign a spot..."
                        } else {
                            "Waits on its spot when you come near. Pick for options"
                        }),
                );
                self.owned_rows.push(o.id);
            }
        }
        Page::new(PAGE_HANGAR, "My Hangar", rows)
    }

    fn build_owned(&self, g: &Game<'_>, id: u32) -> Page {
        let st = self.state.borrow();
        let hg = &st.hangar;
        let Some(o) = hg.owned(id) else {
            return Page::new(PAGE_OWNED, "My Hangar", vec![Row::action("Not in your hangar")]);
        };
        let where_now = if hg.live_vehicle(g, id).is_some() { "out" } else { "parked" };
        Page::new(
            PAGE_OWNED,
            short_title("", &o.label),
            vec![
                Row::action("Get In")
                    .detail(where_now)
                    .description("Puts you in the pilot's seat (when it is out, near its spot)"),
                Row::action("Send to Its Spot")
                    .detail(short(&hg.spot_name(o.spot), 12))
                    .description("Puts it back on its spot (with you, if you're in it)"),
                Row::submenu("Assign Parking Spot")
                    .description("Pick one of your spots for this aircraft"),
                Row::action("Mark on Map")
                    .detail(where_now)
                    .description("Sets a waypoint on the aircraft, or on its spot"),
                Row::action("Remove from My Hangar")
                    .description("It is no longer yours and no longer waits on a spot"),
            ],
        )
    }

    fn build_spots(&mut self, g: &Game<'_>) -> Page {
        let st = self.state.borrow();
        let hg = &st.hangar;
        let here = g.player().ok().and_then(|p| p.position().ok());
        self.spot_rows = hg.spots.iter().map(|s| s.id).collect();
        let rows: Vec<Row> = if hg.spots.is_empty() {
            vec![Row::action("No spots yet").description(
                "Sit in an aircraft where it should wait and pick Park It Here",
            )]
        } else {
            hg.spots
                .iter()
                .map(|s| {
                    let owner = hg
                        .spot_owner(s.id)
                        .map(|o| short(&o.label, 12))
                        .unwrap_or_else(|| String::from("free"));
                    let away = here
                        .map(|p| format!("{:.0} m away", p.distance(s.at)))
                        .unwrap_or_default();
                    Row::action(short(&s.name, 26)).detail(owner).description(away)
                })
                .collect()
        };
        let title = match self.spot_mode {
            SpotMode::Manage => "Parking Spots",
            SpotMode::Assign(_) => "Pick a Spot",
        };
        Page::new(PAGE_SPOTS, title, rows)
    }

    fn build_spot(&self, id: u32) -> Page {
        let st = self.state.borrow();
        let hg = &st.hangar;
        let name = hg.spot(id).map(|s| s.name.clone()).unwrap_or_default();
        let owner = hg.spot_owner(id).map(|o| short(&o.label, 12)).unwrap_or_else(|| String::from("free"));
        Page::new(
            PAGE_SPOT,
            short_title("", &name),
            vec![
                Row::action("Set Waypoint").detail(owner),
                Row::action("Rename Spot"),
                Row::action("Delete Spot").description("Its aircraft is left without a spot"),
            ],
        )
    }

    fn hotas_rows() -> Vec<Row> {
        let label = match RECORD_SECS.load(core::sync::atomic::Ordering::Relaxed) {
            0 => String::from("Log Devices to viper.log"),
            secs => format!("Recording... {secs} s left"),
        };
        let mut rows = vec![Row::action(&label).description(&format!(
            "Records {} s while you move every axis, button and hat (you can close the menu meanwhile), then writes it all to viper.log",
            LOG_RECORD_MS / 1000
        ))];
        let winmm_ok = hotas::available();
        let winmm = if winmm_ok { hotas::read_all() } else { Vec::new() };
        let devs = if flyloop::reader_running() { hid::snapshot() } else { hid::poll() };
        if !winmm_ok && !hid::available() {
            rows.push(Row::action("Joystick API unavailable"));
            return rows;
        }
        let wk: Vec<(u16, u16, bool)> =
            winmm.iter().map(|r| (r.vid_pid.0, r.vid_pid.1, !hotas::unmapped(r))).collect();
        let hk: Vec<(u16, u16)> = devs.iter().map(|d| (d.vid, d.pid)).collect();
        let picks = hid::choose(&wk, &hk);
        if picks.is_empty() {
            rows.push(Row::action("No joystick found").description(
                "Plug in the stick and throttle; Windows must list them in Game Controllers",
            ));
        }
        for p in picks {
            match p {
                hid::Pick::Winmm(i) => Self::winmm_rows(&mut rows, &winmm[i]),
                hid::Pick::Hid(k) => Self::hid_rows(&mut rows, &devs[k]),
                hid::Pick::Unreadable(i) => {
                    let r = &winmm[i];
                    rows.push(Row::action(short(&r.name, 26)).detail("winmm").description(format!(
                        "Device {} ({:04x}:{:04x})",
                        r.index + 1,
                        r.vid_pid.0,
                        r.vid_pid.1
                    )));
                    let seen: Vec<hid::Iface> =
                        hid::scan().into_iter().filter(|f| (f.vid, f.pid) == r.vid_pid).collect();
                    let why = match seen.first() {
                        None => String::from("Windows' HID list has no interface with these ids"),
                        Some(f) => format!("HID: {} interface(s), first: {}", seen.len(), f.verdict),
                    };
                    rows.push(Row::action("  Not readable yet").detail("0 axes").description(format!(
                        "Windows' old joystick API lists this device but reads nothing from it. {why}. Use Log Devices and send viper.log",
                    )));
                }
            }
        }
        rows
    }

    /// A device read through winmm: its axes (3 per row), buttons and hat.
    fn winmm_rows(rows: &mut Vec<Row>, r: &hotas::Reading) {
        let n = r.axis_count.min(6) as usize;
        let pick = |from: usize| -> String {
            (from..(from + 3).min(n))
                .map(|k| format!("{:+}", r.axes[k]))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let pressed = hotas::pressed_buttons(r.buttons);
        let buttons = if pressed.is_empty() {
            String::from("none")
        } else {
            pressed.iter().map(|b| format!("{b}")).collect::<Vec<_>>().join(" ")
        };
        rows.push(Row::action(short(&r.name, 26)).detail("winmm").description(format!(
            "Device {} ({:04x}:{:04x}), {n} axes, read through winmm",
            r.index + 1,
            r.vid_pid.0,
            r.vid_pid.1
        )));
        rows.push(Row::action("  Axes X Y Z").detail(pick(0)));
        if n > 3 {
            rows.push(Row::action("  Axes R U V").detail(pick(3)));
        }
        rows.push(Row::action("  Buttons").detail(short(&buttons, 12)).description(match r.pov {
            Some(p) => format!("Hat at {} degrees", p / 100),
            None => String::from("Hat centred"),
        }));
    }

    /// A device read through HID: every axis (3 per row, by name), hats and buttons.
    fn hid_rows(rows: &mut Vec<Row>, d: &hid::Device) {
        let s = &d.state;
        rows.push(Row::action(short(&d.label(), 26)).detail("HID").description(format!(
            "{} {:04x}:{:04x}, {} axes, {} buttons, {} hat(s), read through HID ({})",
            hid::collection_name(d.caps.usage_page, d.caps.usage),
            d.vid,
            d.pid,
            s.axes.len(),
            s.button_count(),
            s.hats.len(),
            d.mode.name()
        )));
        match d.mode {
            hid::ReadMode::CapsOnly | hid::ReadMode::Gone => {
                rows.push(Row::action("  Not readable").detail(d.mode.name()).description(format!(
                    "{}. Use Log Devices and send viper.log",
                    d.note
                )));
                return;
            }
            _ => {}
        }
        if s.reports == 0 {
            rows.push(Row::action("  Waiting for input").description("Move a control on this device"));
        }
        for chunk in s.axes.chunks(3) {
            let names: Vec<String> = chunk.iter().map(|a| a.name()).collect();
            let vals: Vec<String> = chunk.iter().map(hid::axis_value).collect();
            let ranges: Vec<String> =
                chunk.iter().map(|a| format!("{} {}..{}", a.name(), a.min, a.max)).collect();
            rows.push(
                Row::action(short(&format!("  {}", names.join(" ")), 26))
                    .detail(vals.join(" "))
                    .description(format!("Ranges: {}", ranges.join(", "))),
            );
        }
        for (i, h) in s.hats.iter().enumerate() {
            let label = if s.hats.len() > 1 { format!("  Hat {}", i + 1) } else { String::from("  Hat") };
            rows.push(Row::action(label).detail(match h.degrees {
                Some(deg) => format!("{deg} deg"),
                None => String::from("centred"),
            }));
        }
        if s.button_count() > 0 {
            let pressed = s.pressed();
            let buttons = if pressed.is_empty() {
                String::from("none")
            } else {
                pressed.iter().map(|b| format!("{b}")).collect::<Vec<_>>().join(" ")
            };
            rows.push(
                Row::action("  Buttons")
                    .detail(short(&buttons, 12))
                    .description(format!("{} buttons; pressed: {buttons}", s.button_count())),
            );
        }
    }

    fn hangar_event(&mut self, g: &Game<'_>, menu: &mut Menu, row: usize, on: Option<bool>) {
        match (row, on) {
            (ROW_SECTION_ON, Some(on)) => {
                self.set(g, |st| st.hangar.enabled = on);
                hangar::refresh_blips(g, &self.state);
                hangar::sync_task(g, &self.state);
                let _ = g.notify(if on { "My Hangar: ON" } else { "My Hangar: OFF" });
                let page = self.build_hangar(g);
                Self::refresh(menu, page);
            }
            (ROW_BLIPS, Some(on)) => {
                self.set(g, |st| st.hangar.blips_on = on);
                hangar::refresh_blips(g, &self.state);
            }
            (ROW_AUTO_GET_IN, Some(on)) => {
                self.set(g, |st| st.hangar.auto_get_in = on);
            }
            (ROW_REGISTER, None) => {
                hangar::register_target(g, &self.state);
                let page = self.build_hangar(g);
                Self::refresh(menu, page);
            }
            (ROW_PARK_HERE, None) => {
                // The name prompt shows only once the menu is closed.
                if hangar::park_here(g, &self.state) {
                    menu.close();
                }
            }
            (ROW_SPOTS, None) => {
                self.spot_mode = SpotMode::Manage;
                let page = self.build_spots(g);
                menu.push(page);
            }
            (r, None) if r >= ROW_FIRST_OWNED => {
                if let Some(&id) = self.owned_rows.get(r - ROW_FIRST_OWNED) {
                    self.open_owned = id;
                    menu.push(self.build_owned(g, id));
                }
            }
            _ => {}
        }
    }

    fn owned_event(&mut self, g: &Game<'_>, menu: &mut Menu, row: usize) {
        let id = self.open_owned;
        match row {
            ROW_GET_IN => {
                if hangar::get_in(g, &self.state, id) {
                    menu.close();
                } else {
                    let _ = g.notify("It isn't out: go to its spot (it appears within 150 m) or use Send to Its Spot");
                }
            }
            ROW_SEND_TO_SPOT => hangar::send_to_spot(g, &self.state, id),
            ROW_ASSIGN_SPOT => {
                self.spot_mode = SpotMode::Assign(id);
                let page = self.build_spots(g);
                menu.push(page);
            }
            ROW_MARK_MAP => hangar::mark_on_map(g, &self.state, id),
            ROW_UNREGISTER => {
                hangar::unregister(g, &self.state, id);
                // Back to the hangar list, which no longer has it.
                menu.input(Input::Back);
                let page = self.build_hangar(g);
                Self::refresh(menu, page);
            }
            _ => {}
        }
    }

    fn spots_event(&mut self, g: &Game<'_>, menu: &mut Menu, row: usize) {
        let Some(&spot) = self.spot_rows.get(row) else { return };
        match self.spot_mode {
            SpotMode::Assign(id) => {
                hangar::assign_spot(g, &self.state, id, spot);
                let page = self.build_spots(g);
                Self::refresh(menu, page);
            }
            SpotMode::Manage => {
                self.open_spot = spot;
                menu.push(self.build_spot(spot));
            }
        }
    }

    fn spot_event(&mut self, g: &Game<'_>, menu: &mut Menu, row: usize) {
        let spot = self.open_spot;
        match row {
            ROW_SPOT_WAYPOINT => {
                let at = self.state.borrow().hangar.spot(spot).map(|s| s.at);
                if let Some(at) = at {
                    let _ = g.set_waypoint(at).and_then(|_| g.notify("Waypoint set"));
                }
            }
            ROW_SPOT_RENAME => {
                if hangar::rename_spot(g, &self.state, spot) {
                    menu.close();
                }
            }
            ROW_SPOT_DELETE => {
                hangar::delete_spot(g, &self.state, spot);
                menu.input(Input::Back);
                let page = self.build_spots(g);
                Self::refresh(menu, page);
            }
            _ => {}
        }
    }

    /// Rebuilds the page being shown in place.
    fn refresh(menu: &mut Menu, page: Page) {
        if let Some(p) = menu.page_mut() {
            p.set_rows(page.rows);
        }
    }

    fn flight_event(&mut self, g: &Game<'_>, menu: &mut Menu, row: usize, on: Option<bool>) {
        match (row, on) {
            (ROW_SECTION_ON, Some(on)) => {
                {
                    let mut st = self.state.borrow_mut();
                    st.flight_enabled = on;
                    st.save(g);
                }
                flight::sync_tasks(g, &self.state);
                let _ = g.notify(if on {
                    "Flight Ceiling & Altitude HUD: ON"
                } else {
                    "Flight Ceiling & Altitude HUD: OFF"
                });
                Self::refresh(menu, self.build_flight(g));
            }
            (ROW_TOGGLE_CEILING, Some(on)) => {
                self.set(g, |st| st.ceiling_removed = on);
                flight::sync_tasks(g, &self.state);
                let _ = g.notify(if on {
                    "Flight Ceiling: REMOVED"
                } else {
                    "Flight Ceiling: VANILLA (~850m)"
                });
            }
            (ROW_TOGGLE_HUD, Some(on)) => {
                self.set(g, |st| st.hud_enabled = on);
                flight::sync_tasks(g, &self.state);
                let _ = g.notify(if on {
                    "Instrument Panel HUD: ON"
                } else {
                    "Instrument Panel HUD: OFF"
                });
            }
            (ROW_HUD_POS, None) => {
                let label = {
                    let mut st = self.state.borrow_mut();
                    st.hud_pos = st.hud_pos.next();
                    st.save(g);
                    st.hud_pos.label()
                };
                let _ = g.notify(&format!("HUD Position: {label}"));
                Self::refresh(menu, self.build_flight(g));
            }
            (ROW_HUD_VEHICLE_ONLY, Some(on)) => {
                self.set(g, |st| st.hud_vehicle_only = on);
                let _ = g.notify(if on {
                    "Instrument Panel HUD: Vehicle only"
                } else {
                    "Instrument Panel HUD: Always visible"
                });
            }
            (ROW_SILENCE_STALL, Some(on)) => {
                self.set(g, |st| st.silence_stall = on);
                if !on {
                    flight::restore_stall_warning(g);
                }
            }
            (ROW_CLIMB_BOOST, None) => {
                let label = {
                    let mut st = self.state.borrow_mut();
                    st.climb_boost = st.climb_boost.next();
                    st.save(g);
                    st.climb_boost.label()
                };
                let _ = g.notify(&format!("High-Altitude Lift Boost: {label}"));
                Self::refresh(menu, self.build_flight(g));
            }
            (ROW_BOOST_500M, None) => {
                let _ = flight::boost_altitude_500m(g);
                Self::refresh(menu, self.build_flight(g));
            }
            _ => {}
        }
    }

    // --- HOTAS flight pages -------------------------------------------------------------------

    fn flyer_cfg(&self) -> fly::Config {
        self.state.borrow().flyer.borrow().cfg.clone()
    }

    /// Changes the HOTAS settings, saves them and hands them to the reader.
    fn set_fly(&self, g: &Game<'_>, f: impl FnOnce(&mut fly::Config)) {
        let st = self.state.borrow();
        f(&mut st.flyer.borrow_mut().cfg);
        st.save(g);
    }

    fn learning(&self, what: LearnFor) -> Option<u64> {
        self.learn.as_ref().filter(|l| l.0 == what).map(|l| l.1)
    }

    fn build_fly(&self, g: &Game<'_>) -> Page {
        let c = self.flyer_cfg();
        let status = match (c.enabled, flyloop::craft()) {
            (false, _) => String::from("off"),
            (true, Some(fly::Craft::Plane)) => String::from("plane"),
            (true, Some(fly::Craft::Heli)) => String::from("helicopter"),
            (true, None) => String::from("not flying"),
        };
        let o = flyloop::last_outputs();
        let pct = |v: Option<f32>| v.map(|v| format!("{:+.0}", v * 100.0)).unwrap_or_else(|| String::from("--"));
        let yaw = match (o.yaw_left, o.yaw_right) {
            (Some(l), Some(r)) => Some(r - l),
            _ => None,
        };
        let thr = match (o.throttle_up, o.throttle_down) {
            (Some(u), Some(d)) => Some(u - d),
            _ => None,
        };
        let hooks: String = self.state.borrow().flyer.borrow().hooks_line().into();
        let devs = hid::snapshot();
        let reports: u32 = devs.iter().map(|d| d.state.reports).sum();
        let hid_info = if !c.enabled {
            String::new()
        } else if devs.is_empty() {
            String::from(" | HID: 0 devices")
        } else {
            format!(" | HID: {} dev, {} rpt", devs.len(), reports)
        };
        let why = if c.enabled && flyloop::craft().is_none() {
            format!(" [{}]", flyloop::not_flying_reason())
        } else {
            String::new()
        };
        let _ = g;
        Page::new(
            PAGE_FLY,
            "HOTAS",
            vec![
                Row::toggle("Fly with HOTAS", c.enabled)
                    .description("Stick, throttle and their buttons fly planes and helicopters (a pad still works too)"),
                Row::action("Status").detail(status).description(format!(
                    "Roll {} pitch {} yaw {} throttle {}{}{}{}",
                    pct(o.roll),
                    pct(o.pitch),
                    pct(yaw),
                    pct(thr),
                    why,
                    hid_info,
                    if hooks.is_empty() { String::new() } else { format!(" ({hooks})") }
                )),
                Row::submenu("Axes").description("Roll, pitch, yaw, throttle, camera orbit: axis, invert, deadzone, response, sensitivity"),
                Row::submenu("Buttons").description("Which HOTAS button presses each aircraft control or toggles Follow Camera"),
                Row::toggle("Heli: Centre Hovers", c.heli_centre).description(
                    "On: throttle lever middle holds altitude, forward climbs, back descends. Off: lever is climb power",
                ),
                Row::toggle("X-56 Throttle: Combined", c.throttle_combined).description(
                    "On: locked split throttle levers (Left + Right) act as one throttle. Off: Left (X) and Right (Y) bind independently",
                ),
                Row::toggle("Follow Camera (Auto-Recenter)", c.cam_follow).description(
                    "On: releasing the camera orbit thumb stick smoothly recenters behind the aircraft. Off: free orbit stays where you looked",
                ),
                Row::submenu("HOTAS Check").description("Live readout of every axis and button, and Log Devices"),
                Row::action("Reset to X-56 Defaults").description(
                    "Stick X/Y roll & pitch, twist yaw, thumb stick camera orbit, combined throttle, trigger = Fire (A), hat = D-pad",
                ),
            ],
        )
    }

    fn build_axes(&self) -> Page {
        let c = self.flyer_cfg();
        let rows = FUNCS
            .iter()
            .map(|&f| {
                let a = &c.axes[f as usize];
                let detail = if self.learning(LearnFor::Axis(f)).is_some() {
                    String::from("move it...")
                } else {
                    a.src.map(|s| s.label_for(c.throttle_combined)).unwrap_or_else(|| String::from("none"))
                };
                Row::submenu(f.name()).detail(detail).description(format!(
                    "{}, deadzone {}%, {}, sensitivity {}%",
                    if a.invert { "inverted" } else { "normal" },
                    a.deadzone,
                    fly::CURVES[a.curve as usize].0,
                    a.sens
                ))
            })
            .collect();
        Page::new(PAGE_AXES, "HOTAS Axes", rows)
    }

    fn build_systems(&self) -> Page {
        let c = self.flyer_cfg();
        let s = systems::status();
        let kind = if s.is_heli {
            "Heli"
        } else if !s.is_plane {
            "idle"
        } else if s.is_jet {
            "Jet"
        } else {
            "Plane"
        };
        let status_detail = if s.is_plane || s.is_heli {
            format!("{} {:.1}G", kind, s.g_load)
        } else {
            String::from("idle")
        };
        let heli_mode = if c.heli_is_manual() { "Manual" } else { "Hover" };
        Page::new(
            PAGE_SYSTEMS,
            "Flight Systems",
            vec![
                Row::action("Status").detail(status_detail).description(format!(
                    "Ceil {:.0}m | {:.0} m/s | {:.1}G | Turb {:.0}% | AB:{} | GLIM:{} | RWR:{} | CM:{}/{}",
                    s.ceiling_z_live,
                    s.speed_ms,
                    s.g_load,
                    s.turbulence * 100.0,
                    if !c.sys_ab_switch { "van" } else if s.ab_wet_active { "WET" } else if s.ab_switch_on { "ARM" } else { "MIL" },
                    if s.glim_override { "OVR" } else { "FBW" },
                    if s.rwr_active { "WARN!" } else { "clear" },
                    s.flares_deployed,
                    s.chaff_deployed,
                )),
                Row::submenu("Fixed-Wing & Fighter")
                    .detail(if c.sys_ab_switch { "AB ON" } else { "std" })
                    .description("2-Stage Afterburner, Mach Shock Cone, Airbrake, Flaps, F-18 G-Limiter & Over-G Breakup"),
                Row::submenu("Multi-Engine & Airliner")
                    .detail(if c.throttle_combined { "Comb." } else { "Split" })
                    .description("Engine Master, Cold Start, Split Throttle, Engine 1-4 Shutoffs, Reversers & Taxi Reverse"),
                Row::submenu("Helicopter Flight")
                    .detail(heli_mode)
                    .description("Hover (Easy) vs Manual (Realistic) preset, Controls Tutorial, Rotor RPM & Tail Rotor"),
                Row::submenu("Countermeasures & Haptics")
                    .detail(if s.rwr_active { "RWR!" } else { "ready" })
                    .description("IR Flares, Chaff, RWR alerts & DualSense Flight Haptics bridge"),
                Row::submenu("Instrument Panel & HUD")
                    .description("Shortcut to live Scaleform Instrument Panel, panel corner & Flight Ceiling"),
            ],
        )
    }

    fn build_sys_fighter(&self) -> Page {
        let c = self.flyer_cfg();
        let s = systems::status();
        Page::new(
            PAGE_SYS_FIGHTER,
            "Fighter & Aero",
            vec![
                Row::toggle("2-Stage Afterburner Switch", c.sys_ab_switch).description(
                    "Jets: Dry MIL caps thrust (~80%) & hides plume until Afterburner switch is ON (>50% throttle = Wet AB)",
                ),
                Row::toggle("Afterburner: Wet AB", s.ab_switch_on).description(
                    "Live Afterburner switch (also bindable to any HOTAS button in HOTAS -> Buttons)",
                ),
                Row::toggle("Afterburner: Hold Mode", c.sys_ab_hold).description(
                    "Off: HOTAS Afterburner button toggles Dry/Wet. On: Wet AB only while held",
                ),
                Row::action("Wet AB Thrust Boost")
                    .detail(format!("{}%", c.sys_ab_boost))
                    .description("Thrust multiplier in Wet Afterburner (cycles 120% - 165%)"),
                Row::toggle("Mach Vapor Cone & Boom", c.sys_mach_cone).description(
                    "Renders transonic shock vapor cone & triggers sonic boom audio + shake when jets cross Mach speed",
                ),
                Row::action("Mach Cone Speed")
                    .detail(format!("{} m/s", c.sys_mach_speed))
                    .description("Transonic threshold for vapor cone & sonic boom (default 80 m/s tuned for GTA VI jets)"),
                Row::toggle("Airbrake", s.airbrake > 0.5).description(
                    "Deploys animated airbrakes & aero drag (also bindable to a HOTAS button or analog axis)",
                ),
                Row::toggle("Airbrake: Hold Mode", c.sys_airbrake_hold).description(
                    "Off: HOTAS Airbrake button toggles. On: Airbrake deployed only while button is held",
                ),
                Row::action("Flaps Stage")
                    .detail(systems::flaps_stage_label(s.flaps_stage))
                    .description("Cycles flaps (0% / 33% / 66% / 100%) - deflects wing surfaces & adds low-speed lift + drag"),
                Row::toggle("G-Limiter Override (FBW Off)", s.glim_override).description(
                    "F-18 stick paddle: disables Comp20 FBW & Comp19 rate limiters for raw control authority",
                ),
                Row::toggle("G-Limiter: Hold Mode", c.sys_glim_hold).description(
                    "On: paddle switch overrides only while held (real F/A-18). Off: press to toggle",
                ),
                Row::toggle("Airframe Over-G Breakup", c.sys_overg_break).description(
                    "Opt-in: sustained pulls past G-Limit shear a wing or control surface off the airframe",
                ),
                Row::action("Over-G Limit")
                    .detail(format!("{:.1} G", c.sys_overg_limit as f32 / 10.0))
                    .description("Normal load factor (Comp20 +0x7C) that triggers Over-G warning & breakup timer"),
                Row::action("Over-G Hold Time")
                    .detail(format!("{:.1} s", c.sys_overg_secs as f32 / 10.0))
                    .description("Seconds above G-Limit before structural failure occurs"),
                Row::toggle("No Weapon Camera Zoom", c.sys_no_wpn_zoom).description(
                    "Stops the camera from zooming in when using weapons on Lazer and other armed aircraft",
                ),
            ],
        )
    }

    fn build_sys_airliner(&self) -> Page {
        let c = self.flyer_cfg();
        let s = systems::status();
        let eng_row = |idx: usize, name: &str| {
            let on = !systems::is_engine_off(idx);
            Row::toggle(name, on).description(
                "On = running, Off = shut down individually (spins fan/prop down to stop & adds asymmetric yaw)",
            )
        };
        Page::new(
            PAGE_SYS_AIRLINER,
            "Airliner & Eng",
            vec![
                Row::toggle("Engine Master Switch", !s.engine_master_off).description(
                    "Turns all aircraft engines ON or OFF (pairs with Manual Cold Start)",
                ),
                Row::toggle("Manual Engine Cold Start", c.sys_cold_start).description(
                    "Opt-in: keeps aircraft engines OFF when you climb in until you flip Engine Master ON",
                ),
                Row::toggle("Throttle Levers: Combined", c.throttle_combined).description(
                    "On: both levers locked together. Off: Split Left & Right levers drive left/right engines independently",
                ),
                Row::toggle("Thrust Reversers", s.rev_thrust_on).description(
                    "Engages native reverse thrust (+0x10D) & strong runway braking with zero forward creep",
                ),
                Row::toggle("Reversers: Hold Mode", c.sys_rev_hold).description(
                    "Off: HOTAS Thrust Reversers button toggles. On: active only while held",
                ),
                Row::toggle("Plane Taxi Reverse Gear", s.taxi_rev_on).description(
                    "Releases wheel brakes & powers the plane smoothly backward on the tarmac (4-6.5 m/s + Yaw steering)",
                ),
                eng_row(0, "Engine 1 Running"),
                eng_row(1, "Engine 2 Running"),
                eng_row(2, "Engine 3 Running"),
                eng_row(3, "Engine 4 Running"),
            ],
        )
    }

    fn build_sys_heli(&self) -> Page {
        let c = self.flyer_cfg();
        let s = systems::status();
        let manual = c.heli_is_manual();
        Page::new(
            PAGE_SYS_HELI,
            "Heli Flight",
            vec![
                Row::action("Flight Mode Preset")
                    .detail(if manual { "Manual (Real)" } else { "Hover (Easy)" })
                    .description(
                        "Toggles all heli realism options at once: Manual = Centre Hover OFF + Manual Rotor RPM + Cold Start; Hover = Easy defaults",
                    ),
                Row::submenu("Helicopter Controls Tutorial")
                    .detail("Guide")
                    .description("Concise pilot guide on flying helicopters in Manual mode (Collective, Cyclic, Pedals, RPM & Autorotation)"),
                Row::toggle("Heli: Centre Hovers (Easy)", c.heli_centre).description(
                    "On: mid-throttle hovers automatically. Off: full-range manual collective (back = down, forward = up)",
                ),
                Row::toggle("Manual Rotor RPM (Gov Off)", s.heli_gov_off).description(
                    "On: disables auto governor so you manage rotor RPM via preset or HOTAS Rotor RPM Axis",
                ),
                Row::action("Manual Rotor RPM Target")
                    .detail(format!("{:.0}%", s.heli_rpm_target * 100.0))
                    .description("Cycles manual helicopter rotor RPM (100% / 80% / 60% / 40% / 20% / 0% autorotation)"),
                Row::action("Tail-Rotor Authority")
                    .detail(format!("{}%", c.sys_heli_tail_auth))
                    .description("Scales helicopter tail-rotor yaw authority (50% - 200%)"),
                Row::toggle("Cut Tail Rotor (Failure)", s.heli_tail_cut).description(
                    "Simulates tail-rotor loss & realistic main-rotor torque spinout for emergency practice",
                ),
                Row::toggle("Engine Master Switch", !s.engine_master_off).description(
                    "Starts or shuts down helicopter engines & main rotor spool-up",
                ),
                Row::toggle("Manual Engine Cold Start", c.sys_cold_start).description(
                    "Keeps helicopter rotors stopped when you board until you flip Engine Master ON",
                ),
            ],
        )
    }

    fn build_heli_tutorial(&self) -> Page {
        Page::new(
            PAGE_HELI_TUTORIAL,
            "Heli Tutorial",
            vec![
                Row::action("1. Cold Start & RPM")
                    .detail("Start")
                    .description("Flip Engine Master ON, set Rotor RPM to 100% (or Gov Auto), wait for rotors to reach full speed before lifting."),
                Row::action("2. Collective (Throttle)")
                    .detail("Lift")
                    .description("Controls rotor blade pitch (vertical lift). In Manual mode there is no auto-hover: raise smoothly to climb, lower gently to descend."),
                Row::action("3. Cyclic (Stick X / Y)")
                    .detail("Tilt")
                    .description("Tilts the rotor disc forward, back, left, or right. Use tiny fingertip nudges; big stick inputs cause over-correction."),
                Row::action("4. Anti-Torque Pedals")
                    .detail("Yaw")
                    .description("Twist stick or rudder pedals counter main-rotor torque. Raising collective adds torque, so add opposite pedal to hold heading."),
                Row::action("5. Hover & Trans. Lift")
                    .detail("Takeoff")
                    .description("Hover needs small collective + pedal balance. Moving forward above ~15 kt adds Translational Lift, so reduce collective slightly."),
                Row::action("6. Vortex Ring State")
                    .detail("Warning")
                    .description("Never drop straight down fast at zero airspeed. If sink rate spikes, pitch nose forward out of your own downwash instead of pulling max collective."),
                Row::action("7. Engine / Tail Failure")
                    .detail("Emerg.")
                    .description("Engine out: lower collective to keep rotor spinning, glide forward, flare near ground. Tail rotor out: cut collective to stop spin & gain airspeed."),
            ],
        )
    }

    fn build_sys_combat(&self) -> Page {
        let c = self.flyer_cfg();
        let s = systems::status();
        Page::new(
            PAGE_SYS_COMBAT,
            "Countermeasures",
            vec![
                Row::action("Deploy IR Flares")
                    .detail(if s.flares_active { "ACTIVE" } else { "ready" })
                    .description("Launches IR flare bursts & seduces incoming homing missiles off your aircraft"),
                Row::action("Deploy Chaff")
                    .detail(if s.chaff_active { "ACTIVE" } else { "ready" })
                    .description("Launches chaff cloud & breaks homing missile radar lock immediately"),
                Row::toggle("Countermeasures: All Aircraft", c.sys_cm_all_aircraft).description(
                    "On: allow Flares/Chaff on any aircraft. Off: jets/military aircraft only",
                ),
                Row::toggle("DualSense Flight Haptics", c.sys_ds_haptics).description(
                    "Streams live turbulence, G-load, Afterburner & Mach buffet to DualSense Options v0.3.9+",
                ),
            ],
        )
    }

    fn systems_hub_event(&mut self, g: &Game<'_>, menu: &mut Menu, row: usize) {
        match row {
            ROW_SYS_HUB_FIGHTER => menu.push(self.build_sys_fighter()),
            ROW_SYS_HUB_AIRLINER => menu.push(self.build_sys_airliner()),
            ROW_SYS_HUB_HELI => menu.push(self.build_sys_heli()),
            ROW_SYS_HUB_COMBAT => menu.push(self.build_sys_combat()),
            ROW_SYS_HUB_HUD => menu.push(self.build_flight(g)),
            ROW_SYS_HUB_STATUS | _ => {}
        }
    }

    fn sys_fighter_event(&mut self, g: &Game<'_>, menu: &mut Menu, row: usize, on: Option<bool>) {
        match (row, on) {
            (ROW_FGT_AB_SWITCH, Some(on)) => {
                self.set_fly(g, |c| c.sys_ab_switch = on);
                let _ = g.notify(if on { "2-Stage Afterburner: ON (Dry MIL / Wet AB)" } else { "2-Stage Afterburner: OFF (vanilla)" });
            }
            (ROW_FGT_AB_LIVE, Some(on)) => {
                systems::set_afterburner_on(on);
                let _ = g.notify(if on { "Afterburner: WET AB ARMED" } else { "Afterburner: DRY MIL" });
            }
            (ROW_FGT_AB_HOLD, Some(on)) => self.set_fly(g, |c| c.sys_ab_hold = on),
            (ROW_FGT_AB_BOOST, None) => {
                let next = {
                    let cur = self.flyer_cfg().sys_ab_boost;
                    let k = fly::AB_BOOST_STEPS.iter().position(|&v| v == cur).map(|k| k + 1).unwrap_or(0);
                    fly::AB_BOOST_STEPS[k % fly::AB_BOOST_STEPS.len()]
                };
                self.set_fly(g, |c| c.sys_ab_boost = next);
                let _ = g.notify(&format!("Wet AB Thrust Boost: {next}%"));
            }
            (ROW_FGT_MACH_CONE, Some(on)) => {
                self.set_fly(g, |c| c.sys_mach_cone = on);
                let _ = g.notify(if on { "Mach Vapor Cone & Boom: ON" } else { "Mach Vapor Cone & Boom: OFF" });
            }
            (ROW_FGT_MACH_SPEED, None) => {
                let next = {
                    let cur = self.flyer_cfg().sys_mach_speed;
                    let k = fly::MACH_SPEED_STEPS.iter().position(|&v| v == cur).map(|k| k + 1).unwrap_or(0);
                    fly::MACH_SPEED_STEPS[k % fly::MACH_SPEED_STEPS.len()]
                };
                self.set_fly(g, |c| c.sys_mach_speed = next);
                let _ = g.notify(&format!("Mach Cone Speed: {next} m/s"));
            }
            (ROW_FGT_AIRBRAKE_LIVE, Some(on)) => {
                systems::set_airbrake_btn(on);
                let _ = g.notify(if on { "Airbrake: DEPLOYED" } else { "Airbrake: RETRACTED" });
            }
            (ROW_FGT_AIRBRAKE_HOLD, Some(on)) => self.set_fly(g, |c| c.sys_airbrake_hold = on),
            (ROW_FGT_FLAPS_STAGE, None) => {
                let s = systems::cycle_flaps();
                let _ = g.notify(&format!("Flaps: {}", systems::flaps_stage_label(s)));
            }
            (ROW_FGT_GLIM_LIVE, Some(on)) => {
                systems::set_glim_override(on);
                let _ = g.notify(if on { "G-Limiter: OVERRIDE (FBW OFF)" } else { "G-Limiter: NORMAL (FBW ON)" });
            }
            (ROW_FGT_GLIM_HOLD, Some(on)) => self.set_fly(g, |c| c.sys_glim_hold = on),
            (ROW_FGT_OVERG_BREAK, Some(on)) => {
                self.set_fly(g, |c| c.sys_overg_break = on);
                let _ = g.notify(if on { "Airframe Over-G Breakup: ON" } else { "Airframe Over-G Breakup: OFF" });
            }
            (ROW_FGT_OVERG_LIMIT, None) => {
                let next = {
                    let cur = self.flyer_cfg().sys_overg_limit;
                    let k = fly::OVERG_LIMIT_STEPS.iter().position(|&v| v == cur).map(|k| k + 1).unwrap_or(0);
                    fly::OVERG_LIMIT_STEPS[k % fly::OVERG_LIMIT_STEPS.len()]
                };
                self.set_fly(g, |c| c.sys_overg_limit = next);
                let _ = g.notify(&format!("Over-G Limit: {:.1} G", next as f32 / 10.0));
            }
            (ROW_FGT_OVERG_SECS, None) => {
                let next = {
                    let cur = self.flyer_cfg().sys_overg_secs;
                    let k = fly::OVERG_SECS_STEPS.iter().position(|&v| v == cur).map(|k| k + 1).unwrap_or(0);
                    fly::OVERG_SECS_STEPS[k % fly::OVERG_SECS_STEPS.len()]
                };
                self.set_fly(g, |c| c.sys_overg_secs = next);
                let _ = g.notify(&format!("Over-G Hold Time: {:.1} s", next as f32 / 10.0));
            }
            (ROW_FGT_NO_WPN_ZOOM, Some(on)) => {
                self.set_fly(g, |c| c.sys_no_wpn_zoom = on);
                let _ = g.notify(if on { "No Weapon Camera Zoom: ON" } else { "No Weapon Camera Zoom: OFF" });
            }
            _ => {}
        }
        Self::refresh(menu, self.build_sys_fighter());
    }

    fn sys_airliner_event(&mut self, g: &Game<'_>, menu: &mut Menu, row: usize, on: Option<bool>) {
        match (row, on) {
            (ROW_AIR_ENG_MASTER, Some(on)) => {
                systems::set_engine_master_off(!on, false);
                let _ = g.notify(if on { "Engine Master: ON (starting)" } else { "Engine Master: OFF" });
            }
            (ROW_AIR_COLD_START, Some(on)) => {
                self.set_fly(g, |c| c.sys_cold_start = on);
                let _ = g.notify(if on { "Manual Engine Cold Start: ON" } else { "Manual Engine Cold Start: OFF" });
            }
            (ROW_AIR_SPLIT_THR, Some(on)) => {
                self.set_fly(g, |c| c.throttle_combined = on);
                let _ = g.notify(if on {
                    "Throttle Levers: Combined (locked)"
                } else {
                    "Throttle Levers: Split (Left & Right independent)"
                });
            }
            (ROW_AIR_REV_LIVE, Some(on)) => {
                systems::set_rev_thrust(on);
                let _ = g.notify(if on { "Thrust Reversers: ENGAGED" } else { "Thrust Reversers: STOWED" });
            }
            (ROW_AIR_REV_HOLD, Some(on)) => self.set_fly(g, |c| c.sys_rev_hold = on),
            (ROW_AIR_TAXI_REV, Some(on)) => {
                systems::set_taxi_rev(on);
                let _ = g.notify(if on {
                    "Plane Taxi Reverse Gear: ENGAGED"
                } else {
                    "Plane Taxi Reverse Gear: OFF"
                });
            }
            (ROW_AIR_ENG1, Some(on)) => systems::set_engine_off(0, !on),
            (ROW_AIR_ENG2, Some(on)) => systems::set_engine_off(1, !on),
            (ROW_AIR_ENG3, Some(on)) => systems::set_engine_off(2, !on),
            (ROW_AIR_ENG4, Some(on)) => systems::set_engine_off(3, !on),
            _ => {}
        }
        Self::refresh(menu, self.build_sys_airliner());
    }

    fn sys_heli_event(&mut self, g: &Game<'_>, menu: &mut Menu, row: usize, on: Option<bool>) {
        match (row, on) {
            (ROW_HELI_MODE, None) => {
                let next_manual = !self.flyer_cfg().heli_is_manual();
                self.set_fly(g, |c| c.set_heli_flight_mode(next_manual));
                systems::set_heli_gov_off(next_manual);
                let _ = g.notify(if next_manual {
                    "Heli Mode: MANUAL (Realistic - Hover Off, Manual RPM, Cold Start)"
                } else {
                    "Heli Mode: HOVER (Easy - Centre Hover, Auto Governor)"
                });
                Self::refresh(menu, self.build_sys_heli());
                return;
            }
            (ROW_HELI_TUTORIAL, None) => {
                menu.push(self.build_heli_tutorial());
                return;
            }
            (ROW_HELI_CENTRE, Some(on)) => {
                self.set_fly(g, |c| c.heli_centre = on);
                let _ = g.notify(if on { "Heli Centre Hover: ON (Easy)" } else { "Heli Centre Hover: OFF (Manual Collective)" });
            }
            (ROW_HELI_GOV, Some(on)) => {
                self.set_fly(g, |c| c.sys_heli_gov_off = on);
                systems::set_heli_gov_off(on);
                let _ = g.notify(if on { "Heli Rotor Governor: OFF (Manual RPM)" } else { "Heli Rotor Governor: AUTO" });
            }
            (ROW_HELI_RPM, None) => {
                let pct = systems::cycle_heli_rpm_pct();
                let _ = g.notify(&format!("Heli Manual Rotor RPM: {pct}%"));
            }
            (ROW_HELI_TAIL_AUTH, None) => {
                let next = {
                    let cur = self.flyer_cfg().sys_heli_tail_auth;
                    let k = fly::TAIL_AUTH_STEPS.iter().position(|&v| v == cur).map(|k| k + 1).unwrap_or(0);
                    fly::TAIL_AUTH_STEPS[k % fly::TAIL_AUTH_STEPS.len()]
                };
                self.set_fly(g, |c| c.sys_heli_tail_auth = next);
                let _ = g.notify(&format!("Heli Tail-Rotor Authority: {next}%"));
            }
            (ROW_HELI_TAIL_CUT, Some(on)) => {
                systems::set_heli_tail_cut(on);
                let _ = g.notify(if on { "Tail Rotor: FAILED (Cut)" } else { "Tail Rotor: RESTORED" });
            }
            (ROW_HELI_ENG_MASTER, Some(on)) => {
                systems::set_engine_master_off(!on, false);
                let _ = g.notify(if on { "Engine Master: ON (spooling rotors)" } else { "Engine Master: OFF" });
            }
            (ROW_HELI_COLD_START, Some(on)) => {
                self.set_fly(g, |c| c.sys_cold_start = on);
                let _ = g.notify(if on { "Manual Engine Cold Start: ON" } else { "Manual Engine Cold Start: OFF" });
            }
            _ => {}
        }
        Self::refresh(menu, self.build_sys_heli());
    }

    fn sys_combat_event(&mut self, g: &Game<'_>, menu: &mut Menu, row: usize, on: Option<bool>) {
        match (row, on) {
            (ROW_CMB_FLARES_NOW, None) => {
                if systems::deploy_flares(g.now_ms()) {
                    let _ = g.notify("Countermeasures: IR FLARES!");
                } else {
                    let _ = g.notify("Flares on cooldown or not in aircraft");
                }
            }
            (ROW_CMB_CHAFF_NOW, None) => {
                if systems::deploy_chaff(g.now_ms()) {
                    let _ = g.notify("Countermeasures: CHAFF!");
                } else {
                    let _ = g.notify("Chaff on cooldown or not in aircraft");
                }
            }
            (ROW_CMB_CM_ALL, Some(on)) => self.set_fly(g, |c| c.sys_cm_all_aircraft = on),
            (ROW_CMB_DS_HAPTICS, Some(on)) => {
                self.set_fly(g, |c| c.sys_ds_haptics = on);
                let _ = g.notify(if on { "DualSense Flight Haptics: ON" } else { "DualSense Flight Haptics: OFF" });
            }
            _ => {}
        }
        Self::refresh(menu, self.build_sys_combat());
    }

    fn build_axis(&self) -> Page {
        let f = self.open_axis;
        let c = self.flyer_cfg();
        let a = c.axes[f as usize];
        let now_in = {
            let devs = hid::snapshot();
            a.src.and_then(|s| fly::axis_value_for(&c, &devs, s))
        };
        let out = match f {
            Func::Throttle if flyloop::craft() == Some(fly::Craft::Heli) && c.heli_centre => {
                now_in.map(|v| fly::shape_centred(v, &a))
            }
            f if f.is_lever() => now_in.map(|v| fly::shape_lever(v, &a)),
            _ => now_in.map(|v| fly::shape_centred(v, &a)),
        };
        let pct = |v: Option<f32>| v.map(|v| format!("{:+.0}", v * 100.0)).unwrap_or_else(|| String::from("--"));
        let learn = match self.learning(LearnFor::Axis(f)) {
            Some(_) => String::from("move it now..."),
            None => a.src.map(|s| s.label_for(c.throttle_combined)).unwrap_or_else(|| String::from("none")),
        };
        Page::new(
            PAGE_AXIS,
            f.name(),
            vec![
                Row::action("Axis (Learn)").detail(learn).description(
                    "Pick, then move the control you want for this all the way within 8 s",
                ),
                Row::toggle("Invert", a.invert).description(match f {
                    Func::Throttle | Func::ThrottleRight => "On: lever forward = full power (the X-56 needs this)",
                    _ => "Reverses the direction",
                }),
                Row::action("Deadzone").detail(format!("{}%", a.deadzone)).description(match f {
                    f if f.is_lever() => "Travel ignored at the idle/retracted end (helicopter: around the middle)",
                    _ => "Travel ignored around the centre",
                }),
                Row::action("Response").detail(fly::CURVES[a.curve as usize].0).description(
                    "Softer: finer control near the centre, still full at the end",
                ),
                Row::action("Sensitivity").detail(format!("{}%", a.sens)).description(
                    "Scales what the game gets; above 100% full deflection comes before the end of the travel",
                ),
                Row::action("Live").detail(format!("{} -> {}", pct(now_in), pct(out))).description(
                    "What the axis reads now and what the game gets (-- = no value yet: move it)",
                ),
                Row::action("Unbind").description("No axis for this; the game's own controls stay"),
            ],
        )
    }

    fn build_buttons(&self) -> Page {
        let c = self.flyer_cfg();
        let mut rows: Vec<Row> = PAD_TARGETS
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let detail = if self.learning(LearnFor::Button(i)).is_some() {
                    String::from("press it...")
                } else {
                    c.buttons[i].map(|b| b.label()).unwrap_or_else(|| String::from("none"))
                };
                Row::action(t.name).detail(detail).description(format!(
                    "{}. Pick, then press a HOTAS button or hat within 8 s (same again unbinds)",
                    t.hint
                ))
            })
            .collect();
        for a in MOD_ACTIONS {
            let detail = if self.learning(LearnFor::ModAction(a)).is_some() {
                String::from("press it...")
            } else {
                c.mod_buttons[a as usize].map(|b| b.label()).unwrap_or_else(|| String::from("none"))
            };
            rows.push(Row::action(a.name()).detail(detail).description(format!(
                "{}. Pick, then press a HOTAS button (same again unbinds)",
                a.hint()
            )));
        }
        Page::new(PAGE_BUTTONS, "HOTAS Buttons", rows)
    }

    fn fly_event(&mut self, g: &Game<'_>, menu: &mut Menu, row: usize, on: Option<bool>) {
        match (row, on) {
            (ROW_FLY_ON, Some(on)) => {
                self.set_fly(g, |c| c.enabled = on);
                let _ = g.notify(if on { "Fly with HOTAS: ON" } else { "Fly with HOTAS: OFF" });
            }
            (ROW_FLY_HELI_CENTRE, Some(on)) => self.set_fly(g, |c| c.heli_centre = on),
            (ROW_FLY_THROTTLE_COMBINED, Some(on)) => {
                self.set_fly(g, |c| c.throttle_combined = on);
                let _ = g.notify(if on {
                    "X-56 Throttle: Combined (locked)"
                } else {
                    "X-56 Throttle: Split (Left & Right independent)"
                });
            }
            (ROW_FLY_CAM_FOLLOW, Some(on)) => {
                self.set_fly(g, |c| c.cam_follow = on);
                let _ = g.notify(if on {
                    "HOTAS Follow Camera: ON (auto-recenter)"
                } else {
                    "HOTAS Follow Camera: OFF (free orbit)"
                });
            }
            (ROW_FLY_AXES, None) => menu.push(self.build_axes()),
            (ROW_FLY_BUTTONS, None) => menu.push(self.build_buttons()),
            (ROW_FLY_CHECK, None) => {
                hotas::log_devices();
                menu.push(Page::new(PAGE_HOTAS, "HOTAS Check", Self::hotas_rows()));
            }
            (ROW_FLY_RESET, None) => {
                self.set_fly(g, |c| {
                    let enabled = c.enabled;
                    *c = fly::Config::x56_default();
                    c.enabled = enabled;
                });
                let _ = g.notify("HOTAS: X-56 defaults");
                Self::refresh(menu, self.build_fly(g));
            }
            (ROW_FLY_STATUS, None) => {}
            _ => {}
        }
    }

    fn axis_event(&mut self, g: &Game<'_>, menu: &mut Menu, row: usize, on: Option<bool>) {
        let f = self.open_axis as usize;
        match (row, on) {
            (ROW_AXIS_LEARN, None) => self.start_learn(g, LearnFor::Axis(self.open_axis)),
            (ROW_AXIS_INVERT, Some(on)) => self.set_fly(g, |c| c.axes[f].invert = on),
            (ROW_AXIS_DEADZONE, None) => self.set_fly(g, |c| {
                let k = fly::DEADZONES.iter().position(|&d| d == c.axes[f].deadzone).map(|k| k + 1).unwrap_or(0);
                c.axes[f].deadzone = fly::DEADZONES[k % fly::DEADZONES.len()];
            }),
            (ROW_AXIS_CURVE, None) => {
                self.set_fly(g, |c| c.axes[f].curve = (c.axes[f].curve + 1) % fly::CURVES.len() as u8)
            }
            (ROW_AXIS_SENS, None) => self.set_fly(g, |c| {
                let k = fly::SENSITIVITIES.iter().position(|&v| v == c.axes[f].sens).map(|k| k + 1).unwrap_or(0);
                c.axes[f].sens = fly::SENSITIVITIES[k % fly::SENSITIVITIES.len()];
            }),
            (ROW_AXIS_CLEAR, None) => self.set_fly(g, |c| c.axes[f].src = None),
            _ => {}
        }
        Self::refresh(menu, self.build_axis());
    }

    fn start_learn(&mut self, g: &Game<'_>, what: LearnFor) {
        if !hid::available() {
            let _ = g.notify("HID is not available on this PC");
            return;
        }
        hid::set_keep_open(true);
        hid::ensure_open();
        let devs = if flyloop::reader_running() { hid::snapshot() } else { hid::poll() };
        let start = (!devs.is_empty()).then_some(devs);
        self.learn = Some((what, g.now_ms() + LEARN_MS, start));
        let _ = g.help_text(
            match what {
                LearnFor::Axis(_) => "Move the HOTAS control you want, all the way",
                LearnFor::Button(_) | LearnFor::ModAction(_) => "Press the HOTAS button or hat direction you want",
            },
            LEARN_MS as u32,
        );
    }

    fn learn_tick(&mut self, g: &Game<'_>, menu: &mut Menu, now: u64) {
        let Some((what, until, start)) = self.learn.take() else { return };
        let devs = if flyloop::reader_running() { hid::snapshot() } else { hid::poll() };
        let mut done = |me: &mut Self| {
            let enabled = me.flyer_cfg().enabled;
            if !enabled {
                hid::set_keep_open(false);
            }
            let _ = g.clear_help_text();
            let p = match menu.page().map(|p| p.id) {
                Some(PAGE_AXIS) => me.build_axis(),
                Some(PAGE_AXES) => me.build_axes(),
                _ => me.build_buttons(),
            };
            Self::refresh(menu, p);
        };
        if devs.is_empty() {
            // The reader thread had the devices this time.
            if now < until {
                self.learn = Some((what, until, start));
            } else {
                done(self);
            }
            return;
        }
        let Some(start) = start else {
            self.learn = Some((what, until, Some(devs)));
            return;
        };
        match what {
            LearnFor::Axis(f) => {
                if let Some(mut src) = fly::moved_axis(&start, &devs) {
                    let combined = self.flyer_cfg().throttle_combined;
                    if combined && src.is_x56_throttle_lever() {
                        src.usage = 0x30;
                    }
                    self.set_fly(g, |c| c.axes[f as usize].src = Some(src));
                    let _ = g.notify(&format!("{}: {}", f.name(), src.label_for(combined)));
                    done(self);
                    return;
                }
            }
            LearnFor::Button(i) => {
                if let Some(b) = fly::new_button(&start, &devs) {
                    let mut msg = String::new();
                    self.set_fly(g, |c| {
                        if c.buttons[i] == Some(b) {
                            c.buttons[i] = None;
                            msg = format!("{}: unbound", PAD_TARGETS[i].name);
                        } else {
                            c.buttons[i] = Some(b);
                            msg = format!("{} = {}", PAD_TARGETS[i].name, b.label());
                        }
                    });
                    let _ = g.notify(&msg);
                    done(self);
                    return;
                }
            }
            LearnFor::ModAction(act) => {
                if let Some(b) = fly::new_button(&start, &devs) {
                    let mut msg = String::new();
                    self.set_fly(g, |c| {
                        let slot = &mut c.mod_buttons[act as usize];
                        if *slot == Some(b) {
                            *slot = None;
                            msg = format!("{}: unbound", act.name());
                        } else {
                            *slot = Some(b);
                            msg = format!("{} = {}", act.name(), b.label());
                        }
                    });
                    let _ = g.notify(&msg);
                    done(self);
                    return;
                }
            }
        }
        if now < until {
            self.learn = Some((what, until, Some(start)));
        } else {
            let _ = g.notify("Nothing moved: try again");
            done(self);
        }
    }

    /// Changes a setting and saves.
    fn set(&self, g: &Game<'_>, f: impl FnOnce(&mut State)) {
        let mut st = self.state.borrow_mut();
        f(&mut st);
        st.save(g);
    }
}

/// The menu draws a title in a 450 px box (40 px DejaVu Sans Bold) and clips what doesn't fit;
/// 440 px leaves the text field's own margins.
const TITLE_PX: u32 = 440;

/// DejaVu Sans Bold advances for ' '..='~', in font units (2048 per em).
const BOLD_ADVANCE: [u16; 95] = [
    713, 934, 1067, 1716, 1425, 2052, 1786, 627, 936, 936, 1071, 1716, 778, 850, 778, 748,
    1425, 1425, 1425, 1425, 1425, 1425, 1425, 1425, 1425, 1425, 819, 819, 1716, 1716, 1716, 1188,
    2048, 1585, 1561, 1503, 1700, 1399, 1399, 1681, 1714, 762, 762, 1587, 1305, 2038, 1714, 1741,
    1501, 1741, 1577, 1475, 1397, 1663, 1585, 2259, 1579, 1483, 1485, 936, 748, 936, 1716, 1024,
    1024, 1382, 1466, 1214, 1466, 1389, 891, 1466, 1458, 702, 702, 1362, 702, 2134, 1458, 1407,
    1466, 1466, 1010, 1219, 979, 1458, 1335, 1892, 1321, 1335, 1192, 1458, 748, 1458, 1716,
];
/// The width of `…` (and of anything outside ASCII, a safe guess), in font units.
const BOLD_WIDE: u16 = 2048;

/// The width of `s` as a 40 px bold title, in pixels.
fn title_px(s: &str) -> u32 {
    let units: u32 = s
        .chars()
        .map(|c| match c {
            ' '..='~' => BOLD_ADVANCE[c as usize - 0x20] as u32,
            _ => BOLD_WIDE as u32,
        })
        .sum();
    units * 40 / 2048
}

/// `prefix` + `name`, with `name` shortened (and an ellipsis) so the whole fits in a title.
fn short_title(prefix: &str, name: &str) -> String {
    let full = format!("{prefix}{name}");
    if title_px(&full) <= TITLE_PX {
        return full;
    }
    let mut cut: String = name.into();
    while !cut.is_empty() && title_px(&format!("{prefix}{}\u{2026}", cut.trim_end())) > TITLE_PX {
        cut.pop();
    }
    format!("{prefix}{}\u{2026}", cut.trim_end())
}

fn altitude_hint(g: &Game<'_>) -> String {
    let pos = match current_vehicle(g) {
        Some(v) => v.position().ok(),
        None => g.player().ok().and_then(|p| p.position().ok()),
    };
    pos.map(|p| format!("{:.0}m MSL", p.z))
        .unwrap_or_else(|| String::from("--"))
}

impl MenuHandler for ToolsMenu {
    fn open(&mut self, g: &Game<'_>) -> Result<Page> {
        Ok(self.build_main(g))
    }

    fn event(&mut self, g: &Game<'_>, menu: &mut Menu, event: Event) -> Result<()> {
        match event {
            Event::Selected {
                page: PAGE_MAIN,
                row: ROW_FLIGHT,
            } => menu.push(self.build_flight(g)),
            Event::Selected {
                page: PAGE_MAIN,
                row: ROW_SYSTEMS,
            } => menu.push(self.build_systems()),
            Event::Selected {
                page: PAGE_MAIN,
                row: ROW_HANGAR,
            } => {
                let page = self.build_hangar(g);
                menu.push(page);
            }
            Event::Selected {
                page: PAGE_MAIN,
                row: ROW_HOTAS,
            } => {
                menu.push(self.build_fly(g));
            }
            Event::Selected { page: PAGE_SYSTEMS, row } => self.systems_hub_event(g, menu, row),
            Event::Selected { page: PAGE_SYS_FIGHTER, row } => self.sys_fighter_event(g, menu, row, None),
            Event::Toggled { page: PAGE_SYS_FIGHTER, row, on } => self.sys_fighter_event(g, menu, row, Some(on)),
            Event::Selected { page: PAGE_SYS_AIRLINER, row } => self.sys_airliner_event(g, menu, row, None),
            Event::Toggled { page: PAGE_SYS_AIRLINER, row, on } => self.sys_airliner_event(g, menu, row, Some(on)),
            Event::Selected { page: PAGE_SYS_HELI, row } => self.sys_heli_event(g, menu, row, None),
            Event::Toggled { page: PAGE_SYS_HELI, row, on } => self.sys_heli_event(g, menu, row, Some(on)),
            Event::Selected { page: PAGE_SYS_COMBAT, row } => self.sys_combat_event(g, menu, row, None),
            Event::Toggled { page: PAGE_SYS_COMBAT, row, on } => self.sys_combat_event(g, menu, row, Some(on)),
            Event::Selected { page: PAGE_FLY, row } => self.fly_event(g, menu, row, None),
            Event::Toggled { page: PAGE_FLY, row, on } => self.fly_event(g, menu, row, Some(on)),
            Event::Selected { page: PAGE_AXES, row } => {
                if let Some(&f) = FUNCS.get(row) {
                    self.open_axis = f;
                    menu.push(self.build_axis());
                }
            }
            Event::Selected { page: PAGE_AXIS, row } => self.axis_event(g, menu, row, None),
            Event::Toggled { page: PAGE_AXIS, row, on } => self.axis_event(g, menu, row, Some(on)),
            Event::Selected { page: PAGE_BUTTONS, row } => {
                if row < PAD_TARGETS.len() {
                    self.start_learn(g, LearnFor::Button(row));
                    Self::refresh(menu, self.build_buttons());
                } else if let Some(&act) = MOD_ACTIONS.get(row - PAD_TARGETS.len()) {
                    self.start_learn(g, LearnFor::ModAction(act));
                    Self::refresh(menu, self.build_buttons());
                }
            }
            Event::Selected { page: PAGE_HANGAR, row } => self.hangar_event(g, menu, row, None),
            Event::Toggled { page: PAGE_HANGAR, row, on } => {
                self.hangar_event(g, menu, row, Some(on))
            }
            Event::Selected { page: PAGE_OWNED, row } => self.owned_event(g, menu, row),
            Event::Selected { page: PAGE_SPOTS, row } => self.spots_event(g, menu, row),
            Event::Selected { page: PAGE_SPOT, row } => self.spot_event(g, menu, row),
            Event::Selected { page: PAGE_HOTAS, row: ROW_HOTAS_LOG } => {
                // Record first: the devices stay open and are read continuously for a few seconds
                // while every control is moved, then the log has what each one sent.
                let now = g.now_ms();
                if recording_left_ms(now).is_some() {
                    return Ok(());
                }
                if !hid::is_open() {
                    hid::open();
                }
                let until = now + LOG_RECORD_MS;
                RECORD_UNTIL.store(until, core::sync::atomic::Ordering::Relaxed);
                viper::log!("aircraft-tools: Log Devices recording {} s", LOG_RECORD_MS / 1000);
                let _ = g.notify(&format!(
                    "Recording {} s: move every axis, button and hat on each device now",
                    LOG_RECORD_MS / 1000
                ));
                // Timed by the clock, not by timer runs (those come at the game's irregular rate).
                let mut shown = u64::MAX;
                g.every(LOG_POLL_MS, move |g| {
                    if !flyloop::reader_running() {
                        hid::ensure_open();
                        hid::poll();
                    }
                    let now = g.now_ms();
                    if now < until {
                        let secs = (until - now).div_ceil(1000);
                        if secs != shown {
                            shown = secs;
                            RECORD_SECS.store(secs, core::sync::atomic::Ordering::Relaxed);
                            let _ = g.clear_help_text();
                            let _ = g.help_text(&format!("HOTAS recording: {secs} s left. Move every axis, button and hat."), 1500);
                        }
                        return Ok(Flow::Continue);
                    }
                    RECORD_UNTIL.store(0, core::sync::atomic::Ordering::Relaxed);
                    RECORD_SECS.store(0, core::sync::atomic::Ordering::Relaxed);
                    let _ = g.clear_help_text();
                    let n = hotas::log_devices();
                    let _ = g.notify(&format!("Logged {n} device(s) to viper.log"));
                    Ok(Flow::Stop)
                });
            }
            Event::Selected {
                page: PAGE_FLIGHT,
                row,
            } => self.flight_event(g, menu, row, None),
            Event::Toggled {
                page: PAGE_FLIGHT,
                row,
                on,
            } => self.flight_event(g, menu, row, Some(on)),
            _ => {}
        }
        Ok(())
    }

    fn closed(&mut self, g: &Game<'_>) {
        if self.learn.take().is_some() {
            let _ = g.clear_help_text();
            if !self.flyer_cfg().enabled {
                hid::set_keep_open(false);
            }
        }
        if recording_left_ms(g.now_ms()).is_none() {
            hid::close();
        }
    }

    fn tick(&mut self, g: &Game<'_>, menu: &mut Menu) {
        let now = g.now_ms();
        let page = menu.page().map(|p| p.id);
        if self.learn.is_some() {
            self.learn_tick(g, menu, now);
        }
        if matches!(
            page,
            Some(
                PAGE_FLY
                    | PAGE_AXIS
                    | PAGE_AXES
                    | PAGE_BUTTONS
                    | PAGE_SYSTEMS
                    | PAGE_SYS_FIGHTER
                    | PAGE_SYS_AIRLINER
                    | PAGE_SYS_HELI
                    | PAGE_SYS_COMBAT
            )
        ) && now >= self.hotas_due
        {
            self.hotas_due = now + HOTAS_REFRESH_MS;
            let p = match page {
                Some(PAGE_FLY) => self.build_fly(g),
                Some(PAGE_AXIS) => self.build_axis(),
                Some(PAGE_AXES) => self.build_axes(),
                Some(PAGE_SYSTEMS) => self.build_systems(),
                Some(PAGE_SYS_FIGHTER) => self.build_sys_fighter(),
                Some(PAGE_SYS_AIRLINER) => self.build_sys_airliner(),
                Some(PAGE_SYS_HELI) => self.build_sys_heli(),
                Some(PAGE_SYS_COMBAT) => self.build_sys_combat(),
                _ => self.build_buttons(),
            };
            Self::refresh(menu, p);
            return;
        }
        if page != Some(PAGE_HOTAS) {
            // Left the HOTAS page: release the HID devices (no-op when none are open), unless Log
            // Devices is still recording.
            if recording_left_ms(now).is_none() {
                hid::close();
            }
            return;
        }
        if now < self.hotas_due {
            return;
        }
        self.hotas_due = now + HOTAS_REFRESH_MS;
        Self::refresh(menu, Page::new(PAGE_HOTAS, "", Self::hotas_rows()));
    }
}

/// `s` cut to `max` characters, with an ellipsis when cut.
fn short(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return String::from(s);
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out = String::from(out.trim_end());
    out.push('\u{2026}');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_fit_the_title_box() {
        // Measured against the in-game clip: "Weaponized Aircraf" (442 px) fit, "...t" did not.
        assert_eq!(title_px("Weaponized Aircraf"), 441);
        assert!(title_px("Weaponized Aircraft") > TITLE_PX);
        assert_eq!(short_title("", "Buzzard"), "Buzzard");
        for name in ["Buckingham Luxor Deluxe Long", "WWWWWWWWWWWWWWWWWWWW", "Mammatus Kite Variant XL"] {
            let t = short_title("", name);
            assert!(t.ends_with('\u{2026}') && title_px(&t) <= TITLE_PX, "{t}");
        }
        assert_eq!(short("Sea Sparrow", 12), "Sea Sparrow");
        assert_eq!(short("Saitek Pro Flight X-56", 12), "Saitek Pro\u{2026}");
        for t in [
            "My Hangar", "Parking Spots", "Pick a Spot", "HOTAS Check", "HOTAS",
            "HOTAS Axes", "HOTAS Buttons", "Yaw (Rudder)", "Throttle (Left)",
            "Throttle Right", "Camera Orbit X", "Camera Orbit Y",
            "Airbrake Axis", "Flaps Axis", "Heli Rotor RPM", "Flight Systems",
            "Fighter & Aero", "Airliner & Eng", "Heli Flight", "Heli Tutorial", "Countermeasures",
        ] {
            assert!(title_px(t) <= TITLE_PX, "{t}");
        }
        for t in ["Aircraft Tools", "Ceiling & HUD"] {
            assert!(title_px(t) <= TITLE_PX, "{t}");
        }
    }
}
