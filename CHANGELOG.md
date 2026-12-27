# Changelog

## v0.6.4

- **True Root Flight Ceiling & High-Altitude Aerodynamics (`>1,900 m` -> `100,000 m`)**:
  - Patched GTA VI's `Aero_GetAirDensityAtAltitude` (`0x0523_ED70`) upper-altitude density knot (`0x0651_C2B4`, `rho[2]` `0.0f -> 1.0f`, cleanly restored on disable/unload) alongside `ceil_dens`, `ceil_z`, and `ceil_act`, restoring 100% native lift and full pitch/roll/yaw control authority past `1,900 m` / `2,000 m` with zero control lockout.
- **Supersonic Wet Afterburner (`Mach 1.5–1.85+`) + Realistic Takeoff + DualSense 2-Stage Flame**:
  - Fixed `SetEntityMaxSpeed` (`0x0275_1180`) entity physics wrapper argument (`[veh + 0x38]`) and replaced Newton-Raphson speed sqrt with exact IEEE-754 `fast_sqrt`, pushing Wet AB smoothly past `Mach 1.3` to `Mach 1.6–1.85+` while keeping takeoff (`<= 60 m/s`) 100% realistic/vanilla and Dry MIL capped around `~75 m/s`.
  - Clean 2-stage afterburner flame on both DualSense and HOTAS without latching `[comp46 + 0x254]` bit `0x10`.
- **360° Fuselage-Centered Mach 1 Shock Vapor Cone + Native Sonic Boom**:
  - Synced native `FIRE::ADD_EXPLOSION` sonic boom with a 6-emitter 360° fuselage-centered Prandtl-Glauert condensation cone via `PlaneVfx_ApplyCondensationCmd` (`0x0339_3E60`, cross-shifted `m_InvertX=0/1` horizontal pairs + `±90°`-rolled dorsal/ventral vertical pair).
- **No Weapon Camera Zoom (`cam_proj`, `0x04A2_47E0`)**:
  - Added `No Weapon Camera Zoom` toggle hooking the render camera projection builder (`camFrame + 0x50`) to block weapon-aim FOV zoom-in on armed aircraft.
- **HOTAS & Flight Systems Polish**:
  - Fixed Pause menu resetting `Fly with HOTAS`, fixed HOTAS throttle 50% airborne floor, made F-18 G-Limiter Override (`Stick 6`) unmistakable, and fixed `crSkeleton` `bone_to_slot` resolution (`0x04DA_5964`).

## v0.6.4-beta.7

- **Fixed: >1,900 m plane flip eliminated + smooth, fast high-altitude climb with full control.**
  - Removed `high_alt_control_torque` (which multiplied angular acceleration by aircraft mass into `Plane_ApplyAngularTorque`, causing an instant flip above `1,900 m`), while keeping Hook #17 (`CeilingLimitAction`, `0x00B8_5580`) that resolved the control lockout and boosting smooth linear climb restoration (`32 m/s²` fwd + `1.05g` upright lift).
- **Fixed: Wet Afterburner breaks straight past Mach 1.3 (`104 m/s`) -> Mach 1.6–1.85+ (`130–148+ m/s`).**
  - Calls GTA VI's `SetEntityMaxSpeed` (`0x0275_1180`, `300.0 m/s`) directly inside the 60/120 Hz physics solver whenever Wet AB is active and increases Wet AB drag-overcoming thrust (`wet_ab_accel_mps2`) so Lazer accelerates cleanly past `Mach 1.3` to `Mach 1.6–1.85+`.
- **Fixed: DualSense Wet Afterburner visual plume now fires identically to HOTAS.**
  - `ab_vfx_hook` now forces `comp46+0x254 |= 0x10` whenever `AB_WET_ACTIVE` is true (whether flying on DualSense or HOTAS), instead of gating the visual plume on `CFG_AB_SWITCH`.
- **Fixed: 360° fuselage-centered Mach 1 shock cone (replaced wing-only `cond_vfx_hook`).**
  - Stopped driving GTA VI's wing-surface condensation emitter from `cond_vfx_hook`; instead spawns a 2-ring, 8-point translucent white Prandtl-Glauert shock cone directly around the mid-fuselage behind the canopy via `PTFX_TRIGGER`, 100% synced to the `FIRE::ADD_EXPLOSION` sonic boom.
- **Fixed: 3D visual Flaps & Airbrakes hook added on main per-frame skeleton pose worker (`skel_main`, `0x02BB_4390`).**
  - Added Hook #18 (`0x02BB_4390`) alongside `skel_veh` (`0x0032_9710`) and `skel_sync` (`0x04DA_5670`) with the verified `crSkeleton` `bone_to_slot` (`+ total * 2`) offset so `airbrake=[2, 5]` and `aileron=[140, 154]` deflect on every rendered frame.
- **Fixed: `No Weapon Camera Zoom` now locks gameplay camera FOV (`g_GameplayCamDirector + 0x1D0`) against weapon zoom-in.**
  - Prevents GTA VI's follow-vehicle camera from narrowing FOV when selecting or firing cannons/missiles on Lazer and other armed aircraft.

## v0.6.4-beta.6

- **Fixed: Full pitch/roll/yaw control authority restored above `1,900 m` (no more control lockout!).**
  - Added **Hook #17 (`CeilingLimitAction`, `RVA 0x00B8_5580`, `ceil_act:ok`)** to block GTA VI's above-ceiling boundary lockout even when vehicle/zone flag `0x452 & 2` bypasses `GetFlightCeilingZ`.
  - Added smooth 60/120 Hz high-altitude rotational control torque restoration (`high_alt_control_torque` via `Plane_ApplyAngularTorque` `0x002C_94B0`) above `1,500 m`, so pitch, roll, and yaw stay crisp and responsive in thin air at `2,000 m – 10,000 m+`.
- **Fixed: 3D visual Airbrakes & Flaps bone-slot indexing bug in `crSkeleton`.**
  - Disassembly of `crSkeleton` (`0x04DA_5B4D`) revealed `bone_to_slot[bi]` sits at `(2 * active + 1) * 0x30 + total * 2 + bi * 2` (after `slot_to_bone[total]`); previously missing `+ total * 2` caused `rotate_skel_bone_x` inside `skel_veh` to read the wrong slot! Now rotates the exact live `airbrake_l/r` (`[2, 5]`) and `aileron_l/r` (`[140, 154]`) flaperon slots and logs the resolved slots for verification.
- **Fixed: DualSense Afterburner now works immediately with `Fly with HOTAS` OFF.**
  - `sys_ab_switch` saved in `viper.toml` no longer locks DualSense into Dry MIL when `Fly with HOTAS` is OFF; holding full throttle (`> 85%`) on DualSense automatically ignites supersonic Wet Afterburner.
- **Tuned: Dry MIL cruise speed raised from `66 m/s` to `~75 m/s`.**
  - Raised Dry MIL jet throttle cap (`0.62 -> 0.78`) and subsonic governor (`0.90 -> 0.94 * mach`, `~75.2 m/s` at `mach=80`) while keeping Dry MIL cleanly below Mach 1 until Wet AB is engaged.
- **Fixed: Mach 1 fuselage vapor cone strictly synced to the sonic boom.**
  - Synced vapor cone emission exclusively to the exact Mach 1 sonic boom crossing (`MACH_VAPOR_UNTIL_MS`), anchored `CondensationCmd` to chassis root `bone_idx = 0`, and added a 3-ring white mid-fuselage core PTFX shock collar right behind the cockpit.

## v0.6.4-beta.5

- **Fixed: High-altitude climb past `1,900 m` -> `10,000 m+` & Supersonic Wet Afterburner (`Mach 1.5–1.85+`) moved into GTA VI's native 60/120 Hz physics solver.**
  - Previously, `wet_ab_accel` and high-altitude thin-air lift compensation ran inside the mod's `g.every(16)` script timer (which only runs at ~5–15 Hz on busy PCs), causing GTA VI's 60 Hz aerodynamic solver to overwhelm both and cap Lazer at `~1,900 m` altitude and `Mach 1.10`.
  - Both now apply continuous forces in Newtons directly inside `Plane_AeroPhysicsSolver` (`solver_hook`) via GTA VI's native `Plane_ApplyLinearForce` (`0x002C_9260`) at full native physics rate:
    - Above `1,000 m`, smoothly restores sea-level forward thrust (`24 m/s²`) and upright wing lift (`~0.96g`) by `1,700 m` (well before the `1,900 m` stall wall) while preserving instant nose-down dive control.
    - In Wet Afterburner, applies quadratic-drag-overcoming forward thrust (`wet_ab_accel_mps2`) smoothly up to **Mach 1.85 (`148 m/s` at default `145%`, up to `170 m/s` at `165%`)**.
    - In Dry MIL (when 2-stage AB switch is active), applies smooth subsonic drag (`dry_mil_decel_mps2`) to hold below Mach 1 (`~Mach 0.90–0.94`).
- **Fixed: DualSense / gamepad pilots can now engage Wet Afterburner cleanly.**
  - Binding a HOTAS `Afterburner` button no longer locks DualSense into Dry MIL when `Fly with HOTAS` is OFF; when flying on DualSense with 2-Stage Switch OFF, full throttle (`> 85%`) automatically engages supersonic Wet Afterburner.
- **Fixed: 3D visual Airbrakes & Flaps hook switched off conflicted `skel_job` onto uncontested `skel_veh` (`0x0032_9710`) + `skel_sync` (`0x04DA_5670`).**
  - Eliminates `skel_job:busy` conflict with ped/body mods so 3D flap/flaperon and airbrake bone deflections install cleanly and log confirmation on first frame.
- **Fixed: Mach 1 shock vapor cone centered directly on the mid-fuselage.**
  - Replaced oversized `scale 7.5` rotated emitters (which multiplied GTA VI's wing-emitter `+X` offset and threw the vapor cloud off to the right) with 4 inward-mirrored, identity-oriented emitters (`reg_slot 0xB7..0xBA`, `x = ±0.35`, `scale 1.7–1.9`) so the left/right condensation clouds overlap dead-center around the fuselage behind the cockpit.

## v0.6.4-beta.4

- **Fixed: High-altitude climb past `1,900 m` (all the way to `10,000 m+`) on both HOTAS and DualSense.**
  - `flight.rs` now reads live `systems::pilot_throttle()` alongside game controls so HOTAS plane throttle is never missed above `1,000 m`, and smoothly restores full sea-level forward thrust & upright wing lift starting at `1,000 m` (reaching 100% by `1,800 m`, before GTA VI's `~1,900 m` thin-air stall wall) while preserving instant nose-down dive control.
- **Fixed: Clear Dry MIL (< Mach 1) vs Wet Afterburner (Mach 1.5–1.8+ = `120–148+ m/s`) speed separation.**
  - Binding an `Afterburner` HOTAS button now automatically activates 2-stage Dry MIL / Wet AB (no separate hidden toggle required).
  - Dry MIL caps jet engine throttle at `62%` and enforces a smooth subsonic governor around `Mach 0.90–0.94` (`~72–75 m/s`) so you cannot break Mach 1 without engaging Wet Afterburner.
  - Uncapped `SET_VEHICLE_MAX_SPEED` / `SET_ENTITY_MAX_SPEED` (`300 m/s`) at all altitudes for jets so Wet Afterburner cleanly breaks through the vanilla `Mach 1.26` (`100 m/s`) ceiling and surges past **Mach 1.5–1.8+**.
- **Fixed: 360° fuselage-centered Mach 1 Prandtl-Glauert vapor cone (`reg_slot 0xB7..0xBA`).**
  - Moved the fuselage Mach cone emitters off `0xD0..0xD4` (which were ignored outside GTA VI's vehicle PTFX slot range) onto `0xB7..0xBA` (immediately after Lazer's 10 wing slots `0xAD..0xB6`), oriented as 2 horizontal + 2 vertical 90°-rolled condensation discs centered right behind the cockpit (`Mach 0.95–1.06` band + `900 ms` Mach 1 boom burst), while keeping the `FIRE::ADD_EXPLOSION` sonic boom sound unchanged.
- **New: `No Weapon Camera Zoom` toggle (default ON, in `Flight Systems -> Fighter & Aero` + `viper.toml`).**
  - Suppresses aircraft weapon-aim camera zoom inputs (`INPUT_VEH_PLANE_AIM = 231`, `INPUT_VEH_FLY_ATTACK_CAMERA = 238`, `INPUT_VEH_AIM = 162`) while piloting planes or helicopters (both HOTAS and DualSense), stopping the camera from zooming in when firing weapons on the Lazer without affecting cannons or missiles (`232` / `230`).

## v0.6.4-beta.3

- **Fixed: 3D visual Flaps & Airbrakes hooks now install cleanly alongside ped/body mods (`skel_job:ok, skel_sync:ok`).**
  - Replaced the conflicted `crSkeleton::PoseAndUpdateFused` (`0x04DA_5740`, already hooked by VIper's `anim_pose` runtime -> `skel_pose:busy`) with two 100%-uncontested callers (`SkelPoseJob_Run` at `0x048A_B3F0` and `crSkeleton::UpdateWrapper` at `0x04DA_5670`), so 3D flap/flaperon and airbrake bone deflections apply cleanly right after pose update and before GPU skinning alongside `model-replacement`, `appearance-menu`, and `vi_body`.
- **Fixed: HOTAS throttle now drops smoothly all the way to 0% idle (no 50% cruise floor, no DualSense interference).**
  - Added authoritative HOTAS throttle mixing (`mix_throttle`) on throttle slots (`4, 5, 10, 11`) so DualSense resting noise can never override a 0% HOTAS lever.
  - Added direct `HOTAS_THROTTLE` injection into `Plane_AeroPhysicsSolver` (`flight_input + 0x00`), `PlaneAero_EngineThrust`, and `Engine_Update` (including smooth low-idle RPM slew below 48% throttle), eliminating GTA VI's ~50% airborne cruise floor on both single-engine (`Lazer`) and multi-engine (`jet2`) planes.
- **Fixed: Supersonic Wet Afterburner now genuinely pushes `Lazer` past Mach 1.5 (`120–145+ m/s`).**
  - Uncapped `SET_VEHICLE_MAX_SPEED` / `SET_ENTITY_MAX_SPEED` (`300 m/s`) at all altitudes whenever Wet AB is active (previously only ran above `700 m`).
  - Upgraded Wet AB forward acceleration (`wet_ab_accel`) to overcome GTA VI's high-speed quadratic aerodynamic drag up to `148 m/s` at default `145%` boost (`~170 m/s` at `165%`), while Dry MIL remains subsonic/transonic (`~70–80 m/s`).
- **Fixed: Mach 1 vapor cone now wraps around the fuselage as well as the wing-roots.**
  - Moved our Mach burst condensation emitters off `reg_slot 0xB5..0xB7` (which collided with GTA VI's own wing slots `0xAD..0xB6`, causing `is_new == 0` so our scale was ignored!) onto clean, uncontested slots `0xD0..0xD4` arranged in a 5-point Prandtl-Glauert fuselage-wrap ring (`dorsal spine`, `ventral belly`, `left/right wing-roots`, `forward mid-fuselage`, `scale 6.0–7.5`, `520 ms` burst).

## v0.6.4-beta.2

- **Fixed: High-altitude climb past 1,900 m without losing lift or locking controls.**
  - Added smooth thin-air thrust & wing-lift compensation above `1,200 m` strictly along the aircraft's nose (`fwd`) and upright lift (`up`) vectors when actively throttled and not pitching nose-down, so jets climb effortlessly past `2,500 m+` with 100% full pitch/dive/roll control and zero ceiling freeze.
- **Fixed: Visible symmetric Mach 1 vapor cone + real in-game explosion sonic boom.**
  - Replaced unloaded GTA V smoke PTFX names with a short-lived (`380 ms`) 3-point symmetric fuselage & wing-root burst (`reg_slot 0xB5/0xB6/0xB7`) via GTA VI's real loaded condensation shader (`PlaneVfx_ApplyCondensationCmd`), so the Mach vapor cloud expands symmetrically around the airframe and dissipates cleanly instead of trailing behind one wingtip.
  - Replaced the soft synthesized WAV with GTA VI's real native `FIRE::ADD_EXPLOSION` (`0x6256DACF8290A709`, `type=4`, `damageScale=0.0`, `isAudible=true`, `isInvisible=true`, `cameraShake=0.45`, spawned 22 m behind the tail) for an unmistakable, thunderous in-game sonic boom with zero damage or fireball.
- **Fixed: 3D visual Flaps & Airbrakes geometry on `Lazer` and `jet2` via post-skeleton hook.**
  - Added Hook #15 (`crSkeleton::PoseAndUpdateFused`, `RVA 0x04DA_5740`) to apply flap/airbrake/flaperon bone pitch rotations (`airbrake=[2, 5]`, `aileron=[140, 154]`, plus dedicated `flap_l/r`) **after** GTA VI's skeleton pose update and **before** GPU skinning, so the game never overwrites the deflected 3D geometry.
- **Improved: Unmistakable F-18 G-Limiter Override (`Stick 6`) authority contrast.**
  - Added an authentic smooth `7.5 G` FBW pitch-rate cap when G-Limiter is in Normal mode so holding the F-18 paddle (`Stick 6`) unlocks an instant, unmistakable surge in pitch/roll/AoA authority (`1.60x` command + `1.50x` surface deflection + zero G-cap).

## v0.6.4-beta.1

- **Fixed: High-altitude complete loss of control / aircraft freezing in place.**
  - `air_density_ceil_hook` (`0x0018_F670`) now returns GTA VI's exact below-ceiling sentinel (`-1.0f`) instead of `0.0f` ("at ceiling").
  - Disabled the legacy v0.1.0 fake-velocity `set_velocity` pusher in `flight.rs` at `ClimbBoost::Normal (1x)` whenever root ceiling detours (`ceil_dens` & `ceil_z`) are active, preventing it from forcing artificial upward `vel.z` into high-altitude physics bounds and overriding nose-down pitch inputs on both HOTAS and DualSense.
- **Fixed: Mach shock vapor cone placement + real audible Sonic Boom sound.**
  - Removed the `COND_APPLY_CMD_RVA` wingtip-contrail trigger from `cond_vfx_hook` (which spawned a continuous contrail trailing from the right wingtip) and replaced it with symmetric, short-lived, non-trailing expanding condensation puffs around the mid-fuselage & wing-roots.
  - Added hysteresis (`step_mach_boom_hysteresis`, re-arming below `0.92 * mach`) and a procedurally synthesized F/A-18 N-wave double-crack + sub-bass shockwave rumble sonic boom played asynchronously via `winmm.dll::PlaySoundA` alongside native condensation audio and camera shake.
- **Fixed: 3D visual Flaps & Airbrakes geometry animation.**
  - Fixed GTA VI bone JOAAT hashes (`flap_l = 0xEE6E598F`, `flap_r = 0x79E1F074`, `flaps_l = 0x8E93D3F2`, `flaps_r = 0x8E36D33C`, `airbrake_l = 0x85BD3B59`, `airbrake_r = 0xCCBDC959`, `spoiler = 0x8CB81681`, `aileron_l = 0x5D3A982F`, `aileron_r = 0xCBF1F588`).
  - Added direct 60 Hz `crSkeleton` `TransformV` local/object bone pitch rotation (`apply_3d_surface_bones`) alongside `SetBoneAngle`, with automatic symmetric flaperon/spoiler fallback on `aileron_l/r` for fighters without dedicated flap/airbrake bones (`Lazer`, `jet2`).
- **Fixed: `Fly with HOTAS` deactivating after exiting Pause/Start menu or reload.**
  - `State::load` no longer lets a default `hotas_fly=false` in `viper.toml` downgrade an already-enabled in-game `hotas.fly=true` on config rev sync.
  - `flyloop::tick` keeps HID handles open across Pause/Start menu transitions and never overwrites cached non-zero `ActionState` pointers with `0` if `state_of` transiently returns `0`.
- **Fixed: F-18 G-Limiter Override (`glim_override`) maneuverability authority.**
  - Holding/toggling G-Limiter Override now boosts raw pilot pitch/roll/yaw inputs (`1.45x`) in `solver_hook` AND amplifies primary aerodynamic control-surface deflections (`1.40x`) in `surf_deflect_hook` alongside clearing FBW auto-level flags (`aero+0x288`, `Comp19+0x10 bit 0x04`), with live edge logging for stick paddle confirmation.

## v0.6.3

- **Fixed: Scaleform Instrument Panel HUD strictly restricted to Aircraft.**
  - Checks live vehicle type (`Plane` / `Heli` / `Blimp`) before showing or updating the Scaleform HUD and immediately hides it on exiting an aircraft or entering a car (`type 0`), so it never overlaps Manual Transmission or other ground-vehicle overlays.
- **Fixed: Lazer spinning out immediately on takeoff & `jet2` failing to reach takeoff speed.**
  - Fixed two interacting bugs: (1) `PlaneAero_UpdateControlSurfaceDeflections` (`surf_deflect_hook`) previously applied the game's antisymmetric roll-sign bit to `pair[0]` (`aero_rad`) on aileron channels (`ch 3/4`), and (2) stationary X-56 center-detent rotary dials bound to `Airbrake` or `Flaps` (sitting at ~50% at rest) held 50% airbrake/wheel-brake drag on every frame from spawn.
  - Analog `Airbrake` and `Flaps` axes now stay inactive until intentionally moved past a `6%` delta (resetting on aircraft switch), `solver_hook` only feeds airbrake into the brake channel above `25 m/s` so ground wheel brakes never lock during takeoff roll, `surf_deflect_hook` NEVER touches aileron aero radians (`pair[0]`), and `inject::state_of` now resolves action states immediately on frame 0 of cockpit entry.
  - Added one-shot `takeoff telemetry` and `slow-roll telemetry` diagnostic log lines so any future runway/thrust report immediately shows active throttle, brake, flaps, and per-engine RPM.
- **Fixed: `jet2` 3D visual flaps animation & independent per-engine turbine fan spin-down.**
  - `surf_deflect_hook` now drives symmetric visual-only trailing-edge deflection (`pair[1]` `vis_rad`, never touching aero `pair[0]`) on wing trailing-edge bones (`aileron_l/r`) alongside native `ch 6/7` channels, so flaps and spoilers visibly animate on both `jet2` and `Lazer` with zero roll torque.
  - Added Hook #14 (`PropUnit_UpdateSpin`, `RVA 0x0505_6C20`) paired with per-engine spin-down tracking in `Engine_Update`: overcomes GTA VI's idle clamp (`46.2 rad/s`) and its `Comp39_GetEngine` bug (which linked all fans on `jet2` to `engines[0]`), so shutting down Engine 1 or Engine 2 visibly spins down and stops ONLY that specific engine's 3D turbine fan & blur disc while the running engine keeps spinning, and flipping `Engine Master` ON immediately spools engines to idle.
- **Fixed: Plane Taxi Reverse Gear (`TAXI REV`) authoritative ground pushback.**
  - Stopped injecting `ID_PLANE_THROTTLE_DOWN` (which applied ground wheel brakes) during `TAXI REV`, cleared the solver brake channel (`flight_input + 0x04`), and added a smooth breakaway ground reverse ramp (`4.2–7.0 m/s` scaled by throttle lever & active engines) that cleanly overcomes static tyre friction while keeping landing gear grounded and HOTAS yaw nosewheel steering active.
- **New: Grouped Settings Menus, Helicopter Hover (Easy) vs Manual (Realistic) Preset & Concise Helicopter Tutorial.**
  - Reorganized `F10 > Flight Systems` into 5 clean sub-pages (**Fighter & Aero**, **Airliner & Eng**, **Heli Flight**, **Countermeasures**, **Instrument Panel & HUD**) and grouped the collapsible Launcher UI cards (`viper_remove_flight_ceiling.ui.html`) to match.
  - Added a one-click **Helicopter Flight Mode** selector (**Hover (Easy)** vs **Manual (Realistic)**) in both `F10 > Flight Systems > Heli Flight` and the Launcher UI: switching to **Manual (Realistic)** enables the full manual helicopter suite together (hover assist off, manual rotor governor, 100% realistic tail-rotor authority, manual cold start), while **Hover (Easy)** restores beginner-friendly defaults.
  - Added a concise **Helicopter Controls Tutorial** right inside `F10 > Flight Systems > Heli Flight > Heli Tutorial` and as a collapsible guide in the Launcher UI covering Collective, Cyclic, Anti-Torque Pedals, Rotor RPM/Governor, Hover vs Translational Lift, Vortex Ring State, and Autorotation.

## v0.6.2

- **New: Live Always-On Scaleform Aircraft Instrument Panel HUD (`movie/aircraft_hud.gfx`).**
  - Replaces the periodic help-box Altitude HUD with a real-time 60 FPS GPU-safe Scaleform cockpit instrument panel (toggleable & positionable: Bottom-Right / Top-Right / Bottom-Left via `F10 > Ceiling & HUD` or the Launcher UI).
  - Continuously displays live **Airspeed (KT & m/s)**, **Mach** progress bar with M1.00 marker, **G-Load** (with live amber/red Over-G flash), **Altitude MSL / AGL**, **Vertical Speed**, live **Per-Engine RPM % bars (`E1..E4`)** read straight from `Comp18->engines[i]` (`OFF` / normal / Wet AB / `REV`), **Airbrake %** & **Flaps %** bars, and active Flight Systems status pills (`AB:MIL/ARM/WET`, `REV THR`, `TAXI REV`, `GLIM`, `ENG OFF`, `RWR!`, `TAIL OUT`, `UNLIM/700m`).
- **Fixed: Real 3D Visual Animation for Airbrakes & Flaps on Fixed-Wing Planes (`Lazer`, `jet2`, etc.).**
  - Hooks GTA VI's real surface deflection pass (`PlaneAero_UpdateControlSurfaceDeflections`, `RVA 0x002C_A680`) to drive both aerodynamic and visual deflection angles (`[wing + 0x30]`) for native flap (`ch 6`) and airbrake (`ch 7`) channels plus symmetric wing flaperon droop / spoiler deflection and `airbrake_l/r` bone angles — verified live on both `Lazer` and `jet2`.
  - Fixed stationary `0%` analog flap rotary dials swallowing `Flaps Down`/`Flaps Up` button presses (axis now only takes over once moved past 3%).
- **Improved: Mach Shock Vapor Cone Visibility & Default Threshold (`80 m/s`).**
  - Tuned default transonic Mach threshold from `95 m/s` down to `80 m/s` (slider range `55–340 m/s`) so jets like the `Lazer` cleanly cross Mach 1.00 under Wet AB (`80–120 m/s`), widened the active condensation band (`0.88–1.18 M`), enlarged native condensation scale within `maxScale = 50.0`, and paired it with a translucent vapor ring burst (`PlaneVfx_ApplyCondensationCmd` + `Audio_TriggerPlaneCondensation`).
- **Fixed & New: Multi-Engine Airliner (`jet2`) Engine Shutoffs, Split Throttle, Zero-Creep Reverse Thrust & Plane Taxi Reverse Gear.**
  - **Instant Engine 1–4 Shutoff & Restart at Idle:** shutting off or restarting an individual engine now spools RPM down/up immediately without touching the throttle, and asymmetric engine shutoffs / split throttle now inject authentic differential yaw torque into the flight solver.
  - **Zero-Creep Reverse Thrust:** suppresses forward idle engine thrust when reverse thrust is active (`CEngine + 0x10D`) and cleanly clears `+0x10D` back to `0` when turned off.
  - **New: Bindable Plane Taxi Reverse Gear (`ModAction::TaxiReverse`):** mappable HOTAS button, `F10 > Flight Systems` toggle, and Launcher UI binding that engages GTA VI's native plane reverse/pushback gear (`INPUT_VEH_PLANE_THROTTLE_DOWN` + smooth runway pushback) with a live `TAXI REV` HUD badge.
- **Fixed: Control-Loss & Edge-Case Audit.**
  - Audited `DualSense Edge` disconnect (`error 1167` -> `Gone`) and HOTAS idle/disconnect handling so neither device can lock out the other, and gated `flyloop::apply_enabled()` so saving unrelated menu settings never re-opens HID handles or spams logs.

## v0.6.1

- **New: F-18 G-Limiter Override (Stick Paddle).**
  - Bindable HOTAS button (`G-Limiter Override`, default Hold mode like the F/A-18 paddle switch; toggle mode also available in Launcher UI and `F10 > Flight Systems`). Clears `Comp20 + 0x2A8` (`aero + 0x288` FBW limiter) and `Comp19 + 0x10` bit `0x04` (lateral stabilizer / rate limiters) on planes while active, cleanly restoring vanilla values when released, exiting, or unloading, with a live `GLIM-OVR` tag on the HUD.
- **New: Live G-Load Readout & Optional Airframe Over-G Structural Breakup.**
  - Reads pure normal load factor ($n_z$) from `Comp20 + 0x7C` (`aero + 0x5C`) and displays live G-load (`1.0G` / `OVER-G!`) on the Altitude HUD.
  - Opt-in **Airframe Over-G Structural Breakup** (`sys_overg_break`, off by default) with tunable G-limit (`6.0–14.0 G`, default `9.0 G`) and sustained duration (`0.5–5.0 s`, default `2.0 s`). Warns via HUD flash & subtle camera shake, then cleanly detaches a wing or control surface via `Vehicle_DetachBoneFragment` + `Plane_OnControlSurfaceDetached`.
- **New: Military Countermeasures (IR Flares & Chaff + RWR Alert).**
  - Bindable HOTAS buttons (**Deploy IR Flares**, **Deploy Chaff**) plus `F10 > Flight Systems` triggers, configurable salvo count (`1–6`), cooldown (`0.5–5.0 s`), and all-aircraft vs military-only mode.
  - Hooks `CProjectileRocket_UpdateHoming` and `Vehicle_NotifyIncomingHomingMissile` for live `RWR!` HUD alerts: **Chaff** breaks homing radar lock via `CProjectile_SetHomingTarget(nullptr)` so missiles go ballistic and silence RWR; **IR Flares** simulate a falling flare decoy and seduce incoming missiles off your aircraft onto the flare position (`Comp18 + 0x70` / `+0x10`), with particle bursts behind the aircraft.
- **New: Helicopter Direct Rotor RPM / Governor, Tail-Rotor Authority & Failure, and Engine Master + Manual Cold Start.**
  - **Manual Rotor RPM / Governor Off** (`Heli Rotor Governor` button + optional analog `Heli Rotor RPM` HOTAS axis + menu presets `0–100%`) driving `Heli_EngineUpdate` (`CEngine + 0x34 / +0x70 / +0x10C / +0x110`) to spool rotors down/up manually.
  - **Tail-Rotor Authority (`0–200%`) & Cut Tail Rotor** button for authentic main-rotor reaction torque spinout / autorotation practice.
  - **Engine Master Switch & Opt-In Manual Cold Start (`sys_cold_start`, off by default):** prevents helicopters and planes from auto-spooling up when you climb in (`stay_off = true` + `CEngine + 0x10C`) until you flip your bound **Engine Master Switch** (or `F10 > Flight Systems > Engine Master Switch`) ON, with `ENG-OFF` HUD indicator.
- **New: Plane Ground-Taxi Nosewheel Steering via HOTAS Yaw.**
  - Feeds your HOTAS **Yaw** axis (rudder pedals / stick twist) directly into GTA VI's native vehicle steering path (`Comp12` `steering` channel `0x74D5E091` via `VehicleControl_SetSteering` + `INPUT_VEH_MOVE_LR`) so fixed-wing planes steer smoothly on the runway while taxiing.
- **New: DualSense Flight Haptics Bridge (`DualSense Options v0.3.9+`).**
  - Streams live turbulence (`|Comp20 + 0x170|`), G-load (`Comp20 + 0x7C`), Wet Afterburner state, and Mach cone buffet intensity to `viper-dualsense-options::aircraft_haptics` each tick (toggleable via `sys_ds_haptics`, default ON; zero overhead or log spam if DualSense Options isn't installed).
- **Improved: Root Flight Ceiling Bypass (700m / 2,450m / Zone Ceilings).**
  - Replaced the `.rdata` constant patch with per-player detours on `Aircraft_AirDensityCeiling` (`0x18F670`) and `GetFlightCeilingZ` (`0xB84C90`), bypassing the 700 m player ceiling, the 2,450 m NPC/fallback ceiling, and zone ceilings cleanly without modifying shared `.rdata` floats.
- **Improved: Collapsible Launcher Settings UI (`viper_remove_flight_ceiling.ui.html`).**
  - Every settings section is now collapsible with a clickable header & chevron plus top **Expand All / Collapse All** buttons, and exposes all Phase 2 toggles, sliders, `Heli Rotor RPM` axis, and 6 new Flight Systems HOTAS buttons (`Engine Master`, `G-Limiter Override`, `Deploy IR Flares`, `Deploy Chaff`, `Heli Rotor Governor`, `Cut Tail Rotor`).

## v0.6.0

- **New: True Root Altitude Ceiling Removal (`g_PlayerFlightCeilingZ`).**
  - Raises GTA VI's native player flight ceiling constant (`RVA 0x0616_2460`, vanilla `700.0 m`) to `100,000 m` whenever Remove Flight Ceiling is enabled, cleanly restoring `700.0 m` when disabled or unloaded.
- **New: 2-Stage Fighter Afterburner Switch (Dry MIL vs Wet AB).**
  - Opt-in (`2-Stage Afterburner Switch`, off by default so vanilla jet handling is unchanged until enabled). On jets (detected via the `afterburner` bone), Dry MIL caps thrust at ~80% and suppresses the afterburner flame plume; engaging the Afterburner switch above 50% throttle lights Wet AB with tunable thrust boost (`115–165%`, default `145%`) and forces the engine afterburner flame ON (`Comp46 + 0x254 |= 0x10`). Supports toggle or hold mode via HOTAS button or `F10 > Flight Systems`.
- **New: Mach Shock Vapor Cone & Sonic Boom.**
  - Renders a transonic Prandtl-Glauert vapor cone via GTA VI's plane condensation pipeline (`PlaneVfx_UpdateCondensation` / `PlaneVfx_ApplyCondensationCmd`) with a bell-curve intensity profile around a tunable Mach threshold (`65–340 m/s`, default `95 m/s` tuned for GTA VI jet speeds), plus sonic boom audio (`Audio_TriggerPlaneCondensation`) and brief camera shake on Mach crossing.
- **New: Dedicated Animated Airbrake.**
  - Drives GTA VI's native `airbrake` control channel (`VehicleControl_SetAirbrake`, `0x3E97D654`) and aero input channels alongside smooth aerodynamic drag. Bindable as a HOTAS button (toggle or hold) or optional analog **Airbrake Axis**.
- **New: Staged & Analog Flaps (`0% / 33% / 66% / 100%`).**
  - Adds mappable **Flaps Down** / **Flaps Up** HOTAS buttons, an optional analog **Flaps Axis**, and in-game `Flight Systems` cycling. Deflects wing control surfaces (`PlaneAero_ComputeAirfoils`) and provides extra low-speed lift + flap drag to lower stall speed.
- **New: Multi-Engine Split Throttle, Individual Engine Shutoffs & Airliner Thrust Reversers.**
  - **Split Throttle**: when `X-56 Split Throttle: Combined` is OFF on multi-engine planes (`Comp18.numEngines >= 2`), Left (`Throttle / Left Lever`) and Right (`Throttle Right (Split)`, defaulting to X-56 Right Lever `Y / 0x31`) drive left and right engines independently in `Engine_Update` / `PlaneAero_EngineThrust`, producing authentic asymmetric thrust & yaw.
  - **Individual Engine Shutoffs**: mappable HOTAS buttons & menu toggles for **Engine 1–4 Shutoff** writing `CEngine + 0x10C` to spool down/restart individual engines cleanly.
  - **Airliner Thrust Reversers**: mappable HOTAS toggle/hold button engaging native reverse thrust (`CEngine + 0x10D`) plus reverse braking force.
- **Updated: VIper Launcher UI (`viper_remove_flight_ceiling.ui.html`) & In-Game `F10 > Flight Systems` Menu + HUD.**
  - Full Flight Systems toggles, sliders (`Wet AB Thrust Boost %`, `Mach Cone Threshold m/s`), new axes (`Throttle Right (Split)`, `Airbrake Axis`, `Flaps Axis`), and all 9 new Flight Systems HOTAS button bindings with Click-to-Learn, plus live `AB / MACH / BRK / FLP / REV / ENG` tags on the Altitude HUD.

## v0.5.3

- **Fixed: Fixed-wing planes (`CPlane`, type 1, e.g. Lazer, Mammatus) ignoring all HOTAS axes.**
  - GTA VI routes fixed-wing planes through separate `INPUT_VEH_PLANE_*` control actions (`221` Roll, `227` Pitch, `184/185` Yaw Left/Right, `180/181` Throttle Up/Down) before filling `VehicleControlComponent` (`Comp12`), whereas helicopters (`type 5/6`) use `INPUT_VEH_FLY_*` (`218, 224, 182, 183, 178, 179`). The axes hook now injects both sets cleanly when piloting a plane while helicopters stay on `INPUT_VEH_FLY_*`.
- **Fixed: Fire Weapons trigger controlling aircraft throttle, and updated GTA VI aircraft button mappings.**
  - In GTA VI aircraft, **`RB / R1`** fires weapons (`INPUT_VEH_FLY_ATTACK` / `INPUT_VEH_PLANE_ATTACK`), **`RT / R2`** is Throttle Up, **`LB / L1`** is Aim / Target Left, **`D-pad Right`** switches weapons / VTOL / lights (`INPUT_VEH_FLY_SELECT_NEXT_WEAPON` / `INPUT_VEH_FLY_VERTICAL_FLIGHT_MODE`), **`X / Square`** changes camera view (`INPUT_NEXT_CAMERA`), **`L3`** is Landing Gear / Horn, and **`Y / Triangle`** is Enter / Exit Aircraft.
  - The X-56 default stick trigger (`Stick 1`) now maps to **`RB / R1` (Fire Weapons)** instead of `RT` (Throttle), and every button label/hint in both the VIper Launcher UI and in-game menu reflects the verified GTA VI aircraft mapping.
- **Fixed: HOTAS digital buttons (`Enter Aircraft`, `Change View`, `Landing Gear`, etc.) not triggering reliably.**
  - Restores `CPadDevice.prevButtons` (`+0x34`) when no GameInput/Xbox pad is actively connected (`PAD_CONNECTED != 1`, e.g. DualSense Edge over DirectInput or keyboard+HOTAS), so single-tap edge-triggered actions receive exact 1-frame `just_pressed` and `just_released` transitions.
  - Installs HOTAS hooks as soon as `Fly with HOTAS` is enabled and forwards **`Y / Triangle` (Enter / Exit Aircraft)** while on foot so you can board an aircraft directly from your HOTAS.
- **New: Mappable Camera Orbit X / Y axes & Follow Camera (Auto-Recenter) mode.**
  - Added **Camera Orbit X** and **Camera Orbit Y** axes (defaulting on the X-56 Stick to the side **Thumb Stick `Rx` / `Ry`**), feeding smoothly into the game's right-stick camera orbit while flying.
  - Added toggleable **Follow Camera (Auto-Recenter)** (`hotas_cam_follow`, default ON) in the Launcher UI, in-game menu, and as a bindable HOTAS button (**Mod Toggle: Toggle Follow Camera**): releasing the thumb stick smoothly recenters the camera behind the aircraft when ON, or holds your free-orbit angle when OFF.

## v0.5.2

- **Fixed: X-56 Rhino Stick axis & POV hat mapping in the VIper Launcher UI (`viper_remove_flight_ceiling.ui.html`).**
  - **Stick Twist (`Axis 5` / `Rz 0x35`)** now maps to **Yaw / Rudder** instead of firing D-pad presses (Chromium on Windows uses the 10-slot DirectInput/RawInput layout where `Axis 5` is `Rz` and `Axis 9` is the `0x39` POV Hat).
  - **Side Thumb Mini-Stick (`Axis 3` / `Rx 0x33`, `Axis 4` / `Ry 0x34`)** is now labeled **Thumb Stick X** / **Thumb Stick Y** and no longer collides with Rudder or D-pad.
  - **POV Hat Switch (`Axis 9` / `0x39`)** is decoded as an 8-way POV hat with its own directional indicator (`Up / Right / Down / Left`), drives the D-pad indicators, and is ignored by analog axis Learn. Unused placeholder slots (`Axes 2, 6, 7, 8`) on the X-56 Stick are hidden.
- **New: X-56 Split / Combined Throttle toggle (`hotas_throttle_combined`, default Combined).**
  - Available in both the **VIper Launcher UI** (`X-56 Split Throttle: Combined (Locked)`) and the in-game menu (`HOTAS > X-56 Throttle: Combined`).
  - **Combined (locked)**: Left (`Axis 0 / X`) and Right (`Axis 1 / Y`) throttle levers act together as a single unified Throttle / Collective (averaging when both report and normalizing Learn cleanly to `Throttle Combined`).
  - **Split (independent)**: Left (`Throttle Left / X`) and Right (`Throttle Right / Y`) levers read and bind completely independently.

## v0.5.1

- **New: VIper Launcher HOTAS Settings UI (`viper_remove_flight_ceiling.ui.html`).** Configure
  HOTAS flight bindings directly in the VIper Launcher's Mod Settings tab, synced cleanly with the
  in-game menu on launch:
  - **Live HOTAS Detector & Named Indicators**: detects connected joysticks/throttles via the
    browser Gamepad API, shows live raw axis bars and button pills lighting up in real time as you
    move/press them, and lights up named flight control indicators (Roll, Pitch, Yaw,
    Throttle/Collective, Landing Gear, Weapons, Flares, Camera, etc.).
  - **Axis & Button Binding Editor**: click **Learn** (or pick Device + HID axis/button manually)
    for Roll, Pitch, Yaw, Throttle/Collective and all 16 pad button targets, with per-axis Invert,
    Deadzone, Response Curve, Sensitivity, toggles (`Fly with HOTAS`, `Heli: Centre Hovers`,
    Flight Ceiling & HUD), and **Reset to X-56 Defaults**.
- **Fixed: aircraft pilot detection and HID stability.**
  - Pilot detection now reads the player's current vehicle directly without a script-handle
    round-trip, compares entity addresses instead of 16-byte script handles, and only rejects as a
    passenger when another ped is explicitly in the pilot seat (fixing `(not flying)` when piloting
    helicopters like the Buzzard).
  - Overlapped HID `ReadFile` calls now stay exclusively on the dedicated reader thread while
    `Fly with HOTAS` is active (preventing rotating game worker threads from triggering
    `ERROR_OPERATION_ABORTED` / permanent `CapsOnly` fallback on Windows), and `ERROR_OPERATION_ABORTED`
    (995) retries cleanly instead of downgrading the device.
- **Clearer HOTAS diagnostics**: logs `Fly with HOTAS ON/OFF` with opened HID device count & names,
  logs aircraft vehicle checks (`model`, `type`, pilot check, detected `craft`), and displays HID
  device/report counts plus the exact `not flying` reason on the in-game **HOTAS > Status** row.

## v0.5.0

- **New: HOTAS Flight (opt-in, off by default).** Fly planes and helicopters with a joystick and
  throttle through the game's own flight control actions and pad inputs (the aircraft flies with the
  game's physics, and a regular controller still works alongside it).
  - **Saitek / Mad Catz / Logitech X-56 Rhino defaults** (`0738:2221` stick, `0738:a221` throttle):
    stick X/Y for roll and pitch, twist (Rz) for yaw/rudder, left throttle lever (inverted) for
    plane throttle and helicopter collective, trigger = RT, hat = D-pad.
  - **General HID HOTAS support & binding menu (`HOTAS > Axes` / `Buttons`)**: pick any flight
    axis or pad button (landing gear, weapons, flares/countermeasures, camera, etc.) and move/press
    the control within 8 seconds to bind it; bindings save per device (`vid:pid`) in the mod's
    store.
  - **Per-axis tuning**: invert, deadzone (0-20%), response curve (Linear / Soft / Softer /
    Softest), and sensitivity (50-200%), with a live input -> output readout.
  - **Helicopter collective mode (`Heli: Centre Hovers`)**: on by default so the lever's middle
    holds altitude, forward climbs and back descends; switch off for plane-style 0-100% power.
  - **Opt-in by default**: turn on **HOTAS > Fly with HOTAS** to open HID devices and enable flight
    input hooks; players without a flight stick are unaffected. **HOTAS Check** (live readout and
    20 s Log Devices) remains under **HOTAS > HOTAS Check**.

## v0.4.9

- **Fixed: double presses in mod menus.** With several mods installed, one tap of an arrow key,
  Enter, the D-pad or A / Cross could count twice (moving two rows, or selecting and then closing
  the menu). Built on VIper 08494111, which stops the controller copy that older mods needed from
  being read a second time; one updated mod with a menu fixes it for every mod menu.

## v0.4.8

- **Enter / Triangle at any door of your aircraft is seen now.** Why 0.4.6 never reacted (your log
  had not one enter-press line): the mod read the press only when its timer ran, and that timer runs
  when the game calls VIper, a few times a second on some PCs. A quick tap of Enter or Triangle could
  start and end between two runs. On top of that, a press only counted after 40 timer runs near the
  aircraft (meant as 2 seconds, but 10-20 seconds at that rate), and within 4.5 m of the aircraft's
  origin. A Volatus is 15.5 m long and its origin is inside the cabin, so its doors are already at
  the edge of that range. Presses failing either check were dropped without a log line.
- A small reader now watches for the press about 100 times a second while you stand near an owned
  aircraft: the Enter key, Y / Triangle on the pad from every place VIper reads a pad (the game's own
  pad devices, where a DualSense under LARP shows up, plus GameInput, XInput and input mods), and the
  game's enter control.
- Distance is measured to the aircraft's body, not its origin. The mod reads the model's bounding box
  (a Volatus: 12.5 x 15.5 x 4.8 m with the rotor) and a press counts within 1.5 m of it. You still
  have to face the aircraft: your character not turned away from its fuselage, and the camera within
  70 degrees of it.
- After getting out, presses count again after 1.5 seconds, timed by the clock.
- **Every press is logged**, with where it came from (Enter key, pad device, GameInput, game control)
  and why it did or didn't count: too far, turned away, camera away, another vehicle nearer, a mod
  menu open, just got out.
- **HOTAS Check > Log Devices records for 20 seconds** (was 5). A countdown shows on screen and on
  the Log Devices row. You can close the menu while it records and use both hands; the devices stay
  open until it is done. The recording is timed by the clock, so it lasts 20 seconds on every PC.

## v0.4.7

- **New controller chord: View + D-pad down** (hold it, 600 ms) opens the mod menus, instead of L3 + R3, which also is the game's focus mode. Change it with `pad_menu_chord` under `[viper]` in this mod's settings (for example `"L3+R3"` for the old one), and `pad_menu_hold_ms` for the hold time. Every mod uses the same chord. Arrow keys and controller buttons count once in menus. New: `game_language` under `[viper]` runs the game in any of its 13 languages, Japanese included (VIper 3b3fe10f).

## v0.4.6

- **Enter/Triangle gets you into your aircraft, every time.** Why the game kept refusing: it never
  even starts its own "get in" for a helicopter spawned by a mod. Tested on a real game at the
  Sundown airfield spot: a Volatus spawned through VIper got no reaction in 6 of 6 Enter presses
  next to it, while the same Volatus made by the game itself, and a car spawned through VIper, were
  entered at the first press. Door lock, stolen flag and ownership were never the cause (all were
  already right in your log). Until VIper's spawning is fixed for aircraft, the mod answers the
  press itself: Enter at the door of an aircraft it put on its spot seats you at the controls at
  once. For an aircraft the game made, the game gets 4 seconds first, as before.
- **No more getting put in by surprise.** 0.4.5 took any Enter press within 6 m as an attempt to get
  in (including one still held from getting out, or one meant for something else nearby). A press
  now counts only when you are within 4.5 m of the aircraft, your camera and your character are
  turned towards it, no other vehicle is nearer, and at least 2 seconds have passed since you got
  out or walked up. Before seating you the mod checks again that you are still standing there, so
  walking off cancels it. Every press is logged with why it did or didn't count.
- **My Hangar > Enter Button Gets You In** (on by default) switches this off; **Get In** on each
  aircraft's page always works.
- **HOTAS Check > Log Devices records for 5 seconds.** Move every axis, button and hat while it
  records; the log then lists each device's report count and how far every axis moved. Why your
  0.4.5 log showed "reports 0" for both X-56 halves: Log Devices closed and reopened every device and
  read it the same instant. The X-56 sends a report only when a control moves, so a device opened a
  moment earlier had nothing to show, whatever you did before. The DualSense sends all the time,
  which is why it had values. Devices that are already open (the HOTAS page) are no longer reopened.
  The "current values not given (error 31)" note is only the one-time request for starting values;
  live reading is the continuous input-report read, as before.
- VIper framework 27f54c2b (controller menus open on an L3 + R3 hold; a tap stays the game's own).

## v0.4.5

- **Controller menus work alongside every other mod**: **L3 + R3** opens the newest mod's "VIper Mods" picker even when older mods are installed, and while any mod menu is open the game gets no controller or menu-key input at all (B no longer punches, D-pad up no longer opens the phone) until you let go of the buttons. Native DualSense under every runtime, LARP included (VIper 707533a1).

## v0.4.4

- **My Hangar: Get In.** Each owned aircraft's page has a Get In row that puts you in the pilot's
  seat when the aircraft is out (near its spot). Also automatic: if you press Enter next to your
  aircraft and the game still keeps you out after 4 seconds, the mod hands it over again and
  seats you. Tested on a headless game: Enter press seen, aircraft unlocked/not stolen/drivable,
  then seated at the controls.
- **Entry diagnostics.** The log now writes the aircraft's door lock (with its name), stolen flag,
  drivable flag and health when you walk up to it and when you press Enter next to it, plus
  whether you ended up inside. The earlier logs never had you near the aircraft, so they could
  not say why the game refused the door.
- **Spot blips: the objective marker** (green), the look Collectibles Highlighter uses on fixed
  points, instead of the plain location marker that never showed on the map. They are made once
  you are in the world (not while the game is still loading), and a check a few seconds later logs
  that the game applied their name and colour. The "applied: false" in 0.4.3's log was not the
  cause: that byte is 0 at rest in the game.
- **HOTAS Check:** a device that Windows' old joystick API lists twice (the X56 stick: one empty
  slot and one working one) shows once, through the working slot, with no "Not readable yet" row
  beside it. Log Devices lists every HID interface (ids, collection, report sizes, axis count, and
  why it was or wasn't read, including open errors), with full caps for Logitech/Saitek
  interfaces; sticks and throttles with a non-standard top-level usage but real axes are read too.
- **HOTAS Check shows the X56 at rest.** The X56 stick and throttle send input only when a control
  moves, so a freshly opened device showed no values (bobinson's log: "reports 0" while the
  DualSense, which streams, had 21). Each device is now asked once for its current values right
  after it is opened (a read-only GET_REPORT), so the page and Log Devices show where every axis
  sits before anything is touched.
- VIper framework aa18256e (unchanged).

## v0.4.3

- **HOTAS Check reads HID devices directly.** Sticks and throttles that Windows' old joystick API
  lists but reads nothing from (the Logitech X56 showed "Not readable yet" in 0.4.2) are now read
  straight from HID: every axis by name (X, Y, Z, Rx, Ry, Rz, Slider, Dial, Wheel, Rudder,
  Throttle) with its range, every button and every hat, live, with the stick and the throttle as
  separate devices. Each device on the page says whether it is read through "winmm" or "HID";
  winmm stays for devices it reads fine (a DualSense, for example), and HID game controllers
  winmm doesn't list at all are shown too.
- **Log Devices** also writes each HID game controller's full capabilities (collection, report
  sizes and ids, every value cap with its bits and ranges, every button range), its current
  values and its last input report, for bug reports.
- Read-only and shared: devices are opened so other apps and the game keep reading them; nothing
  is written to them and no feature or output report is sent. They are released when you leave
  the HOTAS page, close the menu or unload the mod.
- The stick still doesn't fly the aircraft: mapping axes to the flight controls is the next step.
- VIper framework aa18256e (unchanged).

## v0.4.2

- **My Hangar: your aircraft comes back as yours.** An owned aircraft spawned on its spot is now
  handed to you a moment after it appears: doors unlocked, not marked stolen, owned by you, no
  hotwiring, no alarm, and taking it raises no wanted level. The game is checked again while
  you're near it, and the aircraft is unlocked again if the game locks it.
- **My Hangar: same paint after a restart.** The aircraft's look (its colour and installed parts)
  is saved when you register or park it and put back after it spawns. An aircraft registered
  with an older version has no look saved yet: use Park Here on it once (in it, on its spot) to
  save it.
- **My Hangar: spot blips.** Spot blips now carry a colour, like every other VIper mod's map
  markers (0.4.1's had none), and a spot blip the game drops is put back.
- **HOTAS Check:** refreshes Windows' joystick list before it reads, and Log Devices now writes
  each device's full details (axis and button counts, axis ranges, flags) plus the empty slots.
  A device that Windows' old joystick API lists but reads nothing from now says "Not readable
  yet" instead of showing a fake full-left X axis. Some HOTAS sets, such as the Logitech X56,
  show up like this; reading them directly is the next step.
- VIper framework aa18256e (unchanged).

## v0.4.1

- Menu works with a controller (hold L3+R3 to open; VIper framework aa18256e).

## v0.4.0

- **Removed: Weaponized Aircraft.** At the request of the player who asked for it, the whole
  weapons part is gone because it didn't work: the Weaponized Aircraft menu page, its **Minus**
  key (`weapons_menu`, now free), spawning military aircraft, and equipping or removing their
  weapons and mods. It may come back later as a separate mod that works.
- My Hangar no longer saves or restores weapons and mods on owned aircraft. Your owned aircraft
  and parking spots are kept; any weapons saved with them by 0.3.x are ignored and cleared from
  the settings file, along with the old Weaponized Aircraft settings.
- Flight Ceiling & Altitude HUD, My Hangar and HOTAS Check are unchanged (VIper 8711262f).

## v0.3.2

- **Fix: no more crash when the menu opens.** The previous release was built on a VIper menu change (text that shrinks to fit) that made the game crash with a "device removed" error whenever this mod's menu opened. The menu is back to the VIper 0.2.24 one; your keys and settings are kept (VIper 8711262f).

## v0.3.1

- Built on VIper framework 9d713180: menu text that is too long now shrinks, then ends in "…".
- New default key for opening the menu straight on Weaponized Aircraft: **Minus** (the `-` key on
  the digit row, was Shift+F9). Keyboard and Mouse Settings binds Shift to sprint, so Shift+F9
  also sprinted. This mod never wrote that key into the settings file, so a key there (including
  the menu key carried over from Weaponized Aircraft) is yours and stays.

## v0.3.0

- New **My Hangar** section (requested by bobinson): own aircraft and give them parking spots.
  - **Register This Aircraft** makes the aircraft you're in (or within 35 m of) yours, with its
    installed weapons and mods.
  - **Park It Here (New Spot)** saves where the aircraft stands as a parking spot, with a name
    you type (for example "VCIA Hangar 2" or "Ambrosia strip"). One aircraft per spot.
  - Each owned aircraft with a spot **waits there**: when you come within about 150 m and it
    isn't already out in the world, it is spawned on its spot with its saved weapons and mods.
    Owned aircraft, spots and loadouts are kept across restarts.
  - Per aircraft: **Send to Its Spot** (with you inside, you both go there; an empty one out
    elsewhere goes back and waits), **Assign Parking Spot**, **Mark on Map**, **Remove from My
    Hangar**. Spots can be renamed, deleted or marked on the map, and parked aircraft show on the
    map (Map Blips, on by default).
- New **HOTAS Check** page: a live readout of joysticks and throttles (Logitech/Saitek X56 and
  other DirectInput/HID game controllers): device names, axes and buttons, plus "Log Devices to
  viper.log". Read-only for now: it does not steer the aircraft yet.
- No new or changed keys: everything is in the Aircraft Tools menu (F10).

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
