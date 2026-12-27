//! Aircraft Tools (`remove-flight-ceiling`) for GTA VI (VIper).
//!
//! One menu with three sections, each with its own on/off switch:
//! - **Flight Ceiling & Altitude HUD**: lifts the ~850 m aircraft ceiling (lift decay, engine
//!   stall and damage, downward clamp), optional stall-warning muting, a high-altitude lift boost
//!   and a live MSL / AGL / V/S altitude readout.
//! - **My Hangar**: register aircraft as yours, record parking spots (at airstrips, the airport,
//!   helipads) and have each owned aircraft wait on its spot, across restarts.
//! - **HOTAS Check**: live readout of joysticks and throttles (X56 and other HID/DirectInput
//!   devices) through winmm or straight from HID ([`hid`]), read-only for now.
//!
//! Default keys (all rebindable in VIper's Key Bindings tab):
//! - **F10** (`menu`): open the Aircraft Tools menu
//! - `toggle_flight_ceiling`, `toggle_altitude_hud`: unbound by default
//!
//! The Weaponized Aircraft section (and its `weapons_menu` key, Minus) was removed in 0.4.0 at
//! its requester's request; [`drop_weapon_settings`] clears what it left in the store.

#![no_std]

extern crate alloc;

mod flight;
mod fly;
mod flyloop;
mod hangar;
mod hid;
mod hotas;
mod hud_panel;
mod inject;
mod menu;
mod presses;
mod systems;

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use viper::{Game, Key, Mod, TaskId, Vehicle};

use flight::ClimbBoost;

viper::register!(register);

// Store keys. The flight keys are the ones `remove-flight-ceiling` 0.1.0 used (same store).
const K_FLIGHT_ENABLED: &str = "aircraft_tools.flight_enabled";
const K_CEILING: &str = "flight_ceiling.enabled";
const K_HUD: &str = "flight_ceiling.hud";
const K_HUD_POS: &str = "flight_ceiling.hud_pos";
const K_HUD_VEH_ONLY: &str = "flight_ceiling.hud_veh_only";
const K_SILENCE_STALL: &str = "flight_ceiling.silence_stall";
const K_BOOST: &str = "flight_ceiling.boost";

/// Settings of the removed Weaponized Aircraft section (0.2.0-0.3.2): its on/off switch, the
/// marker of the one-time copy from the old `weaponized-aircraft` mod, and every key that copy
/// brought over (`weaponized_aircraft.*`, auto-equip among them).
const OLD_WEAPON_KEYS: &[&str] = &["aircraft_tools.weapons_enabled", "aircraft_tools.migrated"];
const OLD_WEAPONS_PREFIX: &str = "weaponized_aircraft.";

/// Flat `[mod]` settings captured from `mods/viper_remove_flight_ceiling.toml` at registration
/// time (written by the VIper Launcher custom UI `viper_remove_flight_ceiling.ui.html`).
#[derive(Clone, Default)]
struct LauncherSettings {
    ui_rev: Option<String>,
    flight_enabled: Option<bool>,
    ceiling_removed: Option<bool>,
    hud_enabled: Option<bool>,
    hud_pos: Option<i64>,
    hud_vehicle_only: Option<bool>,
    silence_stall: Option<bool>,
    hotas_entries: Vec<(String, String)>,
}

impl LauncherSettings {
    fn from_mod(m: &mut Mod) -> Self {
        let ui_rev = m.setting("hotas_ui_rev").map(String::from);
        let flight_enabled = m.setting_bool("flight_enabled");
        let ceiling_removed = m.setting_bool("ceiling_removed");
        let hud_enabled = m.setting_bool("hud_enabled");
        let hud_pos = m.setting("hud_pos").and_then(|v| v.trim().parse::<i64>().ok());
        let hud_vehicle_only = m.setting_bool("hud_vehicle_only");
        let silence_stall = m.setting_bool("silence_stall");
        let mut hotas_entries = Vec::new();
        for k in fly::Config::launcher_keys() {
            if let Some(v) = m.setting(&k) {
                hotas_entries.push((k, String::from(v)));
            }
        }
        Self {
            ui_rev,
            flight_enabled,
            ceiling_removed,
            hud_enabled,
            hud_pos,
            hud_vehicle_only,
            silence_stall,
            hotas_entries,
        }
    }

    fn has_any(&self) -> bool {
        self.ui_rev.is_some()
            || self.flight_enabled.is_some()
            || self.ceiling_removed.is_some()
            || self.hud_enabled.is_some()
            || self.hud_pos.is_some()
            || self.hud_vehicle_only.is_some()
            || self.silence_stall.is_some()
            || !self.hotas_entries.is_empty()
    }

    fn get_hotas(&self, key: &str) -> Option<String> {
        self.hotas_entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    }
}

pub(crate) struct State {
    // Flight Ceiling & Altitude HUD
    flight_enabled: bool,
    ceiling_removed: bool,
    hud_enabled: bool,
    hud_pos: hud_panel::HudPos,
    hud_vehicle_only: bool,
    silence_stall: bool,
    climb_boost: ClimbBoost,
    physics_task: Option<TaskId>,
    hud_task: Option<TaskId>,
    last_hud_text: String,
    hud_shown: bool,
    // My Hangar
    hangar: hangar::Hangar,
    // HOTAS Flight (its own cell: the flight timer borrows it on its own)
    pub(crate) flyer: Rc<RefCell<flyloop::Flyer>>,
}

impl State {
    fn new() -> Self {
        Self {
            flight_enabled: true,
            ceiling_removed: true,
            hud_enabled: true,
            hud_pos: hud_panel::HudPos::BottomRight,
            hud_vehicle_only: true,
            silence_stall: true,
            climb_boost: ClimbBoost::Normal,
            physics_task: None,
            hud_task: None,
            last_hud_text: String::new(),
            hud_shown: false,
            hangar: hangar::Hangar::new(),
            flyer: Rc::new(RefCell::new(flyloop::Flyer::new(fly::Config::x56_default()))),
        }
    }

    fn load(&mut self, g: &Game<'_>, launcher: &LauncherSettings) {
        let s = g.store();
        self.flight_enabled = s.get_bool(K_FLIGHT_ENABLED).unwrap_or(true);
        self.ceiling_removed = s.get_bool(K_CEILING).unwrap_or(true);
        self.hud_enabled = s.get_bool(K_HUD).unwrap_or(true);
        self.hud_pos = hud_panel::HudPos::from_i64(s.get_i64(K_HUD_POS).unwrap_or(0));
        self.hud_vehicle_only = s.get_bool(K_HUD_VEH_ONLY).unwrap_or(true);
        self.silence_stall = s.get_bool(K_SILENCE_STALL).unwrap_or(true);
        self.climb_boost = ClimbBoost::from_i64(s.get_i64(K_BOOST).unwrap_or(0));
        self.hangar.load(g);
        self.flyer.borrow_mut().cfg = fly::Config::load(|k| s.get(k));

        // Apply settings saved from the VIper Launcher custom UI whenever its revision is newer
        // than what was last synced to store.txt (or on first run before store.txt has HOTAS keys).
        let stored_hotas_enabled = s.get_bool(fly::K_ENABLED).unwrap_or(false);
        let stored_rev = s.get(fly::K_UI_REV);
        let apply_launcher = match launcher.ui_rev.as_deref() {
            Some(rev) => stored_rev.as_deref() != Some(rev),
            None => launcher.has_any() && s.get(fly::K_ENABLED).is_none(),
        };
        if apply_launcher {
            if let Some(v) = launcher.flight_enabled {
                self.flight_enabled = v;
            }
            if let Some(v) = launcher.ceiling_removed {
                self.ceiling_removed = v;
            }
            if let Some(v) = launcher.hud_enabled {
                self.hud_enabled = v;
            }
            if let Some(v) = launcher.hud_pos {
                self.hud_pos = hud_panel::HudPos::from_i64(v);
            }
            if let Some(v) = launcher.hud_vehicle_only {
                self.hud_vehicle_only = v;
            }
            if let Some(v) = launcher.silence_stall {
                self.silence_stall = v;
            }
            self.flyer
                .borrow_mut()
                .cfg
                .apply_launcher_overrides(|k| launcher.get_hotas(k));
            // Never let a stale default `hotas_fly=false` in viper.toml deactivate a pilot's
            // already-enabled in-game `Fly with HOTAS` toggle across hot-reloads / pause transitions.
            if stored_hotas_enabled && !self.flyer.borrow().cfg.enabled {
                self.flyer.borrow_mut().cfg.enabled = true;
            }
            if let Some(rev) = launcher.ui_rev.as_deref() {
                let _ = s.set(fly::K_UI_REV, rev);
            }
            self.save_store(g);
            viper::log!(
                "aircraft-tools: applied launcher settings from viper.toml (rev {}, hotas_fly={})",
                launcher.ui_rev.as_deref().unwrap_or("initial"),
                self.flyer.borrow().cfg.enabled
            );
        }
    }

    fn save_store(&self, g: &Game<'_>) {
        let s = g.store();
        let _ = s.set(K_FLIGHT_ENABLED, self.flight_enabled);
        let _ = s.set(K_CEILING, self.ceiling_removed);
        let _ = s.set(K_HUD, self.hud_enabled);
        let _ = s.set(K_HUD_POS, self.hud_pos as i64);
        let _ = s.set(K_HUD_VEH_ONLY, self.hud_vehicle_only);
        let _ = s.set(K_SILENCE_STALL, self.silence_stall);
        let _ = s.set(K_BOOST, self.climb_boost as i64);
        let _ = s.set(hangar::K_ENABLED, self.hangar.enabled);
        let _ = s.set(hangar::K_BLIPS, self.hangar.blips_on);
        let _ = s.set(hangar::K_AUTO_GET_IN, self.hangar.auto_get_in);
        let cfg = self.flyer.borrow().cfg.clone();
        for (k, v) in cfg.entries() {
            let _ = s.set(&k, v);
        }
    }

    fn save(&self, g: &Game<'_>) {
        self.save_store(g);
        let cfg = self.flyer.borrow().cfg.clone();
        flyloop::publish_config(&cfg);
        flyloop::apply_enabled(&cfg);
    }
}

/// The vehicle the player is in.
pub(crate) fn current_vehicle<'g>(g: &'g Game<'_>) -> Option<Vehicle<'g>> {
    // `Ped::vehicle` borrows the player; going through the handle gives one tied to `g`.
    let h = g.player().ok()?.vehicle().ok()??.handle().ok()?;
    g.vehicle_from_handle(h)
}

/// The player's current vehicle, or the nearest vehicle within 35 m.
pub(crate) fn with_target_vehicle<R>(g: &Game<'_>, f: impl FnOnce(&Vehicle<'_>) -> R) -> Option<R> {
    if let Some(v) = current_vehicle(g) {
        return Some(f(&v));
    }
    let pos = g.player().ok()?.position().ok()?;
    let mut best: Option<(f32, Vehicle<'_>)> = None;
    for v in g.vehicles() {
        if let Ok(vp) = v.position() {
            let d = vp.distance(pos);
            if d <= TARGET_RANGE_M && best.as_ref().is_none_or(|(bd, _)| d < *bd) {
                best = Some((d, v));
            }
        }
    }
    best.map(|(_, v)| f(&v))
}

/// How far away a parked aircraft can be and still count as the target.
const TARGET_RANGE_M: f32 = 35.0;

// ---------------------------------------------------------------------------
// Cleanup after the Weaponized Aircraft removal (0.4.0)
// ---------------------------------------------------------------------------

/// Whether `key` is a setting of the removed Weaponized Aircraft section.
fn is_old_weapon_key(key: &str) -> bool {
    key.starts_with(OLD_WEAPONS_PREFIX) || OLD_WEAPON_KEYS.contains(&key)
}

/// Removes the Weaponized Aircraft settings from the store. Nothing reads them any more; this
/// only keeps the settings file tidy. Saved hangar loadouts are dropped by [`hangar`] on load.
fn drop_weapon_settings(g: &Game<'_>) {
    let store = g.store();
    let removed = store
        .keys()
        .into_iter()
        .filter(|k| is_old_weapon_key(k))
        .filter(|k| store.remove(k))
        .count();
    if removed > 0 {
        viper::log!("aircraft-tools: removed {removed} Weaponized Aircraft setting(s)");
    }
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
        "Aircraft Tools: no flight ceiling, altitude HUD, owned aircraft with parking spots, HOTAS check.",
    );

    let launcher = LauncherSettings::from_mod(m);
    let state = Rc::new(RefCell::new(State::new()));

    let s_start = Rc::clone(&state);
    m.on_start(move |g| {
        drop_weapon_settings(g);
        s_start.borrow_mut().load(g, &launcher);
        flight::sync_tasks(g, &s_start);
        hangar::refresh_blips(g, &s_start);
        hangar::sync_task(g, &s_start);
        let flyer = Rc::clone(&s_start.borrow().flyer);
        flyloop::start(g, flyer);
        viper::log!("aircraft-tools v{} ready", env!("CARGO_PKG_VERSION"));
        Ok(())
    });

    let s_unload = Rc::clone(&state);
    m.on_unload(move |g| {
        hangar::shutdown(g, &s_unload);
        presses::shutdown();
        let tasks = {
            let mut st = s_unload.borrow_mut();
            flight::hide_hud(g, &mut st);
            [st.physics_task.take(), st.hud_task.take()]
        };
        for id in tasks.into_iter().flatten() {
            g.cancel(id);
        }
        flight::restore_stall_warning(g);
        hud_panel::shutdown();
        flyloop::shutdown();
        systems::shutdown();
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

    // One menu on F10 (`menu`, the key `remove-flight-ceiling` always used). The Minus key
    // (`weapons_menu`) went with the Weaponized Aircraft section in 0.4.0 and is no longer bound.
    m.menu(Key::F10, menu::ToolsMenu::new(state));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_weapon_keys_are_recognised() {
        for k in ["weaponized_aircraft.auto_equip", "aircraft_tools.weapons_enabled", "aircraft_tools.migrated"] {
            assert!(is_old_weapon_key(k), "{k}");
        }
        for k in ["aircraft_tools.flight_enabled", "flight_ceiling.enabled", "hangar.owned.3", "hangar.enabled"] {
            assert!(!is_old_weapon_key(k), "{k}");
        }
    }
}
