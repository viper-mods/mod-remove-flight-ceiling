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
//! - 0.4.2: each aircraft's look (tint and installed customisation items: livery, paint, parts) is
//!   saved when it is registered or parked and put back after it is spawned, and every owned
//!   aircraft is handed to the player: doors unlocked, not stolen, owned by the player, no
//!   hotwiring (0.4.1 spawned it as a plain world vehicle the player was refused).

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use viper::commands::Args;
use viper::{Blip, BlipType, Error, Flow, Game, Model, ScriptHandle, Vec3, Vehicle};

use crate::{current_vehicle, with_target_vehicle, State};

pub const K_ENABLED: &str = "hangar.enabled";
pub const K_BLIPS: &str = "hangar.blips";
pub const K_AUTO_GET_IN: &str = "hangar.auto_get_in";
const K_NEXT_ID: &str = "hangar.next_id";
const P_OWNED: &str = "hangar.owned.";
const P_SPOT: &str = "hangar.spot.";
/// `hangar.look.<owned id>`: the aircraft's saved look (see [`encode_look`]). A key of its own so
/// the owned entries keep the layout 0.3.x/0.4.1 read.
const P_LOOK: &str = "hangar.look.";

/// How often the hangar checks the spots.
const TICK_MS: u64 = 1500;
/// An aircraft is spawned on its spot when the player comes this close (the ground there is loaded).
const SPAWN_RADIUS_M: f32 = 150.0;
/// ...and may be spawned again (after a failure) once the player has been this far away.
const LEAVE_RADIUS_M: f32 = 300.0;
/// A vehicle this close to a spot counts as standing on it.
const ON_SPOT_M: f32 = 8.0;
/// The spot blips' look: the objective marker with a green colour style, the combination
/// Collectibles Highlighter shows on fixed points (0.4.1-0.4.3 used the plain location marker,
/// which never showed on bobinson's map).
const BLIP_KIND: BlipType = BlipType::OBJECTIVE;
const BLIP_COLOUR: BlipType = BlipType::GREEN;
/// How long after making the spot blips they are checked once (the game has applied their name
/// and styles by then; the log shows them).
const BLIP_CHECK_MS: u64 = 4000;
/// How often making the blips may fail in a row before the tick stops trying this session.
const BLIP_FAILS: u32 = 5;
/// The player's access to an owned aircraft is logged once they come this close on foot.
const NEAR_LOG_M: f32 = 15.0;
/// While the player is on foot this close to an owned aircraft's footprint, enter presses are watched.
const WATCH_RADIUS_M: f32 = 12.0;
const WATCH_MS: u64 = 50;
/// An enter press counts for an owned aircraft only this close to its footprint (its model's
/// bounding box where it stands), so at any door of a big helicopter. 0.4.6 measured 4.5 m to the
/// model's origin, which at a Volatus's doors is already 2-4 m away: presses there were dropped
/// without a log line.
/// (A helicopter's box takes in its rotor disc: a Volatus is 12.5 m wide, so at its cabin doors the
/// player is inside the box.)
const ASSIST_REACH_M: f32 = 1.5;
/// When the model's box can't be read: the distance to the origin less this.
const HULL_FALLBACK_M: f32 = 3.0;
/// ...and only with the camera turned towards it (the game picks what to enter ahead of the
/// camera) within this angle, cos 70 deg...
const ASSIST_CAM_COS: f32 = 0.34;
/// ...and the player not turned away from it (within 90 deg).
const ASSIST_FACING_COS: f32 = 0.0;
/// Presses this soon after getting out of a vehicle don't count (the exit press can still be held).
/// Measured on the game's clock, not in timer runs: 0.4.6 counted 40 runs of a 50 ms timer, which at
/// the few hook calls a second some PCs get was 10-20 s of standing there.
const EXIT_SETTLE_MS: u64 = 1500;
/// Presses from different sources this close together are one press.
const PRESS_MERGE_MS: u64 = 250;
/// After an enter press: how long the game gets to put the player in before it counts as refused.
const ENTER_GRACE_MS: u64 = 4000;
/// The same for an aircraft this mod spawned: the game never starts its own enter for those (0.4.6
/// finding: a real pad press next to a VIper-spawned helicopter never builds the game's enter task,
/// while the same model made by the game is entered at the first press), so the press is answered
/// at once.
const MADE_GRACE_MS: u64 = 400;
/// A player who moved this far during the grace did something else (walked off, or the game's own
/// enter is walking them to the door): no seat-in.
const ENTER_STAY_M: f32 = 1.5;
/// Seat-in attempts when the game refuses the door (it sometimes refuses a seat-in for a moment).
const SEAT_TRIES: u32 = 6;
const SEAT_RETRY_MS: u64 = 400;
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
    /// Its look, put back when it is spawned (`None`: registered before 0.4.2 and not parked since).
    pub look: Option<Look>,
}

/// An aircraft's look: the tint and the installed customisation items (livery, paint, parts).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub tint: Option<(u8, u8, u8)>,
    pub items: Vec<u32>,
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
    /// Seat the player when the game keeps them out after a clear enter press at the aircraft.
    pub auto_get_in: bool,
    pub owned: Vec<Owned>,
    pub spots: Vec<Spot>,
    next_id: u32,
    /// Owned aircraft out in the world this session: (owned id, its vehicle).
    live: Vec<(u32, ScriptHandle)>,
    /// Owned aircraft whose spawn failed; tried again once the player has left the spot.
    failed: Vec<u32>,
    blips: Vec<Blip>,
    task: Option<viper::TaskId>,
    /// Owned vehicles handed over to the player (checked again on each tick; a fresh spawn joins
    /// only once it is set up).
    handed: Vec<ScriptHandle>,
    /// How often making the blips failed in a row (they are tried again on the tick, up to a cap).
    blip_fails: u32,
    /// Owned ids whose access was logged on this approach (cleared once the player walks away).
    near_logged: Vec<u32>,
    /// The fast task that watches the enter button while the player is next to an owned aircraft.
    watch: Option<viper::TaskId>,
    /// The game's enter control on the watch task's last run.
    ctrl_down: bool,
    /// When the last enter press was seen ([`Game::now_ms`]).
    last_press_ms: u64,
    /// When the player was last seen in a vehicle (0: not this session).
    last_in_vehicle_ms: u64,
    /// An enter press is being followed up (later presses wait until it is done).
    enter_pending: bool,
    /// Aircraft this mod spawned this session (the game's enter press never picks them).
    made: Vec<ScriptHandle>,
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
    Some(Owned { id, model, label, spot, look: None })
}

/// `rrggbb;item,item,...` (hex; `-` for no tint).
pub fn encode_look(l: &Look) -> String {
    let tint = l.tint.map(|(r, g, b)| format!("{r:02x}{g:02x}{b:02x}")).unwrap_or_else(|| String::from("-"));
    let items: Vec<String> = l.items.iter().map(|h| format!("{h:x}")).collect();
    format!("{tint};{}", items.join(","))
}

pub fn decode_look(s: &str) -> Option<Look> {
    let (tint, items) = s.split_once(';')?;
    let tint = match tint {
        "-" => None,
        t if t.len() == 6 => {
            let c = |i: usize| u8::from_str_radix(t.get(i..i + 2)?, 16).ok();
            Some((c(0)?, c(2)?, c(4)?))
        }
        _ => return None,
    };
    let items = items
        .split(',')
        .filter(|x| !x.is_empty())
        .map(|x| u32::from_str_radix(x, 16).ok())
        .collect::<Option<Vec<u32>>>()?;
    Some(Look { tint, items })
}

/// What to change on a vehicle so its installed items are `want`: (remove, add). Only items the
/// vehicle allows (`allowed`: hash, installed) are touched.
pub fn look_changes(allowed: &[(u32, bool)], want: &[u32]) -> (Vec<u32>, Vec<u32>) {
    let remove = allowed.iter().filter(|(h, on)| *on && !want.contains(h)).map(|(h, _)| *h).collect();
    let add = allowed.iter().filter(|(h, on)| !*on && want.contains(h)).map(|(h, _)| *h).collect();
    (remove, add)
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
        Self { enabled: true, blips_on: true, auto_get_in: true, next_id: 1, ..Default::default() }
    }

    pub fn load(&mut self, g: &Game<'_>) {
        let s = g.store();
        self.enabled = s.get_bool(K_ENABLED).unwrap_or(true);
        self.blips_on = s.get_bool(K_BLIPS).unwrap_or(true);
        self.auto_get_in = s.get_bool(K_AUTO_GET_IN).unwrap_or(true);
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
        for (k, v) in s.with_prefix(P_LOOK) {
            let id = k.parse::<u32>().ok();
            match (id.and_then(|id| self.owned.iter_mut().find(|o| o.id == id)), decode_look(&v)) {
                (Some(o), Some(l)) => o.look = Some(l),
                (None, _) => {
                    let _ = s.remove(&format!("{P_LOOK}{k}"));
                }
                (Some(_), None) => viper::log!("aircraft-tools: skipped a bad saved look {k}"),
            }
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

    fn save_look(g: &Game<'_>, id: u32, l: &Look) {
        let _ = g.store().set(&format!("{P_LOOK}{id}"), encode_look(l));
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
// Look and access
// ---------------------------------------------------------------------------

// Vehicle script commands (hashes as the game's command table lists them; the same set Crime
// Syndicate 0.3.2 uses to hand called vehicles over).
const CMD_SET_VEHICLE_DOORS_LOCKED: u64 = 0xF8A2_AA26_6908_7595; // (veh, int)
const CMD_SET_VEHICLE_DOORS_LOCKED_FOR_ALL_PLAYERS: u64 = 0x56B7_0723_DC7E_6882; // (veh, bool)
const CMD_SET_DONT_ALLOW_PLAYER_ENTER_IF_LOCKED: u64 = 0x36FC_48F6_9C23_E0DD; // (veh, bool)
const CMD_GET_VEHICLE_DOOR_LOCK_STATUS: u64 = 0xB0DB_962C_3798_02EB; // (veh) -> int
const CMD_SET_VEHICLE_IS_STOLEN: u64 = 0x200D_A365_93CD_037E; // (veh, bool)
const CMD_IS_VEHICLE_STOLEN: u64 = 0x14E9_193C_DDCC_A2CF; // (veh) -> bool
const CMD_SET_VEHICLE_HAS_BEEN_OWNED_BY_PLAYER: u64 = 0x12C6_863A_44A5_C057; // (veh, bool)
const CMD_SET_VEHICLE_IS_CONSIDERED_BY_PLAYER: u64 = 0x93A7_DA1A_AB7F_F2C7; // (veh, bool)
const CMD_SET_VEHICLE_NEEDS_TO_BE_HOTWIRED: u64 = 0xE0EF_4FFB_6A7C_23C7; // (veh, bool)
const CMD_SET_VEHICLE_UNDRIVEABLE: u64 = 0x8EC5_D56B_9177_B454; // (veh, bool)
const CMD_SET_VEHICLE_INFLUENCES_WANTED_LEVEL: u64 = 0x02AF_E25D_3E7B_D0BF; // (veh, bool)
const CMD_SET_VEHICLE_ALARM: u64 = 0xAF1B_44AD_E11A_2AB3; // (veh, bool)
const CMD_IS_VEHICLE_DRIVEABLE: u64 = 0xF09D_8C86_4792_D64E; // (veh, bool, bool) -> bool
const VEHICLE_UNLOCKED: i32 = 1;

/// How long after a spawn the look is put back (the vehicle is finalized into the scene by then),
/// and how often it is tried while the vehicle has no appearance component yet.
const LOOK_DELAY_MS: u64 = 2500;
/// How long after a spawn the aircraft is handed over (finalized into the scene by then).
const SECURE_DELAY_MS: u64 = 2000;
const LOOK_TRIES: u32 = 8;

/// The vehicle's door lock state, stolen flag and whether it is drivable.
pub fn access(g: &Game<'_>, v: &Vehicle<'_>) -> Option<(i32, bool, bool)> {
    let h = v.handle().ok()?;
    let mut a = Args::new();
    a.handle(h);
    // SAFETY: (Vehicle) -> int / bool, as the game's command table describes them.
    let lock = unsafe { g.call_by_hash(CMD_GET_VEHICLE_DOOR_LOCK_STATUS, &a, 1) }?.i32();
    let stolen = unsafe { g.call_by_hash(CMD_IS_VEHICLE_STOLEN, &a, 1) }?.bool();
    let mut b = Args::new();
    b.handle(h).bool(false).bool(false);
    // SAFETY: (Vehicle, bool, bool) -> bool.
    let drivable = unsafe { g.call_by_hash(CMD_IS_VEHICLE_DRIVEABLE, &b, 1) }?.bool();
    Some((lock, stolen, drivable))
}

/// Hands an owned aircraft to the player: doors unlocked (and the player allowed in), not stolen,
/// owned by and known to the player, no hotwiring, drivable, no alarm, and taking it raises no
/// wanted level. Returns the access state after.
pub fn secure(g: &Game<'_>, v: &Vehicle<'_>, why: &str) -> Option<(i32, bool, bool)> {
    let h = v.handle().ok()?;
    let before = access(g, v);
    let call = |hash: u64, f: &dyn Fn(&mut Args)| {
        let mut a = Args::new();
        a.handle(h);
        f(&mut a);
        // SAFETY: each command takes (Vehicle, int|bool) and returns nothing.
        let _ = unsafe { g.call_by_hash(hash, &a, 0) };
    };
    call(CMD_SET_VEHICLE_DOORS_LOCKED, &|a| {
        a.i32(VEHICLE_UNLOCKED);
    });
    for (cmd, on) in [
        (CMD_SET_VEHICLE_DOORS_LOCKED_FOR_ALL_PLAYERS, false),
        (CMD_SET_DONT_ALLOW_PLAYER_ENTER_IF_LOCKED, false),
        (CMD_SET_VEHICLE_IS_STOLEN, false),
        (CMD_SET_VEHICLE_HAS_BEEN_OWNED_BY_PLAYER, true),
        (CMD_SET_VEHICLE_IS_CONSIDERED_BY_PLAYER, true),
        (CMD_SET_VEHICLE_NEEDS_TO_BE_HOTWIRED, false),
        (CMD_SET_VEHICLE_UNDRIVEABLE, false),
        (CMD_SET_VEHICLE_INFLUENCES_WANTED_LEVEL, false),
        (CMD_SET_VEHICLE_ALARM, false),
    ] {
        call(cmd, &|a| {
            a.bool(on);
        });
    }
    let after = access(g, v);
    viper::log!("aircraft-tools: handed over ({why}): lock/stolen/drivable {before:?} -> {after:?}");
    after
}

/// [`secure`], and keeps the vehicle on the list the tick checks.
fn hand_over(g: &Game<'_>, state: &Rc<RefCell<State>>, v: &Vehicle<'_>, why: &str) {
    secure(g, v, why);
    if let Ok(h) = v.handle() {
        let mut st = state.borrow_mut();
        if !st.hangar.handed.contains(&h) {
            st.hangar.handed.push(h);
        }
    }
}

/// Whether the access state is the one [`secure`] sets.
fn is_secured(a: Option<(i32, bool, bool)>) -> bool {
    // 0 (no lock) or 1 (unlocked); anything else (2 locked, 3 lockout player only, 4 locked player
    // inside, 7 can be broken into, 10 cannot enter...) keeps the player out.
    matches!(a, Some((0 | VEHICLE_UNLOCKED, false, _)))
}

/// The vehicle's look now. `None` while it isn't streamed in (no tint and no items to read).
pub fn capture_look(v: &Vehicle<'_>) -> Option<Look> {
    let tint = v.tint().ok();
    let items: Vec<u32> = v.custom_items().ok()?.into_iter().filter(|i| i.installed).map(|i| i.hash).collect();
    (tint.is_some() || !items.is_empty()).then_some(Look { tint, items })
}

/// Puts `look` back on the vehicle `h` once it can take it (retried while it has no appearance
/// component), and checks it held.
fn restore_look(g: &Game<'_>, h: ScriptHandle, look: Look, label: String) {
    let mut tries = 0u32;
    fn attempt(g: &Game<'_>, h: ScriptHandle, look: &Look, label: &str, tries: &mut u32) -> bool {
        *tries += 1;
        let Some(v) = g.vehicle_from_handle(h) else { return true };
        let Ok(items) = v.custom_items() else { return *tries >= LOOK_TRIES };
        if items.is_empty() && !look.items.is_empty() && *tries < LOOK_TRIES {
            return false;
        }
        let allowed: Vec<(u32, bool)> = items.iter().map(|i| (i.hash, i.installed)).collect();
        let (remove, add) = look_changes(&allowed, &look.items);
        for &x in &remove {
            let _ = v.remove_custom_item(x);
        }
        for &x in &add {
            let _ = v.add_custom_item(x);
        }
        if let Some((r, gr, b)) = look.tint {
            let _ = v.set_tint(r, gr, b);
        }
        let now = capture_look(&v).unwrap_or_default();
        let missing = look.items.iter().filter(|x| !now.items.contains(x)).count();
        let extra = now.items.iter().filter(|x| !look.items.contains(x)).count();
        viper::log!(
            "aircraft-tools: {label}: look put back (removed {}, added {}): {} of {} items, {extra} extra, tint {:?} -> {:?}",
            remove.len(),
            add.len(),
            look.items.len() - missing,
            look.items.len(),
            look.tint,
            now.tint
        );
        true
    }
    g.after(LOOK_DELAY_MS, move |g| {
        if !attempt(g, h, &look, &label, &mut tries) {
            let look = look.clone();
            let label = label.clone();
            let mut tries = tries;
            g.every(LOOK_DELAY_MS, move |g| {
                Ok(if attempt(g, h, &look, &label, &mut tries) { Flow::Stop } else { Flow::Continue })
            });
        }
        Ok(())
    });
}

/// Logs a vehicle's allowed customisation items (hash/slot, `*` installed) once it has them.
fn log_items(g: &Game<'_>, h: ScriptHandle, label: &str) {
    let label = String::from(label);
    g.after(LOOK_DELAY_MS * 2, move |g| {
        let Some(v) = g.vehicle_from_handle(h) else { return Ok(()) };
        let items = v.custom_items().unwrap_or_default();
        let list: Vec<String> = items
            .iter()
            .map(|i| format!("{:x}/{}{}", i.hash, i.slot, if i.installed { "*" } else { "" }))
            .collect();
        viper::log!("aircraft-tools: {label} items: {} tint {:?}", list.join(" "), v.tint().ok());
        Ok(())
    });
}

/// Records the look of owned aircraft `id` from its vehicle.
fn save_look_of(g: &Game<'_>, state: &Rc<RefCell<State>>, id: u32, v: &Vehicle<'_>) {
    let Some(look) = capture_look(v) else { return };
    Hangar::save_look(g, id, &look);
    viper::log!("aircraft-tools: saved the look of #{id}: {}", encode_look(&look));
    if let Some(o) = state.borrow_mut().hangar.owned.iter_mut().find(|o| o.id == id) {
        o.look = Some(look);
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
    let found = with_target_vehicle(g, |v| {
        Some((v.handle().ok()?, v.model().ok()?.hash(), capture_look(v)))
    })
    .flatten();
    let Some((h, model, look)) = found else {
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
    let o = Owned { id, model, label: model_label(g, model), spot: None, look: look.clone() };
    Hangar::save_owned(g, &o);
    if let Some(l) = &look {
        Hangar::save_look(g, id, l);
    }
    let _ = g.notify(&format!("Registered {} as yours. Park it to give it a spot.", o.label));
    viper::log!("aircraft-tools: registered {} (#{id}, model {model:#x})", o.label);
    hg.owned.push(o);
    hg.set_live(id, h);
    drop(st);
    if let Some(v) = g.vehicle_from_handle(h) {
        hand_over(g, state, &v, "registered");
    }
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
    // Parking records the look it has now (a repaint since registering, or an aircraft registered
    // before 0.4.2 that had none saved).
    if let Some(v) = g.vehicle_from_handle(h) {
        save_look_of(g, state, id, &v);
    }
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
        let _ = g.store().remove(&format!("{P_LOOK}{id}"));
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
    make_blips(g, state);
}

/// What the spot blips should show: position and name.
fn blip_marks(state: &Rc<RefCell<State>>) -> Vec<(Vec3, String)> {
    let st = state.borrow();
    let hg = &st.hangar;
    if !hg.enabled || !hg.blips_on {
        return Vec::new();
    }
    hg.owned
        .iter()
        .filter_map(|o| hg.spot(o.spot?).map(|s| (s.at, format!("{} ({})", o.label, s.name))))
        .collect()
}

fn make_blips(g: &Game<'_>, state: &Rc<RefCell<State>>) {
    clear_blips(g, state);
    let marks = blip_marks(state);
    if marks.is_empty() {
        return;
    }
    // Before the player is in the world the map isn't up yet: the tick makes them later.
    if g.player().and_then(|p| p.position()).is_err() {
        viper::log!("aircraft-tools: spot blips wait until you're in the world");
        return;
    }
    let mut made = Vec::new();
    let mut failed = false;
    for (at, name) in marks {
        match g.add_blip(BLIP_KIND, at) {
            Ok(b) => {
                let _ = g.set_blip_name(b, &name);
                let _ = g.set_blip_style(b, BLIP_COLOUR, true);
                viper::log!(
                    "aircraft-tools: blip {} for {name} at ({:.1}, {:.1}, {:.1}), blips in use {:?}",
                    b.id(),
                    at.x,
                    at.y,
                    at.z,
                    g.blip_count()
                );
                made.push(b);
            }
            Err(e) => {
                failed = true;
                viper::log!("aircraft-tools: no blip for {name}: {e}");
            }
        }
    }
    {
        let mut st = state.borrow_mut();
        st.hangar.blip_fails = if failed { st.hangar.blip_fails + 1 } else { 0 };
        st.hangar.blips = made.clone();
    }
    if made.is_empty() {
        return;
    }
    // Once, a moment later: what the game holds for them (styles applied, still there). The
    // framework's "applied" byte is 0 at rest (the game sets it only while it applies queued
    // changes), so it says nothing about whether the blip shows.
    let s = Rc::clone(state);
    g.after(BLIP_CHECK_MS, move |g| {
        check_blips(g, &s, &made);
        Ok(())
    });
}

fn check_blips(g: &Game<'_>, state: &Rc<RefCell<State>>, made: &[Blip]) {
    // A newer refresh replaced these: that one checks its own.
    if state.borrow().hangar.blips != made {
        return;
    }
    for b in made {
        let styles: Vec<String> = g.blip_styles(*b).iter().map(|t| format!("{:08x}", t.0)).collect();
        let applied = g.blip_styles(*b).contains(&BLIP_COLOUR);
        viper::log!(
            "aircraft-tools: blip {} check: exists {}, styles [{}] (colour applied: {applied}), {:?}",
            b.id(),
            g.blip_exists(*b),
            styles.join(" "),
            g.blip_info(*b)
        );
    }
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
        stop_watch(g, state);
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
        let live = hg.live.clone();
        hg.handed.retain(|h| live.iter().any(|(_, lh)| lh == h));
        jobs
    };
    for (o, spot) in jobs {
        spawn_on_spot(g, state, &o, &spot);
    }
    // The game may lock a vehicle again (when it streams it back in, say): an owned one near the
    // player that isn't open to them is handed over again.
    let handed = state.borrow().hangar.handed.clone();
    let near: Vec<ScriptHandle> = {
        let st = state.borrow();
        st.hangar
            .live
            .iter()
            .filter(|(id, _)| st.hangar.live_vehicle(g, *id).is_some())
            .map(|(_, h)| *h)
            .collect()
    };
    for h in near {
        let Some(v) = g.vehicle_from_handle(h) else { continue };
        if !handed.contains(&h) {
            continue;
        }
        if v.position().is_ok_and(|p| p.distance(here) <= SPAWN_RADIUS_M) && !is_secured(access(g, &v)) {
            secure(g, &v, "locked again");
        }
    }
    // A spot blip the game dropped is put back; blips that waited for the world are made now.
    let (lost, missing) = {
        let st = state.borrow();
        let hg = &st.hangar;
        let lost = hg.blips_on && hg.blips.iter().any(|b| !g.blip_exists(*b));
        (lost, hg.blips_on && hg.blips.is_empty() && hg.blip_fails < BLIP_FAILS)
    };
    if lost {
        viper::log!("aircraft-tools: a spot blip was gone; putting the blips back");
        refresh_blips(g, state);
    } else if missing && !blip_marks(state).is_empty() {
        make_blips(g, state);
    }
    near_check(g, state, &me, here);
}

// ---------------------------------------------------------------------------
// Getting in
// ---------------------------------------------------------------------------

/// The nearest owned aircraft out in the world within `radius` of `here`: (owned id, label,
/// vehicle handle, distance).
fn nearest_owned(g: &Game<'_>, state: &Rc<RefCell<State>>, here: Vec3, radius: f32) -> Option<(u32, String, ScriptHandle, f32)> {
    let st = state.borrow();
    let hg = &st.hangar;
    hg.live
        .iter()
        .filter_map(|&(id, h)| {
            let v = hg.live_vehicle(g, id)?;
            let (d, _) = hull_distance(&v, here)?;
            (d <= radius).then(|| (id, hg.owned(id).map(|o| o.label.clone()).unwrap_or_default(), h, d))
        })
        .min_by(|a, b| a.3.partial_cmp(&b.3).unwrap_or(core::cmp::Ordering::Equal))
}

/// What the log says about the player's access to an aircraft.
fn access_line(g: &Game<'_>, v: &Vehicle<'_>) -> String {
    let flags = access(g, v)
        .map(|(lock, stolen, drivable)| format!("lock {lock} ({}), stolen {stolen}, drivable {drivable}", lock_name(lock)))
        .unwrap_or_else(|| String::from("access unreadable"));
    let hp = v.health().map(|(hp, max)| format!("{hp:.0}/{max:.0}")).unwrap_or_else(|_| String::from("?"));
    format!("{flags}, health {hp}, handle {:?}", v.handle().ok())
}

fn lock_name(lock: i32) -> &'static str {
    match lock {
        0 => "none",
        1 => "unlocked",
        2 => "locked",
        3 => "locked out player only",
        4 => "locked player inside",
        5 => "locked initially",
        6 => "force shut doors",
        7 => "can be broken into",
        8 => "can be broken into persist",
        9 => "skip get-in",
        10 => "cannot enter",
        _ => "other",
    }
}

/// On each tick: logs the access state once per approach, and runs the enter watch while the
/// player is on foot next to an owned aircraft.
fn near_check(g: &Game<'_>, state: &Rc<RefCell<State>>, me: &viper::Ped<'_>, here: Vec3) {
    let on_foot = matches!(me.vehicle(), Ok(None));
    if !on_foot {
        state.borrow_mut().hangar.last_in_vehicle_ms = g.now_ms();
    }
    let near = if on_foot { nearest_owned(g, state, here, NEAR_LOG_M) } else { None };
    match &near {
        Some((id, label, h, d)) => {
            let first = !state.borrow().hangar.near_logged.contains(id);
            if first {
                state.borrow_mut().hangar.near_logged.push(*id);
                if let Some(v) = g.vehicle_from_handle(*h) {
                    let hull = Hull::of(&v).map(|b| b.line()).unwrap_or_else(|| String::from("hull unreadable"));
                    viper::log!("aircraft-tools: you're {d:.1} m from {label} (from its hull; {hull}): {}", access_line(g, &v));
                }
            }
        }
        None => state.borrow_mut().hangar.near_logged.clear(),
    }
    let want_watch = near.as_ref().is_some_and(|n| n.3 <= WATCH_RADIUS_M);
    let have = state.borrow().hangar.watch.is_some();
    if want_watch && !have {
        let s = Rc::clone(state);
        let id = g.every(WATCH_MS, move |g| {
            watch_enter(g, &s);
            Ok(Flow::Continue)
        });
        let mut st = state.borrow_mut();
        st.hangar.watch = Some(id);
        // Taken as held until it is seen released: a press still held from getting out (or from
        // anything else) is not a new press.
        st.hangar.ctrl_down = true;
        crate::presses::arm();
        viper::log!(
            "aircraft-tools: watching Enter / Triangle near {} (press reader thread: {})",
            near.as_ref().map(|n| n.1.as_str()).unwrap_or(""),
            if crate::presses::thread_running() { "running" } else { "unavailable, game enter control only" }
        );
    } else if !want_watch && have {
        stop_watch(g, state);
    }
}

fn stop_watch(g: &Game<'_>, state: &Rc<RefCell<State>>) {
    if let Some(id) = state.borrow_mut().hangar.watch.take() {
        g.cancel(id);
        crate::presses::disarm();
    }
}

/// An aircraft's footprint: its model's bounding box placed where the aircraft stands, so the
/// distance to it is the distance to the nearest door or side, not to the model's origin (which
/// for a big helicopter is metres inside the cabin).
#[derive(Clone, Copy, Debug)]
pub struct Hull {
    pub at: Vec3,
    pub right: Vec3,
    pub fwd: Vec3,
    pub min: Vec3,
    pub max: Vec3,
}

/// Where the model's bounding box is in the archetype, min `x y z` at +0x30 and max at +0x40 (16-byte
/// vectors; +0x20 is the bounding sphere's centre and radius). Measured on a Volatus spawned in game:
/// min (-6.28, -8.36, -1.84), max (6.24, 7.10, 2.96), sphere radius 10.2.
const ARCH_BOX_MIN: usize = 0x30;
const ARCH_BOX_MAX: usize = 0x40;
/// The entity's archetype pointer.
const ENTITY_ARCHETYPE: usize = 0x20;

/// Whether `min`/`max` look like a vehicle's bounding box: the origin inside it, every side under
/// 60 m and over 0.2 m.
pub fn plausible_box(min: Vec3, max: Vec3) -> bool {
    let ok = |lo: f32, hi: f32| lo.is_finite() && hi.is_finite() && lo < 0.0 && hi > 0.0 && hi - lo > 0.2 && hi - lo < 60.0;
    ok(min.x, max.x) && ok(min.y, max.y) && ok(min.z, max.z)
}

impl Hull {
    pub fn of(v: &Vehicle<'_>) -> Option<Hull> {
        let at = v.position().ok()?;
        let b = v.basis().ok()?;
        let (min, max) = model_box(v.address())?;
        Some(Hull { at, right: b[0], fwd: b[1], min, max })
    }

    /// The point of the footprint nearest to `p`, on the ground plane (z of `p`), and the ground
    /// distance to it (0 inside).
    pub fn nearest(&self, p: Vec3) -> (Vec3, f32) {
        let (dx, dy) = (p.x - self.at.x, p.y - self.at.y);
        let rn = flat_len(self.right.x, self.right.y).max(1e-3);
        let fwn = flat_len(self.fwd.x, self.fwd.y).max(1e-3);
        let (rx, ry) = (self.right.x / rn, self.right.y / rn);
        let (fx, fy) = (self.fwd.x / fwn, self.fwd.y / fwn);
        let lx = dx * rx + dy * ry;
        let ly = dx * fx + dy * fy;
        let cx = lx.clamp(self.min.x, self.max.x);
        let cy = ly.clamp(self.min.y, self.max.y);
        let q = Vec3::new(self.at.x + cx * rx + cy * fx, self.at.y + cx * ry + cy * fy, p.z);
        (q, flat_len(lx - cx, ly - cy))
    }

    /// The point of the aircraft's fore-aft centre line (its fuselage axis, from tail to nose) nearest
    /// to `p`: beside the cabin, the point straight across from the player.
    pub fn axis_point(&self, p: Vec3) -> Vec3 {
        let fwn = flat_len(self.fwd.x, self.fwd.y).max(1e-3);
        let (fx, fy) = (self.fwd.x / fwn, self.fwd.y / fwn);
        let ly = ((p.x - self.at.x) * fx + (p.y - self.at.y) * fy).clamp(self.min.y, self.max.y);
        Vec3::new(self.at.x + ly * fx, self.at.y + ly * fy, p.z)
    }

    pub fn line(&self) -> String {
        format!(
            "box {:.1} x {:.1} x {:.1} m",
            self.max.x - self.min.x,
            self.max.y - self.min.y,
            self.max.z - self.min.z
        )
    }
}

/// The model's bounding box (min, max in the model's own axes), read from its archetype, or `None`
/// when it doesn't look like one.
fn model_box(entity: usize) -> Option<(Vec3, Vec3)> {
    if entity == 0 {
        return None;
    }
    // SAFETY: a live entity's archetype pointer and two vectors inside the archetype, read only;
    // the result is checked before use.
    unsafe {
        use core::ptr::read_volatile as rd;
        let arch = rd((entity + ENTITY_ARCHETYPE) as *const usize);
        if arch < 0x10000 || arch % 8 != 0 {
            return None;
        }
        let v = |o: usize| Vec3::new(rd((arch + o) as *const f32), rd((arch + o + 4) as *const f32), rd((arch + o + 8) as *const f32));
        let (min, max) = (v(ARCH_BOX_MIN), v(ARCH_BOX_MAX));
        plausible_box(min, max).then_some((min, max))
    }
}

/// Ground distance from `p` to the vehicle (to its footprint when the model's box is readable, else
/// to its origin less [`HULL_FALLBACK_M`]), and the point the player has to face: the nearest point
/// of its fuselage axis (its origin without a box).
fn hull_distance(v: &Vehicle<'_>, p: Vec3) -> Option<(f32, Vec3)> {
    match Hull::of(v) {
        Some(h) => Some((h.nearest(p).1, h.axis_point(p))),
        None => {
            let at = v.position().ok()?;
            Some(((flat_len(at.x - p.x, at.y - p.y) - HULL_FALLBACK_M).max(0.0), at))
        }
    }
}

/// Whether an enter press counts as trying to get into the aircraft: the player within
/// [`ASSIST_REACH_M`] of its footprint, the camera turned towards it (the game picks what to enter
/// ahead of the camera) and the player not turned away from it, measured to the nearest point of
/// its fuselage axis or to its centre, whichever is more in front; and no other vehicle nearer.
pub fn is_enter_attempt(me: Vec3, me_fwd: Vec3, cam_fwd: Vec3, hull_d: f32, targets: &[Vec3], other_nearer: bool) -> Result<(), &'static str> {
    if other_nearer {
        return Err("another vehicle is nearer");
    }
    if hull_d > ASSIST_REACH_M {
        return Err("too far from the aircraft");
    }
    let toward = |f: Vec3, cos: f32| {
        let n = flat_len(f.x, f.y);
        n > 1e-3
            && targets.iter().any(|t| {
                let (dx, dy) = (t.x - me.x, t.y - me.y);
                let d = flat_len(dx, dy);
                d < 0.05 || (f.x * dx + f.y * dy) / (n * d) >= cos
            })
    };
    if !toward(cam_fwd, ASSIST_CAM_COS) {
        return Err("camera turned away from it");
    }
    if !toward(me_fwd, ASSIST_FACING_COS) {
        return Err("you're turned away from it");
    }
    Ok(())
}

/// Whether the follow-up seats the player: still on foot, still within reach and facing the
/// aircraft, and not moved off since the press.
pub fn should_seat(on_foot: bool, moved_m: f32, still_attempt: bool) -> bool {
    on_foot && moved_m <= ENTER_STAY_M && still_attempt
}

fn flat_len(x: f32, y: f32) -> f32 {
    let q = x * x + y * y;
    if q <= 0.0 {
        return 0.0;
    }
    // Newton steps on the square root; no_std has no f32::sqrt.
    let mut r = if q > 1.0 { q } else { 1.0 };
    for _ in 0..20 {
        r = 0.5 * (r + q / r);
    }
    r
}

/// Where the player stands, the distance to the aircraft `h`'s footprint, and whether an enter
/// press now counts as an attempt at it (`Err`: why not).
fn attempt_at(g: &Game<'_>, h: ScriptHandle) -> Option<(Vec3, f32, Result<(), &'static str>)> {
    let me = g.player().ok()?;
    let here = me.position().ok()?;
    let v = g.vehicle_from_handle(h)?;
    let at = v.position().ok()?;
    let (d, q) = hull_distance(&v, here)?;
    // Another vehicle closer than the aircraft (both to their footprints): the press is for that one.
    let other_nearer = g
        .nearby_vehicles(d + 15.0)
        .unwrap_or_default()
        .iter()
        .any(|o| o.handle().ok() != Some(h) && hull_distance(o, here).is_some_and(|(od, _)| od + 0.5 < d));
    let me_fwd = me.basis().ok()?[1];
    let cam_fwd = viper::camera::direction(g.gameplay_camera().rotation);
    Some((here, d, is_enter_attempt(here, me_fwd, cam_fwd, d, &[q, at], other_nearer)))
}

/// The fast part: every enter press seen near an owned aircraft (keyboard Enter, pad Y/Triangle from
/// any source, or the game's enter control; see [`crate::presses`]) is logged with what came of it.
/// A clear press at the aircraft (see [`is_enter_attempt`]) is followed up: if the game hasn't put
/// the player in after the grace and they are still standing there facing it, the mod seats them
/// (when Enter Button Gets You In is on).
fn watch_enter(g: &Game<'_>, state: &Rc<RefCell<State>>) {
    let ctrl = viper::controls::pressed(g, viper::controls::ENTER) || viper::controls::just_pressed(g, viper::controls::ENTER);
    let now = g.now_ms();
    let was = core::mem::replace(&mut state.borrow_mut().hangar.ctrl_down, ctrl);
    let mut src = crate::presses::take();
    if ctrl && !was {
        src |= crate::presses::SRC_GAME_CONTROL;
    }
    if src == 0 {
        return;
    }
    let (last, pending, auto, out_ms) = {
        let mut st = state.borrow_mut();
        let hg = &mut st.hangar;
        let last = core::mem::replace(&mut hg.last_press_ms, now);
        (last, hg.enter_pending, hg.auto_get_in, hg.last_in_vehicle_ms)
    };
    // One physical press can reach several sources a tick apart (the key, the game's control).
    if now.saturating_sub(last) < PRESS_MERGE_MS {
        return;
    }
    let what = crate::presses::names(src);
    let Ok(me) = g.player() else { return };
    if !matches!(me.vehicle(), Ok(None)) {
        state.borrow_mut().hangar.last_in_vehicle_ms = now;
        viper::log!("aircraft-tools: enter press ({what}) ignored: you're in a vehicle");
        return;
    }
    if viper::host::any_menu_blocking() {
        viper::log!("aircraft-tools: enter press ({what}) ignored: a mod menu is open");
        return;
    }
    let since_out = now.saturating_sub(out_ms);
    if out_ms != 0 && since_out < EXIT_SETTLE_MS {
        viper::log!("aircraft-tools: enter press ({what}) ignored: you got out {since_out} ms ago");
        return;
    }
    if pending {
        viper::log!("aircraft-tools: enter press ({what}) ignored: the last press is still being followed up");
        return;
    }
    let Ok(here) = me.position() else { return };
    let Some((id, label, h, d)) = nearest_owned(g, state, here, WATCH_RADIUS_M) else {
        viper::log!("aircraft-tools: enter press ({what}) ignored: no owned aircraft within {WATCH_RADIUS_M:.0} m");
        return;
    };
    let Some((at, _, attempt)) = attempt_at(g, h) else { return };
    let Some(v) = g.vehicle_from_handle(h) else { return };
    if let Err(why) = attempt {
        viper::log!("aircraft-tools: enter press ({what}) {d:.1} m from {label}'s hull: not counted, {why}; left to the game");
        return;
    }
    let made = state.borrow().hangar.made.contains(&h);
    let grace = if made { MADE_GRACE_MS } else { ENTER_GRACE_MS };
    viper::log!(
        "aircraft-tools: enter press ({what}) {d:.1} m from {label}'s hull, facing it: counted (spawned by this mod: {made}, auto get in {auto}): {}",
        access_line(g, &v)
    );
    state.borrow_mut().hangar.enter_pending = true;
    let s = Rc::clone(state);
    g.after(grace, move |g| {
        s.borrow_mut().hangar.enter_pending = false;
        let me = g.player()?;
        if let Some(now) = me.vehicle()? {
            let ours = now.handle().ok() == Some(h);
            viper::log!("aircraft-tools: in a vehicle after the enter press ({})", if ours { "the aircraft: the game let you in" } else { "another one" });
            return Ok(());
        }
        let Some(v) = g.vehicle_from_handle(h) else { return Ok(()) };
        let (now_at, still) = attempt_at(g, h).map(|(p, _, a)| (p, a)).unwrap_or((at, Err("aircraft gone")));
        let moved = now_at.distance(at);
        viper::log!(
            "aircraft-tools: still on foot {grace} ms after the enter press ({}); moved {moved:.1} m, still at it: {}, auto get in {auto}",
            access_line(g, &v),
            match still { Ok(()) => "yes", Err(w) => w }
        );
        if auto && should_seat(true, moved, still.is_ok()) {
            get_in_vehicle(g, &s, id, h, "enter press");
        }
        Ok(())
    });
}

/// Puts the player in the pilot's seat of an owned aircraft that is out in the world (menu: Get
/// In). Returns whether it was there to get into.
pub fn get_in(g: &Game<'_>, state: &Rc<RefCell<State>>, id: u32) -> bool {
    let h = state.borrow().hangar.live.iter().find(|(i, _)| *i == id).map(|(_, h)| *h);
    match h.filter(|_| state.borrow().hangar.live_vehicle(g, id).is_some()) {
        Some(h) => {
            get_in_vehicle(g, state, id, h, "menu");
            true
        }
        None => false,
    }
}

fn get_in_vehicle(g: &Game<'_>, state: &Rc<RefCell<State>>, id: u32, h: ScriptHandle, why: &str) {
    if let Some(v) = g.vehicle_from_handle(h) {
        hand_over(g, state, &v, why);
    }
    // A pending walk-in task would take the player straight back out of the seat.
    if let Ok(me) = g.player() {
        let _ = me.clear_tasks();
    }
    seat_pilot(g, id, h, 0);
}

fn seat_pilot(g: &Game<'_>, id: u32, h: ScriptHandle, attempt: u32) {
    let Some(v) = g.vehicle_from_handle(h) else { return };
    let Ok(me) = g.player() else { return };
    if me.vehicle().ok().flatten().is_some_and(|x| x.handle().ok() == Some(h)) {
        return;
    }
    let r = me.enter(&v);
    viper::log!("aircraft-tools: seating you in #{id} (try {}): {r:?}", attempt + 1);
    match r {
        Ok(()) => {}
        Err(_) if attempt + 1 < SEAT_TRIES => {
            g.after(SEAT_RETRY_MS, move |g| {
                seat_pilot(g, id, h, attempt + 1);
                Ok(())
            });
        }
        Err(e) => {
            let _ = g.notify(&format!("Couldn't get you in: {e}"));
        }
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
            if let Some(v) = g.vehicle_from_handle(h) {
                hand_over(g, state, &v, "found on its spot");
            }
            return;
        }
    }
    if !on_spot.is_empty() {
        return;
    }
    match g.spawn_vehicle(Model::from_hash(o.model), spot.at, spot.heading) {
        Ok(v) => {
            let Ok(h) = v.handle() else { return };
            {
                let mut st = state.borrow_mut();
                st.hangar.set_live(o.id, h);
                st.hangar.made.retain(|m| g.vehicle_from_handle(*m).is_some());
                st.hangar.made.push(h);
            }
            viper::log!("aircraft-tools: {} waits at {}", o.label, spot.name);
            // Not at once: the vehicle commands read components the world manager is still setting up
            // right after the spawn (one of them crashed the game on a fresh vehicle in testing).
            let s = Rc::clone(state);
            g.after(SECURE_DELAY_MS, move |g| {
                if let Some(v) = g.vehicle_from_handle(h) {
                    hand_over(g, &s, &v, "spawned");
                }
                Ok(())
            });
            match o.look.clone() {
                Some(look) => restore_look(g, h, look, o.label.clone()),
                None => {
                    viper::log!(
                        "aircraft-tools: {} has no saved look (registered before 0.4.2): park it again to save it",
                        o.label
                    );
                    log_items(g, h, &o.label);
                }
            }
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
    stop_watch(g, state);
    clear_blips(g, state);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, y: f32) -> Vec3 {
        Vec3::new(x, y, 0.0)
    }

    /// A Volatus-sized footprint at the origin, nose north: 3.4 m wide, 15.8 m long.
    fn heli() -> Hull {
        Hull {
            at: v(0.0, 0.0),
            right: v(1.0, 0.0),
            fwd: v(0.0, 1.0),
            min: Vec3::new(-1.7, -9.0, -1.0),
            max: Vec3::new(1.7, 6.8, 3.5),
        }
    }

    #[test]
    fn hull_distance_is_to_the_nearest_side() {
        let h = heli();
        // At the left cabin door, 1 m out from the side: 1 m, though 2.7 m from the origin.
        let (q, d) = h.nearest(v(-2.7, 1.0));
        assert!((d - 1.0).abs() < 1e-3 && (q.x + 1.7).abs() < 1e-3 && (q.y - 1.0).abs() < 1e-3);
        // Behind the tail boom.
        assert!((h.nearest(v(0.0, -10.0)).1 - 1.0).abs() < 1e-3);
        // Inside: 0.
        assert_eq!(h.nearest(v(0.5, 2.0)).1, 0.0);
        // Turned 90 deg (nose east): the side is now north/south.
        let mut e = heli();
        e.right = v(0.0, -1.0);
        e.fwd = v(1.0, 0.0);
        assert!((e.nearest(v(1.0, 2.7)).1 - 1.0).abs() < 1e-3);
        // Diagonal off a corner.
        assert!((h.nearest(v(4.7, 10.8)).1 - 5.0).abs() < 1e-3);
        // The axis point beside the cabin is straight across, and clamped to the tail and nose.
        let q = h.axis_point(v(-4.0, 1.0));
        assert!(q.x.abs() < 1e-3 && (q.y - 1.0).abs() < 1e-3);
        assert!((h.axis_point(v(0.0, 20.0)).y - 6.8).abs() < 1e-3);
    }

    #[test]
    fn enter_attempt_needs_reach_camera_and_facing() {
        let me = v(0.0, 0.0);
        let north = v(0.0, 1.0);
        let east = v(1.0, 0.0);
        // Door 1.5 m ahead (the hull's nearest point), its centre 3 m ahead and 2 m to the side.
        let t = [v(0.0, 1.5), v(2.0, 3.0)];
        assert_eq!(is_enter_attempt(me, north, north, 1.5, &t, false), Ok(()));
        // Facing the centre but not the nearest point also counts (a long cabin seen at an angle).
        let t2 = [v(-1.5, 0.0), v(1.0, 3.0)];
        assert_eq!(is_enter_attempt(me, north, north, 1.5, &t2, false), Ok(()));
        // Too far from the hull.
        assert!(is_enter_attempt(me, north, north, 2.0, &t, false).is_err());
        // Camera turned away (the game picks what to enter ahead of the camera).
        assert!(is_enter_attempt(me, north, v(0.0, -1.0), 1.5, &t, false).is_err());
        assert!(is_enter_attempt(me, north, v(-1.0, 0.0), 1.5, &t, false).is_err());
        // Player facing away from it while the camera looks at it.
        assert_eq!(is_enter_attempt(me, v(0.0, -1.0), north, 1.5, &t, false), Err("you're turned away from it"));
        // Player beside it, turned along the side (90 deg to the door): camera on it counts.
        assert_eq!(is_enter_attempt(me, east, north, 1.0, &[v(0.0, 1.0), v(0.0, 3.0)], false), Ok(()));
        // Another vehicle nearer: the press is for that one.
        assert!(is_enter_attempt(me, north, north, 1.5, &t, true).is_err());
        // Standing against it (on the hull point): counts.
        assert_eq!(is_enter_attempt(me, north, north, 0.0, &[me, v(0.0, 3.0)], false), Ok(()));
        // A camera looking straight down has no ground direction: doesn't count.
        assert!(is_enter_attempt(me, north, Vec3::new(0.0, 0.0, -1.0), 1.5, &t, false).is_err());
    }

    #[test]
    fn plausible_boxes_only() {
        assert!(plausible_box(Vec3::new(-1.7, -9.0, -1.0), Vec3::new(1.7, 6.8, 3.5)));
        assert!(!plausible_box(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0)));
        assert!(!plausible_box(Vec3::new(-1e9, -9.0, -1.0), Vec3::new(1.7, 6.8, 3.5)));
        assert!(!plausible_box(Vec3::new(-1.7, -9.0, f32::NAN), Vec3::new(1.7, 6.8, 3.5)));
    }

    #[test]
    fn seat_only_when_still_there() {
        assert!(should_seat(true, 0.2, true));
        assert!(!should_seat(false, 0.2, true));
        assert!(!should_seat(true, 3.0, true));
        assert!(!should_seat(true, 0.2, false));
    }

    #[test]
    fn flat_len_is_a_square_root() {
        for (x, y, want) in [(3.0f32, 4.0f32, 5.0f32), (0.0, 0.0, 0.0), (0.3, 0.4, 0.5), (120.0, 50.0, 130.0)] {
            assert!((flat_len(x, y) - want).abs() < 1e-3, "{x} {y}");
        }
    }

    #[test]
    fn settle_and_grace_are_sane() {
        assert!(EXIT_SETTLE_MS >= 1000 && PRESS_MERGE_MS < EXIT_SETTLE_MS);
        assert!(MADE_GRACE_MS < ENTER_GRACE_MS);
        assert!(ASSIST_REACH_M < WATCH_RADIUS_M);
    }

    #[test]
    fn owned_round_trips() {
        let o = Owned {
            id: 7,
            model: 0x1234_5678_9abc_def0,
            label: String::from("Sea Sparrow; Mk II"),
            spot: Some(3),
            look: None,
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
        let want = Owned { id: 4, model: 0xabc, label: String::from("Buzzard; Attack"), spot: Some(2), look: None };
        assert_eq!(decode_owned(4, "abc;2;deadbeef,10;Buzzard; Attack"), Some(want.clone()));
        assert_eq!(decode_owned(4, "abc;2;not hex!;Buzzard; Attack"), Some(want.clone()));
        // Rewritten without a loadout, in the layout 0.3.x reads as "no items".
        assert_eq!(encode_owned(&want), "abc;2;;Buzzard; Attack");
    }

    #[test]
    fn look_round_trips() {
        let l = Look { tint: Some((255, 8, 0)), items: alloc::vec![0xdead_beef, 0x12, 0] };
        assert_eq!(encode_look(&l), "ff0800;deadbeef,12,0");
        assert_eq!(decode_look(&encode_look(&l)), Some(l));
        let bare = Look { tint: None, items: Vec::new() };
        assert_eq!(encode_look(&bare), "-;");
        assert_eq!(decode_look("-;"), Some(bare));
        assert_eq!(decode_look("ff08;1"), None);
        assert_eq!(decode_look("ff0800;zz"), None);
        assert_eq!(decode_look("ff0800"), None);
    }

    #[test]
    fn look_changes_only_touch_allowed_items() {
        // Spawned with livery 2 and part 9; saved with livery 1 and part 9; 77 isn't allowed.
        let allowed = [(1, false), (2, true), (9, true), (5, false)];
        let (remove, add) = look_changes(&allowed, &[1, 9, 77]);
        assert_eq!(remove, [2]);
        assert_eq!(add, [1]);
        assert_eq!(look_changes(&allowed, &[2, 9]), (Vec::new(), Vec::new()));
        assert!(is_secured(Some((1, false, true))) && is_secured(Some((0, false, false))));
        assert!(!is_secured(Some((2, false, true))) && !is_secured(Some((1, true, true))) && !is_secured(None));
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
