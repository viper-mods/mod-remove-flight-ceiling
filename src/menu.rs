//! The Aircraft Tools menu: a top page with one section per feature group. Each section's first
//! row switches the whole group on or off.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

use viper::catalog::VehicleModel;
use viper::menu::{Event, Input, Menu, MenuHandler, Page, Row};
use viper::{Game, Result, VehicleCustomItem};

use crate::{current_vehicle, flight, hangar, hotas, weapons, State};

const PAGE_MAIN: u32 = 0;
const PAGE_FLIGHT: u32 = 1;
const PAGE_WEAPONS: u32 = 2;
const PAGE_PRIORITY: u32 = 3;
const PAGE_CUSTOM: u32 = 4;
const PAGE_SLOT: u32 = 5;
const PAGE_OTHER: u32 = 6;
const PAGE_UNNAMED: u32 = 7;
const PAGE_HANGAR: u32 = 8;
const PAGE_OWNED: u32 = 9;
const PAGE_SPOTS: u32 = 10;
const PAGE_SPOT: u32 = 11;
const PAGE_HOTAS: u32 = 12;

// Top page.
const ROW_FLIGHT: usize = 0;
const ROW_WEAPONS: usize = 1;
const ROW_HANGAR: usize = 2;
const ROW_HOTAS: usize = 3;

// Both section pages: row 0 is the section's on/off switch.
const ROW_SECTION_ON: usize = 0;

// Flight Ceiling & Altitude HUD page.
const ROW_TOGGLE_CEILING: usize = 1;
const ROW_TOGGLE_HUD: usize = 2;
const ROW_HUD_VEHICLE_ONLY: usize = 3;
const ROW_SILENCE_STALL: usize = 4;
const ROW_CLIMB_BOOST: usize = 5;
const ROW_BOOST_500M: usize = 6;

// Weaponized Aircraft page.
const ROW_PRIORITY: usize = 1;
const ROW_CUSTOM: usize = 2;
const ROW_OTHER: usize = 3;
const ROW_UNNAMED: usize = 4;
const ROW_AUTO_EQUIP: usize = 5;
const ROW_DUMP_LOG: usize = 6;

// My Hangar page.
const ROW_REGISTER: usize = 1;
const ROW_PARK_HERE: usize = 2;
const ROW_SPOTS: usize = 3;
const ROW_BLIPS: usize = 4;
const ROW_FIRST_OWNED: usize = 5;

// One owned aircraft.
const ROW_SEND_TO_SPOT: usize = 0;
const ROW_ASSIGN_SPOT: usize = 1;
const ROW_MARK_MAP: usize = 2;
const ROW_UNREGISTER: usize = 3;

// One parking spot.
const ROW_SPOT_WAYPOINT: usize = 0;
const ROW_SPOT_RENAME: usize = 1;
const ROW_SPOT_DELETE: usize = 2;

// HOTAS Check.
const ROW_HOTAS_LOG: usize = 0;
/// How often the HOTAS page refreshes its readout.
const HOTAS_REFRESH_MS: u64 = 100;

// Current aircraft weapons page.
const ROW_EQUIP_ALL: usize = 0;
const ROW_REMOVE_ALL: usize = 1;
const ROW_FIRST_SLOT: usize = 2;

/// Where the menu opens.
#[derive(Clone, Copy)]
pub enum Root {
    Main,
    Weapons,
}

/// What picking a spot on the Parking Spots page does.
#[derive(Clone, Copy, PartialEq)]
enum SpotMode {
    Manage,
    /// Gives the spot to this owned aircraft.
    Assign(u32),
}

pub struct ToolsMenu {
    state: Rc<RefCell<State>>,
    root: Root,
    /// Owned aircraft ids in the order the hangar page lists them.
    owned_rows: Vec<u32>,
    /// Spot ids in the order the spots page lists them.
    spot_rows: Vec<u32>,
    spot_mode: SpotMode,
    open_owned: u32,
    open_spot: u32,
    hotas_due: u64,
}

impl ToolsMenu {
    pub fn new(state: Rc<RefCell<State>>, root: Root) -> Self {
        Self {
            state,
            root,
            owned_rows: Vec::new(),
            spot_rows: Vec::new(),
            spot_mode: SpotMode::Manage,
            open_owned: 0,
            open_spot: 0,
            hotas_due: 0,
        }
    }

    fn build_main(&self, g: &Game<'_>) -> Page {
        // Titles fit about 440 px of 40 px bold (some 17 characters) and row labels about 270 px
        // of 19 px text (some 28): live values go in a row's detail instead.
        Page::new(
            PAGE_MAIN,
            "Aircraft Tools",
            vec![
                Row::submenu("Flight Ceiling & HUD")
                    .detail(altitude_hint(g))
                    .description("No ~850m ceiling, no stalls, altitude readout, lift boost"),
                Row::submenu("Weaponized Aircraft")
                    .description("Spawn military aircraft and equip their weapons and mods"),
                Row::submenu("My Hangar")
                    .description("Own aircraft and park them on spots where they wait for you"),
                Row::submenu("HOTAS Check")
                    .description("Live readout of joysticks and throttles (X56 and others)"),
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
                Row::toggle("Altitude HUD Readout", st.hud_enabled)
                    .description("Shows live MSL, AGL, vertical speed (V/S), and speed on screen"),
                Row::toggle("HUD Only in Vehicle", st.hud_vehicle_only)
                    .description("Automatically hides the altitude readout while on foot"),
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

    fn build_weapons(&self, g: &Game<'_>) -> Page {
        let mut st = self.state.borrow_mut();
        let mut rows = vec![Row::toggle("Weaponized Aircraft", st.weapons_enabled)
            .description("Switches this whole section on or off")];
        if st.weapons_enabled {
            weapons::refresh_catalogs(&mut st, g);
            let target_hint = weapons::with_target_vehicle(g, |v| {
                format!("{} items", v.custom_items().map(|c| c.len()).unwrap_or(0))
            })
            .unwrap_or_else(|| String::from("none"));
            rows.extend([
                Row::submenu(format!(
                    "Priority Military Aircraft ({})",
                    st.priority_list.len()
                )),
                Row::submenu(format!("This Aircraft ({target_hint})"))
                    .description("Weapons and mods of the aircraft you're in or within 35 m of"),
                Row::submenu(format!("All Other Aircraft ({})", st.other_list.len())),
                Row::submenu(format!("Mission Variants ({})", st.unnamed_list.len()))
                    .description("Unnamed and mission-only aircraft"),
                Row::toggle("Auto-Equip Mods on Spawn", st.auto_equip_all)
                    .description("Equips all allowed weapons and mods on aircraft you spawn here"),
                Row::action("Dump Catalog to viper.log")
                    .description("Writes the aircraft catalog and the target aircraft's items to viper.log"),
            ]);
        }
        Page::new(PAGE_WEAPONS, "Aircraft Weapons", rows)
    }

    fn build_vehicle_page(&self, page_id: u32, title: &str, list: &[VehicleModel]) -> Page {
        let rows: Vec<Row> = if list.is_empty() {
            vec![Row::action("No matching aircraft")]
        } else {
            list.iter()
                .map(|vm| Row::action(vm.label()).detail(format!("{:#010x}", vm.model.hash() as u32)))
                .collect()
        };
        Page::new(page_id, title, rows)
    }

    fn build_custom_page(&self, g: &Game<'_>) -> Page {
        let mut st = self.state.borrow_mut();
        st.slot_list.clear();

        let Some((vname, items)) = weapons::target_items(g) else {
            return Page::new(
                PAGE_CUSTOM,
                "Weapons & Mods",
                vec![Row::action("Get near an aircraft first")
                    .description("Get in an aircraft or stand within 35 m of one")],
            );
        };

        let installed = items.iter().filter(|i| i.installed).count();
        let mut slots: Vec<u32> = items.iter().map(|i| i.slot).collect();
        slots.sort_unstable();
        slots.dedup();

        let mut rows = vec![
            Row::action("Equip All Items")
                .detail(format!("{installed}/{} on", items.len()))
                .description("Installs every allowed weapon and mod on this aircraft"),
            Row::action("Remove All Custom Items"),
        ];
        for &slot in &slots {
            let total_s = items.iter().filter(|i| i.slot == slot).count();
            let inst_s = items
                .iter()
                .filter(|i| i.slot == slot && i.installed)
                .count();
            rows.push(Row::submenu(format!("Slot {slot} ({inst_s}/{total_s})")).description(format!(
                "{inst_s} of {total_s} items in slot {slot} installed"
            )));
        }
        st.slot_list = slots;

        Page::new(PAGE_CUSTOM, short_title("Mods: ", &vname), rows)
    }

    fn build_slot_page(&self, g: &Game<'_>, slot: u32) -> Page {
        let mut st = self.state.borrow_mut();
        st.open_slot_items.clear();

        let Some((_, items)) = weapons::target_items(g) else {
            return Page::new(
                PAGE_SLOT,
                format!("Slot {slot}"),
                vec![Row::action("No target aircraft nearby")],
            );
        };
        let items: Vec<VehicleCustomItem> = items.into_iter().filter(|i| i.slot == slot).collect();
        let rows: Vec<Row> = items
            .iter()
            .map(|it| Row::toggle(format!("Item {:#010x}", it.hash), it.installed))
            .collect();
        st.open_slot_items = items;
        Page::new(PAGE_SLOT, format!("Slot {slot} Items"), rows)
    }

    fn build_hangar(&mut self, g: &Game<'_>) -> Page {
        let st = self.state.borrow();
        let hg = &st.hangar;
        let mut rows = vec![Row::toggle("My Hangar", hg.enabled)
            .description("Switches owned aircraft and parking spots on or off")];
        self.owned_rows.clear();
        if hg.enabled {
            let target = weapons::with_target_vehicle(g, |v| {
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
        let mut rows = vec![Row::action("Log Devices to viper.log")
            .description("Writes each device's name, ids, axes and buttons to viper.log")];
        if !hotas::available() {
            rows.push(Row::action("Joystick API unavailable"));
            return rows;
        }
        let all = hotas::read_all();
        if all.is_empty() {
            rows.push(Row::action("No joystick found").description(
                "Plug in the stick and throttle; Windows must list them in Game Controllers",
            ));
        }
        for r in &all {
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
            rows.push(
                Row::action(short(&r.name, 26))
                    .detail(format!("{n} axes"))
                    .description(format!("Device {} ({:04x}:{:04x})", r.index + 1, r.vid_pid.0, r.vid_pid.1)),
            );
            rows.push(Row::action("  Axes X Y Z").detail(pick(0)));
            if n > 3 {
                rows.push(Row::action("  Axes R U V").detail(pick(3)));
            }
            rows.push(Row::action("  Buttons").detail(short(&buttons, 12)).description(
                match r.pov {
                    Some(p) => format!("Hat at {} degrees", p / 100),
                    None => String::from("Hat centred"),
                },
            ));
        }
        rows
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

    fn spawn_from(
        &self,
        g: &Game<'_>,
        list: impl FnOnce(&State) -> &Vec<VehicleModel>,
        row: usize,
    ) {
        let vm = list(&self.state.borrow()).get(row).cloned();
        if let Some(vm) = vm {
            weapons::spawn_aircraft(g, &self.state, &vm);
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
                    "Altitude HUD: ON"
                } else {
                    "Altitude HUD: OFF"
                });
            }
            (ROW_HUD_VEHICLE_ONLY, Some(on)) => {
                self.set(g, |st| st.hud_vehicle_only = on);
                let _ = g.notify(if on {
                    "Altitude HUD: Vehicle only"
                } else {
                    "Altitude HUD: Always visible"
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

    fn weapons_event(&mut self, g: &Game<'_>, menu: &mut Menu, row: usize, on: Option<bool>) {
        match (row, on) {
            (ROW_SECTION_ON, Some(on)) => {
                let pending = {
                    let mut st = self.state.borrow_mut();
                    st.weapons_enabled = on;
                    st.save(g);
                    if on {
                        None
                    } else {
                        st.auto_equip_task.take()
                    }
                };
                if let Some(id) = pending {
                    g.cancel(id);
                }
                let _ = g.notify(if on {
                    "Weaponized Aircraft: ON"
                } else {
                    "Weaponized Aircraft: OFF"
                });
                Self::refresh(menu, self.build_weapons(g));
            }
            (ROW_PRIORITY, None) => {
                let list = self.state.borrow().priority_list.clone();
                menu.push(self.build_vehicle_page(
                    PAGE_PRIORITY,
                    "Military Aircraft",
                    &list,
                ));
            }
            (ROW_CUSTOM, None) => menu.push(self.build_custom_page(g)),
            (ROW_OTHER, None) => {
                let list = self.state.borrow().other_list.clone();
                menu.push(self.build_vehicle_page(PAGE_OTHER, "All Other Aircraft", &list));
            }
            (ROW_UNNAMED, None) => {
                let list = self.state.borrow().unnamed_list.clone();
                menu.push(self.build_vehicle_page(
                    PAGE_UNNAMED,
                    "Mission Variants",
                    &list,
                ));
            }
            (ROW_AUTO_EQUIP, Some(on)) => {
                self.set(g, |st| st.auto_equip_all = on);
                let _ = g.notify(if on {
                    "Auto-Equip Custom Items on Spawn: ON"
                } else {
                    "Auto-Equip Custom Items on Spawn: OFF"
                });
            }
            (ROW_DUMP_LOG, None) => weapons::dump_diagnostics(g),
            _ => {}
        }
    }

    fn custom_event(&mut self, g: &Game<'_>, menu: &mut Menu, row: usize) {
        match row {
            ROW_EQUIP_ALL => {
                let _ = match weapons::equip_all_on_target(g) {
                    Ok((added, total)) => {
                        g.notify(&format!("Equipped {added} new items ({total} total)"))
                    }
                    Err(e) => g.notify(&format!("Equip failed: {e}")),
                };
                Self::refresh(menu, self.build_custom_page(g));
            }
            ROW_REMOVE_ALL => {
                let _ = match weapons::remove_all_on_target(g) {
                    Ok((removed, _)) => g.notify(&format!("Removed {removed} custom items")),
                    Err(e) => g.notify(&format!("Remove failed: {e}")),
                };
                Self::refresh(menu, self.build_custom_page(g));
            }
            _ => {
                let slot = self
                    .state
                    .borrow()
                    .slot_list
                    .get(row - ROW_FIRST_SLOT)
                    .copied();
                if let Some(slot) = slot {
                    menu.push(self.build_slot_page(g, slot));
                }
            }
        }
    }

    fn slot_event(&self, g: &Game<'_>, row: usize, on: bool) {
        let Some(it) = self.state.borrow().open_slot_items.get(row).copied() else {
            return;
        };
        weapons::with_target_vehicle(g, |v| {
            let res = if on {
                v.add_custom_item(it.hash)
            } else {
                v.remove_custom_item(it.hash)
            };
            let _ = match res {
                Ok(()) => {
                    let verb = if on { "Installed" } else { "Removed" };
                    viper::log!(
                        "aircraft-tools: {verb} slot={} item={:#010x}",
                        it.slot,
                        it.hash
                    );
                    g.notify(&format!("{verb} item {:#010x}", it.hash))
                }
                Err(e) => g.notify(&format!("Item {:#010x} failed: {e}", it.hash)),
            };
        });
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
        Ok(match self.root {
            Root::Main => self.build_main(g),
            Root::Weapons => self.build_weapons(g),
        })
    }

    fn event(&mut self, g: &Game<'_>, menu: &mut Menu, event: Event) -> Result<()> {
        match event {
            Event::Selected {
                page: PAGE_MAIN,
                row: ROW_FLIGHT,
            } => menu.push(self.build_flight(g)),
            Event::Selected {
                page: PAGE_MAIN,
                row: ROW_WEAPONS,
            } => menu.push(self.build_weapons(g)),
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
                hotas::log_devices();
                menu.push(Page::new(PAGE_HOTAS, "HOTAS Check", Self::hotas_rows()));
            }
            Event::Selected { page: PAGE_HANGAR, row } => self.hangar_event(g, menu, row, None),
            Event::Toggled { page: PAGE_HANGAR, row, on } => {
                self.hangar_event(g, menu, row, Some(on))
            }
            Event::Selected { page: PAGE_OWNED, row } => self.owned_event(g, menu, row),
            Event::Selected { page: PAGE_SPOTS, row } => self.spots_event(g, menu, row),
            Event::Selected { page: PAGE_SPOT, row } => self.spot_event(g, menu, row),
            Event::Selected { page: PAGE_HOTAS, row: ROW_HOTAS_LOG } => {
                let n = hotas::log_devices();
                let _ = g.notify(&format!("Logged {n} device(s) to viper.log"));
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
            Event::Selected {
                page: PAGE_WEAPONS,
                row,
            } => self.weapons_event(g, menu, row, None),
            Event::Toggled {
                page: PAGE_WEAPONS,
                row,
                on,
            } => self.weapons_event(g, menu, row, Some(on)),
            Event::Selected {
                page: PAGE_PRIORITY,
                row,
            } => self.spawn_from(g, |s| &s.priority_list, row),
            Event::Selected {
                page: PAGE_OTHER,
                row,
            } => self.spawn_from(g, |s| &s.other_list, row),
            Event::Selected {
                page: PAGE_UNNAMED,
                row,
            } => self.spawn_from(g, |s| &s.unnamed_list, row),
            Event::Selected {
                page: PAGE_CUSTOM,
                row,
            } => self.custom_event(g, menu, row),
            Event::Toggled {
                page: PAGE_SLOT,
                row,
                on,
            } => self.slot_event(g, row, on),
            _ => {}
        }
        Ok(())
    }

    fn tick(&mut self, g: &Game<'_>, menu: &mut Menu) {
        if menu.page().map(|p| p.id) != Some(PAGE_HOTAS) {
            return;
        }
        let now = g.now_ms();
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
        assert_eq!(short_title("Mods: ", "Buzzard"), "Mods: Buzzard");
        for name in ["Buckingham Luxor Deluxe", "WWWWWWWWWWWWWWWWWWWW", "Mammatus Kite Variant"] {
            let t = short_title("Mods: ", name);
            assert!(t.ends_with('\u{2026}') && title_px(&t) <= TITLE_PX, "{t}");
        }
        assert_eq!(short("Sea Sparrow", 12), "Sea Sparrow");
        assert_eq!(short("Saitek Pro Flight X-56", 12), "Saitek Pro\u{2026}");
        for t in ["My Hangar", "Parking Spots", "Pick a Spot", "HOTAS Check"] {
            assert!(title_px(t) <= TITLE_PX, "{t}");
        }
        for t in ["Aircraft Tools", "Ceiling & HUD", "Aircraft Weapons", "Weapons & Mods", "Military Aircraft", "All Other Aircraft", "Mission Variants"] {
            assert!(title_px(t) <= TITLE_PX, "{t}");
        }
    }
}
