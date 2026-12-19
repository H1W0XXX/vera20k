//! Phobos TActionExt::RunSuperWeaponAtWaypoint (action 506).
//! https://phobos.readthedocs.io/en/latest/AI-Scripting-and-Mapping.html
//! The numeric waypoint is Param5, independent of the final waypoint token.

use crate::map::actions::ActionEntry;
use crate::rules::{overlay_types::OverlayTypeRegistry, ruleset::RuleSet};
use crate::sim::intern::InternedId;
use crate::sim::world::{FrameEffects, Simulation, house_by_trigger_selector};

impl Simulation {
    pub(super) fn phobos_waypoint_launch(
        &mut self,
        action: &ActionEntry,
        rules: &RuleSet,
        overlays: Option<&OverlayTypeRegistry>,
        effects: &mut FrameEffects<'_>,
    ) {
        let param = |i: usize| action.params.get(i)?.trim().parse::<i32>().ok();
        let (Some(index), Some(selector), Some(waypoint)) = (param(2), param(3), param(4)) else {
            return;
        };
        let Some((x, y)) = self.session.waypoint_cell(waypoint) else {
            return;
        };
        if x <= 0
            || y <= 0
            || !self
                .playfield_bounds()
                .is_some_and(|bounds| bounds.contains_geometry_packed(i32::from(x), i32::from(y)))
        {
            return;
        }
        let Some(name) = usize::try_from(index)
            .ok()
            .and_then(|i| rules.super_weapon_order.get(i))
        else {
            return;
        };
        let Some(owner) = self.phobos_launch_house(selector, rules) else {
            return;
        };
        self.launch_waypoint_super(rules, owner, name, (x as u16, y as u16), overlays, effects);
    }

    fn phobos_launch_house(&mut self, selector: i32, rules: &RuleSet) -> Option<InternedId> {
        if selector >= 0 {
            return house_by_trigger_selector(
                &self.interner,
                &self.session,
                &self.houses,
                selector,
                rules,
            );
        }
        let neutral = self.interner.get("Neutral");
        if selector == -2 {
            return self
                .houses
                .in_order()
                .find(|h| Some(h.house_type_id()) == neutral)
                .map(|h| h.name());
        }
        if !matches!(selector, -1 | -3) {
            return None;
        }
        // House array order is shared by peers. Never consult the local view.
        let choices = self
            .houses
            .in_order()
            .filter(|h| {
                !h.is_defeated()
                    && !self.session.is_observer_house(h.name())
                    && if selector == -1 {
                        Some(h.house_type_id()) != neutral
                    } else {
                        h.is_controlled_by_human(self.session.rule_policy())
                    }
            })
            .map(|h| h.name())
            .collect::<Vec<_>>();
        let last = i32::try_from(choices.len().checked_sub(1)?).ok()?;
        let index = self.scenario_rng.next_range_i32_inclusive(0, last) as usize;
        choices.get(index).copied()
    }
}
