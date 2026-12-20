//! Optional read-only observations for long-running, fixed-frame scenario checks.
use super::Simulation;
use serde_json::json;
use vera20k_core::{map::map_file::MapFile, rules::ruleset::RuleSet};

pub(super) fn definitions(map: &MapFile) {
    let mut ids: Vec<_> = map.triggers.keys().collect();
    ids.sort_unstable();
    for id in ids {
        let t = &map.triggers[id];
        let events = map
            .events
            .get(id)
            .map(|e| e.conditions())
            .unwrap_or_default();
        let actions = map.actions.get(id).map(|a| a.entries()).unwrap_or_default();
        eprintln!(
            "definition {}",
            json!([
                id,
                t.enabled(),
                t.difficulty(),
                t.linked_trigger_id(),
                events,
                actions
            ])
        );
    }
    for list in ["Houses", "ScriptTypes", "TeamTypes", "TaskForces"] {
        for (_, id) in map.ini.section_or_empty(list).raw_entries() {
            let section = map.ini.section_or_empty(id.trim());
            for (key, value) in section.raw_entries() {
                eprintln!("entry {}", json!([list, id.trim(), key, value]));
            }
        }
    }
}

pub(super) fn snapshot(sim: &Simulation, rules: &RuleSet) {
    let n = sim.interner();
    let tick = sim.session().tick();
    let mut buildings = std::collections::BTreeMap::new();
    for (id, e, h) in sim.entities().iter_with_hot() {
        if !h.is_alive() || !h.status().cell_marked() {
            continue;
        }
        let ty = n.resolve(e.type_ref());
        // This query lifts the unit in a read-only view with an isolated
        // terrain lookup. It reports the final self-deploy footprint, not
        // the earlier TeamClass placement probe at the unit's own cell.
        if let Some(building) = n
            .object_type(e.type_ref(), rules)
            .and_then(|o| o.deploys_into.as_deref())
        {
            let refused =
                sim.unit_self_deploy_site_refused(id, rules, Some(rules.overlay_registry()));
            eprintln!(
                "deploy {}",
                json!([
                    tick,
                    id,
                    ty,
                    n.resolve(e.owner()),
                    e.position.rx(),
                    e.position.ry(),
                    building,
                    refused
                ])
            );
        }
        if !matches!(ty, "AMCV" | "SMCV" | "PCV" | "YMCV" | "MCV" | "FMCV")
            && !n.object_type(e.type_ref(), rules).is_some_and(|obj| {
                obj.category == vera20k_core::rules::object_type::ObjectCategory::Building
            })
        {
            continue;
        }
        let upgrades = e
            .building_upgrades()
            .types()
            .iter()
            .take(usize::try_from(e.building_upgrades().count()).unwrap_or(0))
            .flatten()
            .map(|&k| n.resolve(k))
            .collect::<Vec<_>>();
        buildings
            .entry(n.resolve(e.owner()))
            .or_insert_with(Vec::new)
            .push((id, ty, e.position.rx(), e.position.ry(), upgrades));
    }
    for house in sim.houses().in_order() {
        let owner = house.name();
        let label = n.resolve(owner);
        let nodes = house.base_plan().nodes();
        if house.multiplay_passive() && nodes.is_empty() && !house.is_human() {
            continue;
        }
        let plan = nodes
            .iter()
            .map(|node| {
                let code = node.type_or_control;
                let name = rules.building_type_at(code).map(|ty| ty.id.as_str());
                (
                    name,
                    code,
                    node.packed_cell as u16,
                    node.packed_cell >> 16,
                    node.filled,
                    node.retry_count,
                )
            })
            .collect::<Vec<_>>();
        let power = sim.power_states().get(&owner).map(|p| p.effective_totals());
        let choice = house.ai_production().building_choice();
        eprintln!(
            "house {}",
            json!({
                "tick":tick, "owner":label, "human":house.is_human(),
                "dead":house.is_defeated(), "iq":house.current_iq(),
                "money":house.economy().available_money(), "ai":house.ai_activation(),
                "choice":rules.building_type_at(choice).map(|ty|&ty.id),
                "power":power, "plan":plan, "buildings":buildings.get(label)
            })
        );
    }
    let teams = sim
        .team_script_vm()
        .teams_in_order()
        .map(|t| {
            (
                t.id(),
                t.team_type_id().map(|k| n.resolve(k)),
                n.resolve(t.script_id()),
                t.cursor(),
                t.formed(),
                t.is_suspended(),
                t.members().count(),
            )
        })
        .collect::<Vec<_>>();
    eprintln!("teams {}", json!([tick, teams]));
}
