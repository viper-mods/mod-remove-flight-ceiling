//! Weaponized Aircraft: spawn military / aircraft variants from the live vehicle catalog and
//! install the game's vehicle custom items (weapons, missiles, turrets) on the current or nearest
//! aircraft.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use viper::catalog::VehicleModel;
use viper::hash::joaat;
use viper::{Error, Game, Model, Result, Vehicle};

use crate::{current_vehicle, State};

/// How long after a spawn the auto-equip runs (the spawned aircraft needs a moment to exist).
const AUTO_EQUIP_DELAY_MS: u64 = 1200;
/// How far away a parked aircraft can be and still count as the target.
const TARGET_RANGE_M: f32 = 35.0;

const AIRCRAFT_KEYWORDS: &[&str] = &[
    "sparrow",
    "buzzard",
    "valkyrie",
    "lazer",
    "savage",
    "hunter",
    "akula",
    "annihilator",
    "hydra",
    "cargobob",
    "conada",
    "raiju",
    "avenger",
    "frogger",
    "maverick",
    "swift",
    "volatus",
    "supervolito",
    "havok",
    "skylift",
    "polmav",
    "strikeforce",
    "titan",
    "bombushka",
    "molotok",
    "nokota",
    "pyro",
    "rogue",
    "seabreeze",
    "starling",
    "tula",
    "alkonost",
    "duster",
    "cuban",
    "mammatus",
    "velum",
    "vestra",
    "shamal",
    "luxor",
    "nimbus",
    "miljet",
    "besra",
    "howard",
    "mogul",
    "microlight",
    "blimp",
    "heli",
    "chopper",
    "jet",
    "plane",
    "gunship",
    "armed",
    "military",
];

const KNOWN_MILITARY_NAMES: &[&str] = &[
    "seasparrow",
    "seasparrow2",
    "seasparrow3",
    "sparrow",
    "buzzard",
    "buzzard2",
    "valkyrie",
    "valkyrie2",
    "lazer",
    "hydra",
    "savage",
    "hunter",
    "akula",
    "annihilator",
    "annihilator2",
    "cargobob",
    "cargobob2",
    "cargobob3",
    "cargobob4",
    "conada",
    "conada2",
    "polmav",
    "maverick",
    "frogger",
    "frogger2",
    "raiju",
    "avenger",
    "strikeforce",
    "tula",
    "rogue",
    "seabreeze",
    "molotok",
    "pyro",
    "starling",
    "nokota",
    "bombushka",
    "alkonost",
    "titan",
    "besra",
];

const PRIORITY_KEYWORDS: &[&str] = &[
    "sparrow",
    "buzzard",
    "valkyrie",
    "lazer",
    "savage",
    "hunter",
    "akula",
    "annihilator",
    "hydra",
    "cargobob",
];

const PRIORITY_NAMES: &[&str] = &[
    "seasparrow",
    "seasparrow2",
    "seasparrow3",
    "buzzard",
    "buzzard2",
    "valkyrie",
    "valkyrie2",
];

fn label_has(label: &str, words: &[&str]) -> bool {
    words.iter().any(|w| label.contains(w))
}

fn hash_is(h32: u32, names: &[&str]) -> bool {
    names.iter().any(|n| joaat(n) == h32)
}

fn is_aircraft_match(vm: &VehicleModel) -> bool {
    label_has(&vm.label().to_ascii_lowercase(), AIRCRAFT_KEYWORDS)
        || hash_is(vm.model.hash() as u32, KNOWN_MILITARY_NAMES)
}

fn is_priority_aircraft(vm: &VehicleModel) -> bool {
    label_has(&vm.label().to_ascii_lowercase(), PRIORITY_KEYWORDS)
        || hash_is(vm.model.hash() as u32, PRIORITY_NAMES)
}

/// Runs `f` on the player's current vehicle, or the nearest vehicle within 35 m.
pub fn with_target_vehicle<R>(g: &Game<'_>, f: impl FnOnce(&Vehicle<'_>) -> R) -> Option<R> {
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

pub fn vehicle_label_for(g: &Game<'_>, model: Model) -> String {
    let h = model.hash();
    match g
        .vehicle_models()
        .into_iter()
        .find(|vm| vm.model.hash() == h)
    {
        Some(vm) => format!("{} ({:#010x})", vm.label(), h as u32),
        None => format!("{:#010x}", h as u32),
    }
}

fn target_label(g: &Game<'_>, v: &Vehicle<'_>, fallback: &str) -> String {
    v.model()
        .map(|m| vehicle_label_for(g, m))
        .unwrap_or_else(|_| String::from(fallback))
}

/// Sorts the live vehicle catalog into the three spawn lists.
pub fn refresh_catalogs(st: &mut State, g: &Game<'_>) {
    st.priority_list.clear();
    st.other_list.clear();
    st.unnamed_list.clear();
    for vm in g.vehicle_models() {
        if is_priority_aircraft(&vm) {
            st.priority_list.push(vm);
        } else if is_aircraft_match(&vm) {
            st.other_list.push(vm);
        } else if vm.name.is_empty() {
            st.unnamed_list.push(vm);
        }
    }
}

/// Spawns `vm` with the game's vehicle spawn cheat and, if auto-equip is on, equips every custom
/// item on it shortly after.
pub fn spawn_aircraft(g: &Game<'_>, state: &Rc<RefCell<State>>, vm: &VehicleModel) {
    let label = vm.label();
    if let Err(e) = g.spawn_vehicle_cheat(vm.model) {
        viper::log!("aircraft-tools: spawn '{}' failed: {e}", label);
        let _ = g.notify(&format!("Spawn failed: {e}"));
        return;
    }
    viper::log!(
        "aircraft-tools: spawned '{}' (hash={:#018x})",
        label,
        vm.model.hash()
    );

    let (auto, old) = {
        let mut st = state.borrow_mut();
        (st.auto_equip_all, st.auto_equip_task.take())
    };
    if let Some(id) = old {
        g.cancel(id);
    }
    if !auto {
        let _ = g.notify(&format!("Spawned {label}"));
        return;
    }
    let _ = g.notify(&format!("Spawned {label} (auto-equipping...)"));
    let s = Rc::clone(state);
    let id = g.after(AUTO_EQUIP_DELAY_MS, move |g| {
        s.borrow_mut().auto_equip_task = None;
        if !s.borrow().weapons_enabled {
            return Ok(());
        }
        if let Ok((added, total)) = equip_all_on_target(g) {
            let _ = g.notify(&format!(
                "Auto-equipped {added}/{total} custom items on {label}"
            ));
        }
        Ok(())
    });
    state.borrow_mut().auto_equip_task = Some(id);
}

pub fn equip_all_on_target(g: &Game<'_>) -> Result<(usize, usize)> {
    with_target_vehicle(g, |v| {
        let items = v.custom_items()?;
        let total = items.len();
        let added = items
            .iter()
            .filter(|i| !i.installed && v.add_custom_item(i.hash).is_ok())
            .count();
        viper::log!(
            "aircraft-tools: equip_all on {} -> added {added}/{total} custom items",
            target_label(g, v, "vehicle")
        );
        Ok((added, total))
    })
    .unwrap_or(Err(Error::NotFound))
}

pub fn remove_all_on_target(g: &Game<'_>) -> Result<(usize, usize)> {
    with_target_vehicle(g, |v| {
        let items = v.custom_items()?;
        let total = items.len();
        let removed = items
            .iter()
            .filter(|i| i.installed && v.remove_custom_item(i.hash).is_ok())
            .count();
        Ok((removed, total))
    })
    .unwrap_or(Err(Error::NotFound))
}

/// Logs every aircraft (and unnamed) catalog model and the target vehicle's items and parts.
pub fn dump_diagnostics(g: &Game<'_>) {
    let all = g.vehicle_models();
    let mut aircraft_count = 0usize;
    let mut unnamed_count = 0usize;
    viper::log!(
        "aircraft-tools: === AIRCRAFT CATALOG DUMP ({} total vehicles) ===",
        all.len()
    );
    for vm in &all {
        let (h64, h32) = (vm.model.hash(), vm.model.hash() as u32);
        if is_aircraft_match(vm) {
            aircraft_count += 1;
            viper::log!(
                "  [AIRCRAFT] label='{}' make='{}' name='{}' hash={h64:#018x} (u32={h32:#010x})",
                vm.label(),
                vm.make,
                vm.name
            );
        } else if vm.name.is_empty() {
            unnamed_count += 1;
            viper::log!(
                "  [UNNAMED]  label='{}' hash={h64:#018x} (u32={h32:#010x})",
                vm.label()
            );
        }
    }
    viper::log!(
        "aircraft-tools: matched {aircraft_count} aircraft, {unnamed_count} unnamed models"
    );

    let logged_veh = with_target_vehicle(g, |v| {
        viper::log!(
            "aircraft-tools: === TARGET VEHICLE: {} ===",
            target_label(g, v, "unknown")
        );
        match v.custom_items() {
            Ok(items) => {
                viper::log!("  custom_items count = {}", items.len());
                for it in &items {
                    viper::log!(
                        "    slot={} hash={:#010x} installed={}",
                        it.slot,
                        it.hash,
                        it.installed
                    );
                }
            }
            Err(e) => viper::log!("  custom_items error: {e}"),
        }
        match v.parts() {
            Ok(parts) => {
                viper::log!("  parts count = {}", parts.len());
                for p in &parts {
                    viper::log!("    part hash={:#010x} on={}", p.hash, p.on);
                }
            }
            Err(e) => viper::log!("  parts error: {e}"),
        }
    });
    if logged_veh.is_none() {
        viper::log!("aircraft-tools: no current or nearby vehicle within 35m");
    }
    let _ = g.notify(&format!(
        "Dumped {aircraft_count} aircraft + {unnamed_count} unnamed + vehicle items to viper.log"
    ));
}

/// The target's custom items, plus its label.
pub fn target_items(g: &Game<'_>) -> Option<(String, Vec<viper::VehicleCustomItem>)> {
    with_target_vehicle(g, |v| {
        (
            target_label(g, v, "Aircraft"),
            v.custom_items().unwrap_or_default(),
        )
    })
}
