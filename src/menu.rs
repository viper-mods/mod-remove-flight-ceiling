//! The Aircraft Tools menu: a top page with one section per feature group. Each section's first
//! row switches the whole group on or off.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

use viper::catalog::VehicleModel;
use viper::menu::{Event, Menu, MenuHandler, Page, Row};
use viper::{Game, Result, VehicleCustomItem};

use crate::{current_vehicle, flight, weapons, State};

const PAGE_MAIN: u32 = 0;
const PAGE_FLIGHT: u32 = 1;
const PAGE_WEAPONS: u32 = 2;
const PAGE_PRIORITY: u32 = 3;
const PAGE_CUSTOM: u32 = 4;
const PAGE_SLOT: u32 = 5;
const PAGE_OTHER: u32 = 6;
const PAGE_UNNAMED: u32 = 7;

// Top page.
const ROW_FLIGHT: usize = 0;
const ROW_WEAPONS: usize = 1;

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

pub struct ToolsMenu {
    state: Rc<RefCell<State>>,
    root: Root,
}

impl ToolsMenu {
    pub fn new(state: Rc<RefCell<State>>, root: Root) -> Self {
        Self { state, root }
    }

    fn build_main(&self, g: &Game<'_>) -> Page {
        // Page titles show about 20 characters: live values go in a row's detail instead.
        Page::new(
            PAGE_MAIN,
            "Aircraft Tools",
            vec![
                Row::submenu("Flight Ceiling & Altitude HUD")
                    .detail(altitude_hint(g))
                    .description("No ~850m ceiling, no stalls, altitude readout, lift boost"),
                Row::submenu("Weaponized Aircraft")
                    .description("Spawn military aircraft and equip their weapons and mods"),
            ],
        )
    }

    fn build_flight(&self, g: &Game<'_>) -> Page {
        let st = self.state.borrow();
        let mut rows = vec![
            Row::toggle("Flight Ceiling & Altitude HUD", st.flight_enabled)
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
                Row::submenu(format!("Current Aircraft Weapons & Mods ({target_hint})")),
                Row::submenu(format!("All Other Aircraft ({})", st.other_list.len())),
                Row::submenu(format!(
                    "Unnamed / Mission Variants ({})",
                    st.unnamed_list.len()
                )),
                Row::toggle("Auto-Equip All Custom Items on Spawn", st.auto_equip_all),
                Row::action("Dump Aircraft Catalog & Target Items to viper.log"),
            ]);
        }
        Page::new(PAGE_WEAPONS, "Weaponized Aircraft", rows)
    }

    fn build_vehicle_page(&self, page_id: u32, title: &str, list: &[VehicleModel]) -> Page {
        let rows: Vec<Row> = if list.is_empty() {
            vec![Row::action("No matching models found in catalog")]
        } else {
            list.iter()
                .map(|vm| {
                    Row::action(format!(
                        "{}  [{:#010x}]",
                        vm.label(),
                        vm.model.hash() as u32
                    ))
                })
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
                vec![Row::action(
                    "Get in or stand within 35m of an aircraft first",
                )],
            );
        };

        let installed = items.iter().filter(|i| i.installed).count();
        let mut slots: Vec<u32> = items.iter().map(|i| i.slot).collect();
        slots.sort_unstable();
        slots.dedup();

        let mut rows = vec![
            Row::action(format!(
                "Equip ALL Allowed Items ({installed}/{} installed)",
                items.len()
            )),
            Row::action("Remove ALL Custom Items"),
        ];
        for &slot in &slots {
            let total_s = items.iter().filter(|i| i.slot == slot).count();
            let inst_s = items
                .iter()
                .filter(|i| i.slot == slot && i.installed)
                .count();
            rows.push(Row::submenu(format!(
                "Slot {slot}  ({inst_s}/{total_s} installed)"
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

/// Characters of a page title that fit on screen.
const TITLE_CHARS: usize = 19;

/// `prefix` + `name`, with `name` shortened (and an ellipsis) so the whole fits in a title.
fn short_title(prefix: &str, name: &str) -> String {
    let room = TITLE_CHARS.saturating_sub(prefix.chars().count());
    if name.chars().count() <= room {
        return format!("{prefix}{name}");
    }
    let cut: String = name.chars().take(room.saturating_sub(1)).collect();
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
}
