//! Aircraft Tools (`remove-flight-ceiling`) for GTA VI (VIper).
//!
//! One menu with two sections, each with its own on/off switch:
//! - **Flight Ceiling & Altitude HUD**: lifts the ~850 m aircraft ceiling (lift decay, engine
//!   stall and damage, downward clamp), optional stall-warning muting, a high-altitude lift boost
//!   and a live MSL / AGL / V/S altitude readout.
//! - **Weaponized Aircraft**: spawns military and other aircraft variants from the live vehicle
//!   catalog and installs the game's vehicle custom items (weapons, missiles, turrets) on the
//!   current or nearest aircraft, by slot or all at once.
//! - **My Hangar**: register aircraft as yours, record parking spots (at airstrips, the airport,
//!   helipads) and have each owned aircraft wait on its spot, across restarts.
//! - **HOTAS Check**: live readout of joysticks and throttles (X56 and other HID/DirectInput
//!   devices), read-only for now.
//!
//! Default keys (all rebindable in VIper's Key Bindings tab):
//! - **F10** (`menu`): open the Aircraft Tools menu
//! - **Minus** (`weapons_menu`, the `-` key on the digit row): open the menu straight on the
//!   Weaponized Aircraft section (Shift+F9 in 0.2.1-0.3.0)
//! - `toggle_flight_ceiling`, `toggle_altitude_hud`: unbound by default

#![no_std]

extern crate alloc;

mod flight;
mod hangar;
mod hotas;
mod menu;
mod weapons;

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use viper::catalog::VehicleModel;
use viper::{Game, Key, Mod, TaskId, Vehicle, VehicleCustomItem};

use flight::ClimbBoost;

viper::register!(register);

// Store keys. The flight keys are the ones `remove-flight-ceiling` 0.1.0 used (same store).
const K_FLIGHT_ENABLED: &str = "aircraft_tools.flight_enabled";
const K_WEAPONS_ENABLED: &str = "aircraft_tools.weapons_enabled";
const K_MIGRATED: &str = "aircraft_tools.migrated";
const K_CEILING: &str = "flight_ceiling.enabled";
const K_HUD: &str = "flight_ceiling.hud";
const K_HUD_VEH_ONLY: &str = "flight_ceiling.hud_veh_only";
const K_SILENCE_STALL: &str = "flight_ceiling.silence_stall";
const K_BOOST: &str = "flight_ceiling.boost";
const K_AUTO_EQUIP: &str = "weaponized_aircraft.auto_equip";

/// The absorbed `weaponized-aircraft` mod: its package folder and the store keys it kept there.
const OLD_WEAPONS_PACKAGE: &str = "viper-weaponized-aircraft";
const OLD_WEAPONS_PREFIX: &str = "weaponized_aircraft.";

pub(crate) struct State {
    // Flight Ceiling & Altitude HUD
    flight_enabled: bool,
    ceiling_removed: bool,
    hud_enabled: bool,
    hud_vehicle_only: bool,
    silence_stall: bool,
    climb_boost: ClimbBoost,
    physics_task: Option<TaskId>,
    hud_task: Option<TaskId>,
    last_hud_text: String,
    hud_ticks: u32,
    hud_shown: bool,
    // Weaponized Aircraft
    weapons_enabled: bool,
    auto_equip_all: bool,
    auto_equip_task: Option<TaskId>,
    priority_list: Vec<VehicleModel>,
    other_list: Vec<VehicleModel>,
    unnamed_list: Vec<VehicleModel>,
    slot_list: Vec<u32>,
    open_slot_items: Vec<VehicleCustomItem>,
    // My Hangar
    hangar: hangar::Hangar,
}

impl State {
    fn new() -> Self {
        Self {
            flight_enabled: true,
            ceiling_removed: true,
            hud_enabled: true,
            hud_vehicle_only: true,
            silence_stall: true,
            climb_boost: ClimbBoost::Normal,
            physics_task: None,
            hud_task: None,
            last_hud_text: String::new(),
            hud_ticks: 0,
            hud_shown: false,
            weapons_enabled: true,
            auto_equip_all: false,
            auto_equip_task: None,
            priority_list: Vec::new(),
            other_list: Vec::new(),
            unnamed_list: Vec::new(),
            slot_list: Vec::new(),
            open_slot_items: Vec::new(),
            hangar: hangar::Hangar::new(),
        }
    }

    fn load(&mut self, g: &Game<'_>) {
        let s = g.store();
        self.flight_enabled = s.get_bool(K_FLIGHT_ENABLED).unwrap_or(true);
        self.weapons_enabled = s.get_bool(K_WEAPONS_ENABLED).unwrap_or(true);
        self.ceiling_removed = s.get_bool(K_CEILING).unwrap_or(true);
        self.hud_enabled = s.get_bool(K_HUD).unwrap_or(true);
        self.hud_vehicle_only = s.get_bool(K_HUD_VEH_ONLY).unwrap_or(true);
        self.silence_stall = s.get_bool(K_SILENCE_STALL).unwrap_or(true);
        self.climb_boost = ClimbBoost::from_i64(s.get_i64(K_BOOST).unwrap_or(0));
        self.auto_equip_all = s.get_bool(K_AUTO_EQUIP).unwrap_or(false);
        self.hangar.load(g);
    }

    fn save(&self, g: &Game<'_>) {
        let s = g.store();
        let _ = s.set(K_FLIGHT_ENABLED, self.flight_enabled);
        let _ = s.set(K_WEAPONS_ENABLED, self.weapons_enabled);
        let _ = s.set(K_CEILING, self.ceiling_removed);
        let _ = s.set(K_HUD, self.hud_enabled);
        let _ = s.set(K_HUD_VEH_ONLY, self.hud_vehicle_only);
        let _ = s.set(K_SILENCE_STALL, self.silence_stall);
        let _ = s.set(K_BOOST, self.climb_boost as i64);
        let _ = s.set(K_AUTO_EQUIP, self.auto_equip_all);
        let _ = s.set(hangar::K_ENABLED, self.hangar.enabled);
        let _ = s.set(hangar::K_BLIPS, self.hangar.blips_on);
    }
}

/// The vehicle the player is in.
pub(crate) fn current_vehicle<'g>(g: &'g Game<'_>) -> Option<Vehicle<'g>> {
    // `Ped::vehicle` borrows the player; going through the handle gives one tied to `g`.
    let h = g.player().ok()?.vehicle().ok()??.handle().ok()?;
    g.vehicle_from_handle(h)
}

// ---------------------------------------------------------------------------
// Settings migration from the absorbed `weaponized-aircraft` mod
// ---------------------------------------------------------------------------

/// Undoes the store file's escapes (`\\`, `\t`, `\n`, `\r`).
fn unescape(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match it.next()? {
            '\\' => '\\',
            't' => '\t',
            'n' => '\n',
            'r' => '\r',
            _ => return None,
        });
    }
    Some(out)
}

/// Once: copies the `weaponized-aircraft` mod's saved settings into this mod's store. The
/// `remove-flight-ceiling` settings need nothing: this is the same mod and keeps its store.
fn migrate(g: &Game<'_>) {
    let store = g.store();
    if store.get(K_MIGRATED).is_some() {
        return;
    }
    let mut copied = 0usize;
    if let Ok(text) = g.read_other_mod_text(OLD_WEAPONS_PACKAGE, viper::storage::STORE_FILE) {
        for line in text.lines() {
            let line = line.trim_end_matches('\r');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line
                .split_once('\t')
                .and_then(|(k, v)| Some((unescape(k)?, unescape(v)?)))
            else {
                continue;
            };
            if k.starts_with(OLD_WEAPONS_PREFIX)
                && store.get(&k).is_none()
                && store.set(&k, &v).is_ok()
            {
                copied += 1;
            }
        }
    }
    let _ = store.set(K_MIGRATED, 1);
    viper::log!("aircraft-tools: migrated {copied} setting(s) from weaponized-aircraft");
}

// ---------------------------------------------------------------------------
// Registration
// ---------------------------------------------------------------------------

fn toggle_feature(
    g: &Game<'_>,
    state: &Rc<RefCell<State>>,
    flip: impl FnOnce(&mut State) -> bool,
    on_msg: &str,
    off_msg: &str,
) -> viper::Result<()> {
    if !state.borrow().flight_enabled {
        return g.notify(
            "Flight Ceiling & Altitude HUD is off. Turn it on in the Aircraft Tools menu.",
        );
    }
    let on = {
        let mut st = state.borrow_mut();
        let on = flip(&mut st);
        st.save(g);
        on
    };
    flight::sync_tasks(g, state);
    g.notify(if on { on_msg } else { off_msg })
}

fn register(m: &mut Mod) {
    m.author("VIper").description(
        "Aircraft Tools: no flight ceiling, altitude HUD, weaponized aircraft, owned aircraft and parking spots.",
    );

    let state = Rc::new(RefCell::new(State::new()));

    let s_start = Rc::clone(&state);
    m.on_start(move |g| {
        migrate(g);
        s_start.borrow_mut().load(g);
        flight::sync_tasks(g, &s_start);
        hangar::refresh_blips(g, &s_start);
        hangar::sync_task(g, &s_start);
        viper::log!("aircraft-tools v{} ready", env!("CARGO_PKG_VERSION"));
        Ok(())
    });

    let s_unload = Rc::clone(&state);
    m.on_unload(move |g| {
        hangar::shutdown(g, &s_unload);
        let tasks = {
            let mut st = s_unload.borrow_mut();
            flight::hide_hud(g, &mut st);
            [
                st.physics_task.take(),
                st.hud_task.take(),
                st.auto_equip_task.take(),
            ]
        };
        for id in tasks.into_iter().flatten() {
            g.cancel(id);
        }
        flight::restore_stall_warning(g);
        Ok(())
    });

    let s_toggle = Rc::clone(&state);
    m.action("toggle_flight_ceiling", Key::None, move |g| {
        toggle_feature(
            g,
            &s_toggle,
            |st| {
                st.ceiling_removed = !st.ceiling_removed;
                st.ceiling_removed
            },
            "Flight Ceiling: REMOVED",
            "Flight Ceiling: VANILLA",
        )
    });

    let s_hud = Rc::clone(&state);
    m.action("toggle_altitude_hud", Key::None, move |g| {
        toggle_feature(
            g,
            &s_hud,
            |st| {
                st.hud_enabled = !st.hud_enabled;
                st.hud_enabled
            },
            "Altitude HUD: ON",
            "Altitude HUD: OFF",
        )
    });

    // One menu. F10 (`menu`, the key `remove-flight-ceiling` always used) opens it at the top;
    // Minus (`weapons_menu`; the old `weaponized-aircraft` menu key carries over to it) opens it on
    // the weapons section. Not a bare F key (the launcher hands out F5-F12 as other mods' menus)
    // and no Ctrl / Shift / Alt chord: Keyboard and Mouse Settings binds Shift to sprint, so the
    // earlier Shift+F9 also sprinted. This mod never wrote that key into its settings file, so a
    // key there is the player's (or carried over) and stays.
    m.menu(
        Key::F10,
        menu::ToolsMenu::new(Rc::clone(&state), menu::Root::Main),
    );
    m.named_menu(
        "weapons_menu",
        Key::Minus,
        menu::ToolsMenu::new(state, menu::Root::Weapons),
    );
}
