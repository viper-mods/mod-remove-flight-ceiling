# Changelog

## v0.2.3

- Menu text fits on screen. Shorter rows: "Flight Ceiling & HUD", "This Aircraft (N items)",
  "Mission Variants (N)", "Auto-Equip Mods on Spawn", "Dump Catalog to viper.log", "Equip All
  Items" (count on the right) and "Slot N (on/total)". The weapons page is titled "Aircraft
  Weapons", aircraft hashes move to the right of each row, and the details went into the row
  descriptions. Aircraft names in titles are shortened by their real width.

## v0.2.2

- Menu titles fit on screen again: the top page is "Aircraft Tools" (it showed "Aircraft Tools
  (7m M..."), and the live altitude moved to the Flight Ceiling & Altitude HUD row and the
  Climb +500m row. Long page titles are shorter (Ceiling & HUD, Military Aircraft, Mission
  Variants, Weapons & Mods), and a long aircraft name on the Mods page is shortened.

## v0.2.1

- New default key for opening the menu on Weaponized Aircraft: Shift+F9 (was F9), so it no
  longer shares a key with another store mod or with the F5-F12 keys the launcher gives mods'
  menus. A key you set yourself (`weapons_menu`, including the menu key carried over from
  Weaponized Aircrafts) is kept.

## v0.2.0

Remove Flight Ceiling is now **Aircraft Tools**: it absorbs the Weaponized Aircrafts mod
(`weaponized-aircraft` 0.1.0), so everything for flying lives in one mod and one menu.

- One menu (F10) with two sections: **Flight Ceiling & Altitude HUD** (everything this mod did
  before) and **Weaponized Aircraft** (everything Weaponized Aircrafts did: priority military,
  other and unnamed aircraft spawn lists, weapons and mods of the current or nearest aircraft by
  slot, equip or remove all, auto-equip on spawn, catalog dump to `viper.log`).
- Each section has its own on/off switch as its first row, so you can keep only the part you
  want. Both are on by default.
- Hotkeys: F10 (`menu`) opens Aircraft Tools as before. F9, the old Weaponized Aircrafts key, is
  kept as `weapons_menu` and opens the same menu straight on the Weaponized Aircraft section.
  `toggle_flight_ceiling` and `toggle_altitude_hud` stay unbound by default. No key changed.
- Settings carry over: this mod's own settings are kept as they were, and on first start the
  Weaponized Aircrafts "Auto-Equip on Spawn" setting is copied over from that mod's saved store.
  A custom key you had set for the old Weaponized Aircrafts menu is not carried over; set it again
  for `weapons_menu` in Key Bindings.
- Auto-equip after a spawn now runs once 1.2 s later instead of from a timer polling every 200 ms.
- Remove the separate Weaponized Aircrafts mod once you have this version: both would answer F9.

## v0.1.0

- First release built from this repository (moved out of the VIper monorepo, where it was
  `mods/examples/remove-flight-ceiling`). Same behaviour as the store's v0.1.0.
