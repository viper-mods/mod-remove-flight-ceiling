//! My Hangar: owned aircraft and their parking spots.
//!
//! - Register the aircraft you're in (or the nearest one within 35 m) as owned. The list and the
//!   parking spots are kept in the mod's store, so they survive restarts.
//! - A parking spot is a place you record yourself (sitting in the aircraft where you want it to
//!   wait, at an airstrip, the airport, a helipad...), with a name you choose. One aircraft per
//!   spot.
//! - An owned aircraft that has a spot waits there: when you come within ~150 m of the spot and the
//!   aircraft isn't already out in the world, it is spawned on the spot.
//!   "Send to Its Spot" in the menu puts it back there.
//! - 0.3.x also saved each aircraft's weapons and mods (the removed Weaponized Aircraft section)
//!   and put them back on spawn. 0.4.0 ignores that field and rewrites such entries without it.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use viper::{Blip, BlipType, Error, Flow, Game, Model, ScriptHandle, Vec3, Vehicle};

use crate::{current_vehicle, with_target_vehicle, State};

pub const K_ENABLED: &str = "hangar.enabled";
pub const K_BLIPS: &str = "hangar.blips";
const K_NEXT_ID: &str = "hangar.next_id";
const P_OWNED: &str = "hangar.owned.";
const P_SPOT: &str = "hangar.spot.";

/// How often the hangar checks the spots.
const TICK_MS: u64 = 1500;
/// An aircraft is spawned on its spot when the player comes this close (the ground there is loaded).
const SPAWN_RADIUS_M: f32 = 150.0;
/// ...and may be spawned again (after a failure) once the player has been this far away.
const LEAVE_RADIUS_M: f32 = 300.0;
/// A vehicle this close to a spot counts as standing on it.
const ON_SPOT_M: f32 = 8.0;
/// Most owned aircraft and spots kept.
pub const MAX_OWNED: usize = 40;
pub const MAX_SPOTS: usize = 60;

/// An owned aircraft.
#[derive(Clone, Debug, PartialEq)]
pub struct Owned {
    pub id: u32,
    pub model: u64,
    pub label: String,
    pub spot: Option<u32>,
}

/// A parking spot.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub id: u32,
    pub name: String,
    pub at: Vec3,
    pub heading: f32,
}

#[derive(Default)]
pub struct Hangar {
    pub enabled: bool,
    pub blips_on: bool,
    pub owned: Vec<Owned>,
    pub spots: Vec<Spot>,
    next_id: u32,
    /// Owned aircraft out in the world this session: (owned id, its vehicle).
    live: Vec<(u32, ScriptHandle)>,
    /// Owned aircraft whose spawn failed; tried again once the player has left the spot.
    failed: Vec<u32>,
    blips: Vec<Blip>,
    task: Option<viper::TaskId>,
}

// ---------------------------------------------------------------------------
// Store format (pure, unit tested)
// ---------------------------------------------------------------------------

/// `model;spot;;label`: model in hex, spot id or `-`. The third field held the saved weapons
/// and mods (0.3.x); it is written empty, so 0.3.x reads these entries too. The label goes last so
/// it may contain anything.
pub fn encode_owned(o: &Owned) -> String {
    let spot = o.spot.map(|s| format!("{s}")).unwrap_or_else(|| String::from("-"));
    format!("{:x};{spot};;{}", o.model, o.label)
}

/// Reads an entry. Whatever the old loadout field holds (weapon hashes, or anything else) is
/// ignored.
pub fn decode_owned(id: u32, s: &str) -> Option<Owned> {
    let mut it = s.splitn(4, ';');
    let model = u64::from_str_radix(it.next()?, 16).ok()?;
    let spot = match it.next()? {
        "-" => None,
        v => Some(v.parse().ok()?),
    };
    let _old_loadout = it.next()?;
    let label = String::from(it.next()?);
    Some(Owned { id, model, label, spot })
}

/// `x;y;z;heading;name`.
pub fn encode_spot(s: &Spot) -> String {
    format!("{:.2};{:.2};{:.2};{:.4};{}", s.at.x, s.at.y, s.at.z, s.heading, s.name)
}

pub fn decode_spot(id: u32, s: &str) -> Option<Spot> {
    let mut it = s.splitn(5, ';');
    let mut f = || -> Option<f32> { it.next()?.parse::<f32>().ok().filter(|v| v.is_finite()) };
    let (x, y, z, heading) = (f()?, f()?, f()?, f()?);
    let name = String::from(it.next()?);
    Some(Spot { id, name, at: Vec3::new(x, y, z), heading })
}

impl Hangar {
    pub fn new() -> Self {
        Self { enabled: true, blips_on: true, next_id: 1, ..Default::default() }
    }

    pub fn load(&mut self, g: &Game<'_>) {
        let s = g.store();
        self.enabled = s.get_bool(K_ENABLED).unwrap_or(true);
        self.blips_on = s.get_bool(K_BLIPS).unwrap_or(true);
        self.next_id = s.get_i64(K_NEXT_ID).map(|v| v.max(1) as u32).unwrap_or(1);
        self.owned.clear();
        self.spots.clear();
        let mut dropped_loadouts = 0usize;
        for (k, v) in s.with_prefix(P_OWNED) {
            let id = k.parse::<u32>().ok();
            match id.and_then(|id| decode_owned(id, &v)) {
                Some(o) => {
                    // A 0.3.x entry with a saved loadout: write it back without one.
                    if encode_owned(&o) != v {
                        Self::save_owned(g, &o);
                        dropped_loadouts += 1;
                    }
                    self.owned.push(o);
                }
                None => viper::log!("aircraft-tools: skipped a bad hangar entry {k}"),
            }
        }
        if dropped_loadouts > 0 {
            viper::log!("aircraft-tools: dropped the saved weapons of {dropped_loadouts} aircraft");
        }
        for (k, v) in s.with_prefix(P_SPOT) {
            let id = k.parse::<u32>().ok();
            match id.and_then(|id| decode_spot(id, &v)) {
                Some(sp) => self.spots.push(sp),
                None => viper::log!("aircraft-tools: skipped a bad parking spot {k}"),
            }
        }
        self.owned.sort_by_key(|o| o.id);
        self.spots.sort_by_key(|s| s.id);
        // A spot that went missing frees its aircraft.
        for o in &mut self.owned {
            if o.spot.is_some_and(|sid| !self.spots.iter().any(|s| s.id == sid)) {
                o.spot = None;
            }
        }
        let top = self.owned.iter().map(|o| o.id).chain(self.spots.iter().map(|s| s.id)).max();
        self.next_id = self.next_id.max(top.unwrap_or(0) + 1);
    }

    fn take_id(&mut self, g: &Game<'_>) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let _ = g.store().set(K_NEXT_ID, self.next_id);
        id
    }

    fn save_owned(g: &Game<'_>, o: &Owned) {
        let _ = g.store().set(&format!("{P_OWNED}{}", o.id), encode_owned(o));
    }

    fn save_spot(g: &Game<'_>, s: &Spot) {
        let _ = g.store().set(&format!("{P_SPOT}{}", s.id), encode_spot(s));
    }

    pub fn owned(&self, id: u32) -> Option<&Owned> {
        self.owned.iter().find(|o| o.id == id)
    }

    pub fn spot(&self, id: u32) -> Option<&Spot> {
        self.spots.iter().find(|s| s.id == id)
    }

    /// The aircraft parked on spot `id`.
    pub fn spot_owner(&self, id: u32) -> Option<&Owned> {
        self.owned.iter().find(|o| o.spot == Some(id))
    }

    pub fn spot_name(&self, spot: Option<u32>) -> String {
        spot.and_then(|id| self.spot(id))
            .map(|s| s.name.clone())
            .unwrap_or_else(|| String::from("no spot"))
    }

    /// The owned aircraft's vehicle, if it is out in the world (and not wrecked).
    pub fn live_vehicle<'g>(&self, g: &'g Game<'_>, id: u32) -> Option<Vehicle<'g>> {
        let model = self.owned(id)?.model;
        let h = self.live.iter().find(|(i, _)| *i == id)?.1;
        let v = g.vehicle_from_handle(h)?;
        let same = v.model().is_ok_and(|m| m.hash() == model);
        let intact = v.health().map(|(hp, _)| hp > 0.0).unwrap_or(true);
        (same && intact).then_some(v)
    }

    /// Which owned aircraft `v` is (one this session put out or registered).
    pub fn owned_id_of(&self, v: &Vehicle<'_>) -> Option<u32> {
        let h = v.handle().ok()?;
        self.live.iter().find(|(_, lh)| *lh == h).map(|(id, _)| *id)
    }

    fn set_live(&mut self, id: u32, h: ScriptHandle) {
        self.live.retain(|(i, lh)| *i != id && *lh != h);
        self.live.push((id, h));
    }
}

// ---------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------

fn model_label(g: &Game<'_>, model: u64) -> String {
    g.vehicle_models()
        .into_iter()
        .find(|vm| vm.model.hash() == model)
        .map(|vm| vm.label())
        .unwrap_or_else(|| format!("Aircraft {:08x}", model as u32))
}

/// Registers the aircraft you're in (or the nearest within 35 m) as owned. Returns its id.
pub fn register_target(g: &Game<'_>, state: &Rc<RefCell<State>>) -> Option<u32> {
    let found = with_target_vehicle(g, |v| Some((v.handle().ok()?, v.model().ok()?.hash()))).flatten();
    let Some((h, model)) = found else {
        let _ = g.notify("Get in an aircraft or stand within 35 m of one first");
        return None;
    };
    let mut st = state.borrow_mut();
    let hg = &mut st.hangar;
    if let Some(&(id, _)) = hg.live.iter().find(|(_, lh)| *lh == h) {
        if hg.owned(id).is_some() {
            let _ = g.notify(&format!("You already own this {}", hg.owned(id).unwrap().label));
            return Some(id);
        }
    }
    if hg.owned.len() >= MAX_OWNED {
        let _ = g.notify(&format!("Your hangar is full ({MAX_OWNED} aircraft)"));
        return None;
    }
    let id = hg.take_id(g);
    let o = Owned { id, model, label: model_label(g, model), spot: None };
    Hangar::save_owned(g, &o);
    let _ = g.notify(&format!("Registered {} as yours. Park it to give it a spot.", o.label));
    viper::log!("aircraft-tools: registered {} (#{id}, model {model:#x})", o.label);
    hg.owned.push(o);
    hg.set_live(id, h);
    Some(id)
}

/// Records a new parking spot where the target aircraft stands and parks it there, asking for
/// the spot's name. Registers the aircraft first if it isn't owned yet. Returns whether it asked
/// for the name (the caller closes its menu so the prompt can show).
pub fn park_here(g: &Game<'_>, state: &Rc<RefCell<State>>) -> bool {
    let target = with_target_vehicle(g, |v| {
        Some((v.handle().ok()?, v.position().ok()?, v.heading().ok()?))
    })
    .flatten();
    let Some((h, at, heading)) = target else {
        let _ = g.notify("Get in an aircraft or stand within 35 m of one first");
        return false;
    };
    let known = {
        let st = state.borrow();
        st.hangar.live.iter().find(|(_, lh)| *lh == h).map(|(id, _)| *id)
            .filter(|id| st.hangar.owned(*id).is_some())
    };
    let Some(id) = known.or_else(|| register_target(g, state)) else { return false };
    if state.borrow().hangar.spots.len() >= MAX_SPOTS {
        let _ = g.notify(&format!("You have {MAX_SPOTS} spots already; delete one first"));
        return false;
    }
    let default = format!("Spot {}", state.borrow().hangar.spots.len() + 1);
    let s = Rc::clone(state);
    let asked = g.ask_text("Name This Spot", &default, move |g, name| {
        let Some(name) = name.map(|n| String::from(n.trim())).filter(|n| !n.is_empty()) else {
            return g.notify("Parking cancelled");
        };
        let label = {
            let mut st = s.borrow_mut();
            let hg = &mut st.hangar;
            let sid = hg.take_id(g);
            let spot = Spot { id: sid, name: name.replace(';', ","), at, heading };
            Hangar::save_spot(g, &spot);
            hg.spots.push(spot);
            let Some(o) = hg.owned.iter_mut().find(|o| o.id == id) else { return Ok(()) };
            o.spot = Some(sid);
            let o = o.clone();
            Hangar::save_owned(g, &o);
            o.label
        };
        refresh_blips(g, &s);
        sync_task(g, &s);
        viper::log!("aircraft-tools: parked #{id} at '{name}' ({:.1}, {:.1}, {:.1})", at.x, at.y, at.z);
        g.notify(&format!("{label} now waits at {name}"))
    });
    if asked.is_err() {
        let _ = g.notify("Close the open text prompt first");
    }
    asked.is_ok()
}

/// Gives owned aircraft `id` spot `spot` (taking it from any other aircraft).
pub fn assign_spot(g: &Game<'_>, state: &Rc<RefCell<State>>, id: u32, spot: u32) {
    let msg = {
        let mut st = state.borrow_mut();
        let hg = &mut st.hangar;
        let Some(name) = hg.spot(spot).map(|s| s.name.clone()) else { return };
        let mut changed = Vec::new();
        for o in hg.owned.iter_mut() {
            if o.id != id && o.spot == Some(spot) {
                o.spot = None;
                changed.push(o.clone());
            }
            if o.id == id {
                o.spot = Some(spot);
                changed.push(o.clone());
            }
        }
        for o in &changed {
            Hangar::save_owned(g, o);
        }
        let label = hg.owned(id).map(|o| o.label.clone()).unwrap_or_default();
        format!("{label} now parks at {name}")
    };
    refresh_blips(g, state);
    sync_task(g, state);
    let _ = g.notify(&msg);
}

pub fn unregister(g: &Game<'_>, state: &Rc<RefCell<State>>, id: u32) {
    let label = {
        let mut st = state.borrow_mut();
        let hg = &mut st.hangar;
        let Some(pos) = hg.owned.iter().position(|o| o.id == id) else { return };
        let o = hg.owned.remove(pos);
        hg.live.retain(|(i, _)| *i != id);
        let _ = g.store().remove(&format!("{P_OWNED}{id}"));
        o.label
    };
    refresh_blips(g, state);
    sync_task(g, state);
    let _ = g.notify(&format!("{label} is no longer yours (it stays where it is)"));
}

/// Returns whether it asked for the new name (the caller closes its menu).
pub fn rename_spot(g: &Game<'_>, state: &Rc<RefCell<State>>, spot: u32) -> bool {
    let Some(old) = state.borrow().hangar.spot(spot).map(|s| s.name.clone()) else { return false };
    let s = Rc::clone(state);
    let asked = g.ask_text("Rename Spot", &old, move |g, name| {
        let Some(name) = name.map(|n| String::from(n.trim())).filter(|n| !n.is_empty()) else {
            return Ok(());
        };
        {
            let mut st = s.borrow_mut();
            let Some(sp) = st.hangar.spots.iter_mut().find(|x| x.id == spot) else { return Ok(()) };
            sp.name = name.replace(';', ",");
            Hangar::save_spot(g, sp);
        }
        refresh_blips(g, &s);
        g.notify(&format!("Spot renamed to {name}"))
    });
    if asked.is_err() {
        let _ = g.notify("Close the open text prompt first");
    }
    asked.is_ok()
}

pub fn delete_spot(g: &Game<'_>, state: &Rc<RefCell<State>>, spot: u32) {
    let name = {
        let mut st = state.borrow_mut();
        let hg = &mut st.hangar;
        let Some(pos) = hg.spots.iter().position(|s| s.id == spot) else { return };
        let sp = hg.spots.remove(pos);
        let _ = g.store().remove(&format!("{P_SPOT}{spot}"));
        let mut freed = Vec::new();
        for o in hg.owned.iter_mut().filter(|o| o.spot == Some(spot)) {
            o.spot = None;
            freed.push(o.clone());
        }
        for o in &freed {
            Hangar::save_owned(g, o);
        }
        sp.name
    };
    refresh_blips(g, state);
    sync_task(g, state);
    let _ = g.notify(&format!("Deleted spot {name}"));
}

/// Sets the map waypoint on the aircraft (if it is out) or its spot.
pub fn mark_on_map(g: &Game<'_>, state: &Rc<RefCell<State>>, id: u32) {
    let st = state.borrow();
    let hg = &st.hangar;
    let at = hg
        .live_vehicle(g, id)
        .and_then(|v| v.position().ok())
        .or_else(|| hg.owned(id).and_then(|o| o.spot).and_then(|s| hg.spot(s)).map(|s| s.at));
    let _ = match at {
        Some(at) => g.set_waypoint(at).and_then(|_| g.notify("Waypoint set")),
        None => g.notify("It has no spot and isn't out; park it somewhere first"),
    };
}

/// Puts owned aircraft `id` back on its spot. With you inside it, you both go there; an empty one
/// out elsewhere is removed and waits on its spot (spawned there when you are near).
pub fn send_to_spot(g: &Game<'_>, state: &Rc<RefCell<State>>, id: u32) {
    let (spot, label, live_h) = {
        let st = state.borrow();
        let hg = &st.hangar;
        let Some(o) = hg.owned(id) else { return };
        let Some(spot) = o.spot.and_then(|s| hg.spot(s)).cloned() else {
            let _ = g.notify(&format!("{} has no spot yet: assign one first", o.label));
            return;
        };
        let live_h = hg.live_vehicle(g, id).and_then(|v| v.handle().ok());
        (spot, o.label.clone(), live_h)
    };
    if let Some(v) = live_h.and_then(|h| g.vehicle_from_handle(h)) {
        let mine = current_vehicle(g).and_then(|c| c.handle().ok()) == live_h;
        if mine {
            let res = v
                .set_position(spot.at)
                .and_then(|_| v.set_heading(spot.heading))
                .and_then(|_| v.set_velocity(Vec3::new(0.0, 0.0, 0.0)));
            let _ = match res {
                Ok(()) => g.notify(&format!("{label} is back at {}", spot.name)),
                Err(e) => g.notify(&format!("Couldn't move {label}: {e}")),
            };
            return;
        }
        if v.position().is_ok_and(|p| p.distance(spot.at) < ON_SPOT_M) {
            let _ = g.notify(&format!("{label} is already at {}", spot.name));
            return;
        }
        if let Err(e) = v.entity().delete() {
            let _ = g.notify(&format!("Couldn't recall {label}: {e}"));
            return;
        }
    }
    {
        let mut st = state.borrow_mut();
        st.hangar.live.retain(|(i, _)| *i != id);
        st.hangar.failed.retain(|i| *i != id);
    }
    let _ = g.set_waypoint(spot.at);
    let _ = g.notify(&format!("{label} waits at {} (waypoint set)", spot.name));
    tick(g, state);
}

// ---------------------------------------------------------------------------
// Blips and the spawn tick
// ---------------------------------------------------------------------------

pub fn clear_blips(g: &Game<'_>, state: &Rc<RefCell<State>>) {
    let blips = core::mem::take(&mut state.borrow_mut().hangar.blips);
    for b in blips {
        let _ = g.remove_blip(b);
    }
}

pub fn refresh_blips(g: &Game<'_>, state: &Rc<RefCell<State>>) {
    clear_blips(g, state);
    let marks: Vec<(Vec3, String)> = {
        let st = state.borrow();
        let hg = &st.hangar;
        if !hg.enabled || !hg.blips_on {
            return;
        }
        hg.owned
            .iter()
            .filter_map(|o| hg.spot(o.spot?).map(|s| (s.at, format!("{} ({})", o.label, s.name))))
            .collect()
    };
    let mut made = Vec::new();
    for (at, name) in marks {
        match g.add_blip(BlipType::LOCATION, at) {
            Ok(b) => {
                let _ = g.set_blip_name(b, &name);
                made.push(b);
            }
            Err(e) => viper::log!("aircraft-tools: no blip for {name}: {e}"),
        }
    }
    state.borrow_mut().hangar.blips = made;
}

/// Starts or stops the spot tick to match the settings.
pub fn sync_task(g: &Game<'_>, state: &Rc<RefCell<State>>) {
    let want = {
        let st = state.borrow();
        st.hangar.enabled && st.hangar.owned.iter().any(|o| o.spot.is_some())
    };
    let have = state.borrow().hangar.task.is_some();
    if want && !have {
        let s = Rc::clone(state);
        let id = g.every(TICK_MS, move |g| {
            tick(g, &s);
            Ok(Flow::Continue)
        });
        state.borrow_mut().hangar.task = Some(id);
    } else if !want && have {
        if let Some(id) = state.borrow_mut().hangar.task.take() {
            g.cancel(id);
        }
    }
}

/// One pass: spawns each owned aircraft that is not out yet on its spot when the player is near.
pub fn tick(g: &Game<'_>, state: &Rc<RefCell<State>>) {
    let Ok(me) = g.player() else { return };
    let Ok(here) = me.position() else { return };
    let jobs: Vec<(Owned, Spot)> = {
        let mut st = state.borrow_mut();
        let hg = &mut st.hangar;
        if !hg.enabled {
            return;
        }
        let mut jobs = Vec::new();
        let mut gone = Vec::new();
        let mut left = Vec::new();
        for o in &hg.owned {
            let Some(spot) = o.spot.and_then(|s| hg.spot(s)) else { continue };
            let d = here.distance(spot.at);
            if d > LEAVE_RADIUS_M {
                left.push(o.id);
                continue;
            }
            if hg.live.iter().any(|(i, _)| *i == o.id) {
                if hg.live_vehicle(g, o.id).is_some() {
                    continue;
                }
                gone.push(o.id);
            }
            if d <= SPAWN_RADIUS_M && !hg.failed.contains(&o.id) {
                jobs.push((o.clone(), spot.clone()));
            }
        }
        hg.live.retain(|(i, _)| !gone.contains(i));
        hg.failed.retain(|i| !left.contains(i));
        jobs
    };
    for (o, spot) in jobs {
        spawn_on_spot(g, state, &o, &spot);
    }
}

fn spawn_on_spot(g: &Game<'_>, state: &Rc<RefCell<State>>, o: &Owned, spot: &Spot) {
    // Something already on the spot: the same model is taken as the aircraft (after a mod reload,
    // say); anything else blocks it until it moves.
    let on_spot = g
        .nearby_vehicles(SPAWN_RADIUS_M + 20.0)
        .unwrap_or_default()
        .into_iter()
        .filter(|v| v.position().is_ok_and(|p| p.distance(spot.at) < ON_SPOT_M))
        .map(|v| {
            // A wreck doesn't count as the aircraft (it would be taken again on every pass).
            let intact = v.health().map(|(hp, _)| hp > 0.0).unwrap_or(true);
            (v.handle().ok(), v.model().map(|m| m.hash()).ok().filter(|_| intact))
        })
        .collect::<Vec<_>>();
    if let Some(h) = on_spot.iter().find(|(_, m)| *m == Some(o.model)).and_then(|(h, _)| *h) {
        let taken = state.borrow().hangar.live.iter().any(|(_, lh)| *lh == h);
        if !taken {
            state.borrow_mut().hangar.set_live(o.id, h);
            return;
        }
    }
    if !on_spot.is_empty() {
        return;
    }
    match g.spawn_vehicle(Model::from_hash(o.model), spot.at, spot.heading) {
        Ok(v) => {
            let Ok(h) = v.handle() else { return };
            state.borrow_mut().hangar.set_live(o.id, h);
            viper::log!("aircraft-tools: {} waits at {}", o.label, spot.name);
        }
        // The model is still streaming in: the next tick tries again.
        Err(Error::ModelStreaming) => {}
        Err(e) => {
            viper::log!("aircraft-tools: {} not spawned at {}: {e}", o.label, spot.name);
            state.borrow_mut().hangar.failed.push(o.id);
        }
    }
}

/// Stops the tick and removes the blips (mod unload).
pub fn shutdown(g: &Game<'_>, state: &Rc<RefCell<State>>) {
    if let Some(id) = state.borrow_mut().hangar.task.take() {
        g.cancel(id);
    }
    clear_blips(g, state);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_round_trips() {
        let o = Owned {
            id: 7,
            model: 0x1234_5678_9abc_def0,
            label: String::from("Sea Sparrow; Mk II"),
            spot: Some(3),
        };
        assert_eq!(decode_owned(7, &encode_owned(&o)), Some(o.clone()));
        let none = Owned { spot: None, ..o };
        assert_eq!(decode_owned(7, &encode_owned(&none)), Some(none));
        assert_eq!(decode_owned(1, "zz;-;;x"), None);
        assert_eq!(decode_owned(1, "10;-;"), None);
    }

    #[test]
    fn old_loadouts_are_ignored() {
        // A 0.3.x entry with saved weapons, and one whose loadout field is garbage.
        let want = Owned { id: 4, model: 0xabc, label: String::from("Buzzard; Attack"), spot: Some(2) };
        assert_eq!(decode_owned(4, "abc;2;deadbeef,10;Buzzard; Attack"), Some(want.clone()));
        assert_eq!(decode_owned(4, "abc;2;not hex!;Buzzard; Attack"), Some(want.clone()));
        // Rewritten without a loadout, in the layout 0.3.x reads as "no items".
        assert_eq!(encode_owned(&want), "abc;2;;Buzzard; Attack");
    }

    #[test]
    fn spot_round_trips() {
        let s = Spot { id: 2, name: String::from("Hangar 4"), at: Vec3::new(-2481.5, -702.25, 14.0), heading: 1.5708 };
        let back = decode_spot(2, &encode_spot(&s)).unwrap();
        assert_eq!(back.name, s.name);
        assert!((back.at.x - s.at.x).abs() < 0.01 && (back.heading - s.heading).abs() < 0.001);
        assert_eq!(decode_spot(2, "1;2;NaN;0;x"), None);
        assert_eq!(decode_spot(2, "1;2;3"), None);
    }
}
