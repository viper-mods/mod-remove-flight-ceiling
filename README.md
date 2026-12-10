# Aircraft Tools

Everything for flying in one menu (F10, rebindable):

- **Flight Ceiling & Altitude HUD**: lifts the ~850 m aircraft ceiling, keeps the engine from
  stalling or taking damage up high, optionally mutes stall alarms, boosts climb, and shows a live
  MSL / AGL / vertical-speed readout.
- **Weaponized Aircraft** (the Minus key opens it directly): spawns military and other aircraft from the
  game's live vehicle catalog and installs their weapons and mods, by slot or all at once.
- **My Hangar**: register aircraft as yours and save parking spots (airstrips, the airport,
  helipads). Each owned aircraft waits on its spot, with its weapons and mods, across restarts.
- **HOTAS Check**: a live readout of joysticks and throttles (X56 and other HID game
  controllers). Read-only for now.

Each section has its own on/off switch. The store id is still `remove-flight-ceiling`, so earlier
installs upgrade in place; it also replaces the separate `weaponized-aircraft` mod.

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
