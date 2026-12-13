# Aircraft Tools

Everything for flying in one menu (F10, rebindable):

- **Flight Ceiling & Live Instrument Panel HUD**: cleanly bypasses GTA VI's 700 m player ceiling,
  2,450 m fallback ceiling, and zone ceilings for your aircraft, keeps engines from stalling or
  taking damage up high, optionally mutes stall alarms, boosts climb, and renders an aircraft-only
  60 FPS Scaleform Instrument Panel (Bottom-Right / Top-Right / Bottom-Left; automatically hidden
  in cars/boats/on foot) showing live IAS (KT & m/s), Mach bar, G-load, MSL / AGL / V/S,
  per-engine live RPM % bars (`E1..E4`), Airbrake & Flaps bars, and active status badges
  (`AB:MIL/ARM/WET`, `REV THR`, `TAXI REV`, `GLIM`, `ENG OFF`, `RWR!`, `TAIL OUT`).
- **Flight Systems (Grouped)**: organized into **Fighter & Aero**, **Airliner & Engines**,
  **Helicopter Flight** (with one-click **Hover (Easy)** vs **Manual (Realistic)** preset +
  built-in **Helicopter Controls Tutorial**), and **Countermeasures** — including 2-stage fighter
  afterburner switch (Dry MIL vs Wet AB), transonic Mach shock vapor cone & sonic boom, 3D
  animated airbrake and staged/analog flaps (`0 / 33 / 66 / 100%`), multi-engine split throttle
  differential thrust & yaw, independent Engine 1–4 shutoffs & restarts with per-engine 3D fan
  spin-down, zero-creep airliner thrust reversers, authoritative Plane Taxi Reverse Gear pushback,
  F-18 G-Limiter Override paddle, optional Airframe Over-G structural breakup, homing-missile-defeating
  IR Flares & Chaff with RWR alert, helicopter direct Rotor RPM / governor, tail-rotor authority &
  failure practice, Engine Master + Manual Cold Start, plane ground-taxi nosewheel steering via
  HOTAS Yaw, and live DualSense turbulence/G-load/afterburner/Mach haptics bridge (`DualSense
  Options v0.3.9+`) — all configurable in-game (`F10 > Flight Systems`) or in the collapsible
  Launcher UI and mappable to HOTAS axes & buttons.
- **My Hangar**: register aircraft as yours and save parking spots (airstrips, the airport,
  helipads). Each owned aircraft waits on its spot across restarts.
- **HOTAS**: fly planes and helicopters with a joystick and throttle (Saitek/Logitech X-56 Rhino
  defaults out of the box plus any HID flight stick/throttle): bind roll, pitch, yaw,
  left/right split throttle, camera orbit, airbrake/flaps axes, controller buttons, and Flight
  Systems switches per device in-game or in the **VIper Launcher settings UI** (with live
  axis/button detector and named flight control indicators), with invert, deadzone, response curve
  and sensitivity, plus **HOTAS Check** (live readout and Log Devices). Opt-in (off by default).

Each section has its own on/off switch. The store id is still `remove-flight-ceiling`, so earlier
installs upgrade in place.

The Weaponized Aircraft section (spawning military aircraft and equipping their weapons, on the
Minus key) was removed in 0.4.0 at the request of the player who asked for it, because it didn't
work. It may come back later as a separate mod that does.

A [VIper](https://github.com/viper-community/viper) mod for GTA VI. Install it from the mod store
in the VIper launcher.

## Building

```sh
rustup target add x86_64-pc-windows-msvc
cargo build --release --locked
```

The DLL is `target/x86_64-pc-windows-msvc/release/viper_remove_flight_ceiling.dll`.

## Releasing

Bump `version` in `Cargo.toml`, add a `## v<version>` section to `CHANGELOG.md`, and merge the
change into `main` through a pull request. GitHub Actions builds and attests the DLL, and the
VIper marketplace publishes it after its checks. See
[docs/mod-repos.md](https://github.com/viper-community/viper/blob/main/docs/mod-repos.md).

Don't edit `.github/` or `CODEOWNERS`: they come from the VIper template.

## License

GPL-3.0-or-later. See `LICENSE`.

## Credits

- **Kexscracker II** (`@kexscracker2`, [Discord](https://discord.com/users/688883340887064692)) — claimed & built the original Remove Flight Ceiling prototype
- **bobinson** (`@sirbobinson`, [Discord](https://discord.com/users/733819417489702973)) — My Hangar / aircraft ownership, HOTAS testing & feedback
