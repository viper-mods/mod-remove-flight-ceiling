# Aircraft Tools

Everything for flying in one menu (F10, rebindable):

- **Flight Ceiling & Altitude HUD**: lifts the ~850 m aircraft ceiling, keeps the engine from
  stalling or taking damage up high, optionally mutes stall alarms, boosts climb, and shows a live
  MSL / AGL / vertical-speed readout.
- **My Hangar**: register aircraft as yours and save parking spots (airstrips, the airport,
  helipads). Each owned aircraft waits on its spot across restarts.
- **HOTAS**: fly planes and helicopters with a joystick and throttle (Saitek/Logitech X-56 Rhino
  defaults out of the box plus any HID flight stick/throttle): bind roll, pitch, yaw,
  throttle/collective and controller buttons (landing gear, weapons, flares/countermeasures, camera)
  per device in-game or in the **VIper Launcher settings UI** (with live axis/button detector and
  named flight control indicators), with invert, deadzone, response curve and sensitivity, plus
  **HOTAS Check** (live readout and Log Devices). Opt-in (off by default).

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
