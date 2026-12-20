---
layout: default
title: "Permanently stationary vehicles (`Speed=0`)"
lang: en
support:
  - extension: Phobos
    state: implemented
    optional: true
---

# Permanently stationary vehicles (`Speed=0`)

Every VERA20K build contains this Phobos feature. A `VehicleType` whose `Speed` is zero is permanently stationary while the Phobos switch is on. Stock data has no such type, and with Phobos off the original `Speed=0` behaviour is unchanged.

```ini
[General]
Phobos=yes                 ; opens the switch; speed 0 has no own key

[VehicleTypes]
0=TEST
[TEST]
Speed=0                    ; the Vehicle type is fixed
```

- The rule applies only to a `VehicleTypes` entry. An Infantry, Aircraft or Building type with `Speed=0` is not fixed.
- A fixed Vehicle refuses every new destination. The request is rejected before it reaches the locomotor, and an existing destination is cleared. A destination equal to the one already held returns early before this check, as the original `AssignDestination` does.
- A pending `Move` or `Hunt` mission becomes `Guard`; the existing deployed-`Move` path supplies the same answer.
- Its hull and locomotor facing stand still. A turret, when the type has one, still aims independently.
- An out-of-range target answers `ILLEGAL`, not `RANGE`: the hook at `0x0074132B` converts the range refusal, so a fixed Vehicle neither keeps nor chases prey beyond its weapon range.
- **Do not use this on a buildable Vehicle.** A vehicle produced by a factory cannot drive out of it; the warning is the same as Phobos'.
- This feature has no ini key of its own. `[General] Phobos=yes`, or any other Phobos key in the rules, mode or map, must turn the switch on.
- Phobos' `MovementRestrictedTo` also feeds `FootExt::CannotMove`; that land-type arm is not ported here. Only `Speed=0` fixes a VERA20K Vehicle.

## Native locations

- A read of `FootExt::CannotMove` (`src/Ext/Foot/Body.cpp`) answers true for `pType->Speed == 0`; the native field is `TechnoTypeClass+0x678`.
- Destination: `DEFINE_HOOK(0x741AA7, UnitClass_AssignDestination_DisallowMoving, 0x6)` jumps to `0x743173`. The equal-destination guard at `0x741A80..0x741A96` runs before the hook, so VERA20K keeps that early return ahead of its refusal.
- Body rotation: `DEFINE_HOOK(0x736B60, UnitClass_RotationAI_DisallowMoving, 0x6)` jumps to `0x736AFB` when the type is fixed (subject to Phobos' `TurretResponse` override, which VERA20K does not write).
- Range: `DEFINE_HOOK(0x74132B, UnitClass_GetFireError_DisallowMoving, 0x6)` answers `ILLEGAL` for `RANGE` when `FootExt::CannotMove` is true.
- Movement mission: `DEFINE_HOOK(0x73EFC4, UnitClass_Mission_Hunt_DisallowMoving, 0x6)` calls `HandleHunt`, which queues `Guard`; `DEFINE_HOOK(0x4D4203, FootClass_Mission_Move_DisallowMoving, 0x6)` enters idle mode. VERA20K answers both through the shared mission handler's `Guard` queue.
- Sources: `src/Ext/Foot/Body.cpp`, `src/Ext/Foot/Hooks.DisallowMoving.cpp` and `src/Ext/UnitType/Body.h`.

## VERA20K ownership

- `rules/object_type.rs`: the existing `Speed` field read from `TechnoTypeClass+0x678`.
- `rules/ruleset/country_side.rs`: `fixed_vehicle_for` requires the Phobos switch, a `Vehicle` category and `speed == 0`.
- `sim/movement/track_path.rs`: `set_unit_destination` refuses a fixed Vehicle after the same-destination guard and clears its NavCom.
- `sim/movement/parallel_pass.rs`: `compute_one_mover` answers `PureMove::NoOp`, so an old path neither moves nor turns the hull.
- `sim/world/techno_ai/mission_handlers.rs`: `Unit` `Move` and `Hunt` queue `Guard` for a fixed Vehicle.
- `sim/world/unit_post.rs`, `sim/combat/parallel_fire.rs` and `sim/combat/world_fire.rs`: the hull, Jumpjet locomotion and OmniFire turn writers consult `fixed_vehicle_for`; turret writes do not.
- `rules/ruleset/config_hash.rs`: `phobos-fixed-vehicles-v1`, only while Phobos is on and at least one Vehicle type has `Speed=0`.
- Tests: `rules/phobos_fixed_vehicle_tests.rs`, `sim/movement/track_fresh.rs`, `sim/world/techno_ai/tests.rs` and `sim/combat/fire_error_tests.rs`.

## Optional legacy fire turns

For mods using the Phobos 0.2.2.2 behavior, set `Vera.FixedVehicleAim=yes`
in `[General]` in the private rules profile on **every peer**. This VERA
setting defaults to off and does not activate Phobos by itself. A turretless
Drive vehicle with zero speed can turn its hull in place to aim. Turrets,
Jumpjets, movement orders, range refusal and OmniFire tracking keep their
existing behavior. The rules digest includes the switch when fixed vehicles
are present.

In a controlled test with Ares 20.333.289 and Phobos 0.2.2.2 a stationary
Drive vehicle engaged a tagged target seven cells north. The native target
destruction markers were frames 45, 46, 46 and 47 for initial headings
0, 64, 192 and 128 at ROT 50. At ROT 5 the last marker moved to 69,
the same as a mobile control at that turn rate. A zero-damage control
reached only the frame 300 timeout. These observations cover fire turns,
not general permission for fixed vehicles to rotate or travel.
