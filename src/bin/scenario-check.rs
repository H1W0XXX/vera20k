//! Exercise a selected mod's scenario bootstrap and first simulation frames.
#[path = "scenario_check/loopback.rs"]
mod loopback;
use anyhow::{Context, Result, ensure};
use std::path::Path;
use vera20k_core::{
    GameAssetManager,
    assets::{
        asset_manager::{MediaArchiveMode, mod_resources},
        client_install::coop::ClientCoop,
        mod_definition::ModDefinition,
    },
    headless_scenario::{self, SelectedScenario},
    rules::ini_parser::IniFile,
    sim::scenario_bootstrap::MatchLaunchDescriptor,
    skirmish_launch::{
        AiDifficulty, LaunchCountry, LaunchStartPosition, LaunchTeam, SkirmishLaunchSession,
    },
    util::mod_package::ModFolder,
};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let [_, retail, folder, kind, map, frames] = args.as_slice() else {
        anyhow::bail!(
            "usage: scenario-check RETAIL MOD mission[:easy|normal|hard]|battle|coop:MODE|lan:SEAT:MODE|udp:MODE|peer:SEAT:MODE MAP FRAMES|play"
        );
    };
    let frames = if frames == "play" {
        ensure!(
            !kind.starts_with("lan:"),
            "lan: is offline replay, use peer:SEAT:MODE for live play"
        );
        None
    } else {
        let n = frames.parse::<u32>()?;
        ensure!(n > 0, "expected a positive frame count");
        Some(n)
    };
    let retail = Path::new(retail);
    let folder = ModFolder::open(Path::new(folder), None)?;
    let config = mod_resources(
        &folder,
        &ModDefinition::read(&folder).map_err(anyhow::Error::msg)?,
        &Default::default(),
    )
    .map_err(anyhow::Error::msg)?;
    let ares = config
        .effective_ares(Default::default())
        .map_err(anyhow::Error::msg)?;
    let phobos = config
        .effective_phobos(Default::default())
        .map_err(anyhow::Error::msg)?;
    eprintln!(
        "archives={:?} ini={:?} ares={ares:?} phobos={phobos:?}",
        config.archives, config.ini
    );
    let mut assets = GameAssetManager::with_mod_and_ares(
        retail,
        Some(&folder),
        MediaArchiveMode::STOCK_DIGITAL,
        ares,
        &config.archives,
    )?
    .with_resource_config(&config)?;
    assets.set_kratos_setting(
        config
            .effective_kratos(Default::default())
            .map_err(anyhow::Error::msg)?,
    );
    assets.set_phobos_setting(phobos);
    assets.open_for_play();
    let seed = 0x5eed;
    if let Some(mode) = kind.strip_prefix("udp:") {
        use vera20k_core::sim::scenario_bootstrap::MatchNetworkStart;
        let frames = frames.ok_or_else(|| anyhow::anyhow!("UDP requires a frame count"))?;
        let setup = ClientCoop::read(&folder, map, mode).map_err(anyhow::Error::msg)?;
        let additions = setup
            .code
            .iter()
            .map(|p| map_code(p))
            .collect::<Result<Vec<_>>>()?;
        let path = setup
            .map
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("non-UTF8 map path"))?;
        let mut scenes = Vec::new();
        for seat in 0..setup.players {
            let mut session = coop_session(map, &setup)?;
            session.local_player_index = usize::from(seat);
            let mut launch = MatchLaunchDescriptor::from_resolved(session)
                .map_err(anyhow::Error::msg)?
                .with_external_coop_starts();
            launch.set_network_start(MatchNetworkStart {
                max_ahead_frames: Some(loopback::AHEAD),
                tournament: 0,
                squad_lists: Default::default(),
            });
            scenes.push(
                headless_scenario::load_selected(
                    retail,
                    path,
                    seed,
                    &mut assets,
                    SelectedScenario::Lan(&launch, &additions),
                )
                .map_err(anyhow::Error::msg)?,
            );
        }
        return loopback::run(scenes, seed, frames);
    }
    let live = kind.starts_with("peer:");
    ensure!(!live || frames.is_none(), "peer: requires play");
    let mut human_names = Vec::new();
    let descriptor;
    let additions: Vec<IniFile>;
    let setup;
    let mut map = map.as_str();
    let peer = kind
        .strip_prefix("lan:")
        .or_else(|| kind.strip_prefix("peer:"))
        .map(|arg| {
            let (seat, mode) = arg
                .split_once(':')
                .context("expected lan:SEAT:MODE or peer:SEAT:MODE")?;
            ensure!(!mode.is_empty(), "missing co-op mode");
            Ok::<_, anyhow::Error>((seat.parse::<usize>()?, mode))
        })
        .transpose()?;
    let scenario = match kind.as_str() {
        // DifficultyModeHuman uses the campaign player's row. The opponent
        // takes the complementary row in initialize_campaign_startup.
        "mission:easy" => SelectedScenario::Mission { difficulty: 0 },
        "mission" | "mission:normal" => SelectedScenario::Mission { difficulty: 1 },
        "mission:hard" => SelectedScenario::Mission { difficulty: 2 },
        "battle" => {
            let session = headless_scenario::battle_session(
                map,
                &[(LaunchCountry::Russia, AiDifficulty::Normal)],
            );
            descriptor =
                MatchLaunchDescriptor::from_resolved(session).map_err(anyhow::Error::msg)?;
            SelectedScenario::Battle(&descriptor, &[])
        }
        kind if kind.starts_with("coop:") || peer.is_some() => {
            let mode = peer.map_or_else(|| &kind[5..], |(_, mode)| mode);
            setup = ClientCoop::read(&folder, map, mode).map_err(anyhow::Error::msg)?;
            let mut session = coop_session(map, &setup)?;
            if let Some((index, _)) = peer {
                session.local_player_index = index;
                ensure!(
                    session.local_player_index < session.humans.len(),
                    "invalid local seat"
                );
            }
            additions = setup
                .code
                .iter()
                .map(|path| map_code(path))
                .collect::<Result<_>>()?;
            if live {
                human_names = session.humans.iter().map(|h| h.name.clone()).collect();
            }
            let mut launch = MatchLaunchDescriptor::from_resolved(session)
                .map_err(anyhow::Error::msg)?
                .with_external_coop_starts();
            if live {
                launch.set_network_start(
                    vera20k_core::sim::scenario_bootstrap::MatchNetworkStart {
                        max_ahead_frames: Some(loopback::AHEAD),
                        tournament: 0,
                        squad_lists: Default::default(),
                    },
                );
            }
            descriptor = launch;
            map = setup
                .map
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("non-UTF8 map path"))?;
            if peer.is_some() {
                SelectedScenario::Lan(&descriptor, &additions)
            } else {
                SelectedScenario::Battle(&descriptor, &additions)
            }
        }
        _ => anyhow::bail!("unknown scenario kind {kind}"),
    };
    let mut scene = headless_scenario::load_selected(retail, map, seed, &mut assets, scenario)
        .map_err(anyhow::Error::msg)?;
    #[cfg(feature = "dev-overlays")]
    if let Ok(names) = std::env::var("VERA_TRACE_SECTIONS") {
        for section in names.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            for (key, value) in scene.map.ini.section_or_empty(section).raw_entries() {
                eprintln!("row {}", serde_json::json!([section, key, value]));
            }
        }
    }
    let Some(frames) = frames else {
        use vera20k_core::play_cli::{
            Session,
            protocol::{self, Outcome},
        };
        let network = peer
            .map(|(seat, _)| loopback::connect(&mut scene, &human_names, seat, seed))
            .transpose()?;
        let (mut session, ready) = Session::from_loaded(scene, map.to_owned(), seed, None, false)
            .map_err(anyhow::Error::msg)?;
        if let Some(network) = network {
            session
                .attach_network(network)
                .map_err(anyhow::Error::msg)?;
        }
        match vera20k_core::assets::csf_file::CsfFile::load_active(assets.ships_ares(), |name| {
            assets.get_ref(name)
        }) {
            Ok((table, _)) => {
                session.set_message_lookup(move |label| table.get(label).map(str::to_owned))
            }
            Err(error) => eprintln!("CSF unavailable, returning message labels only: {error}"),
        }
        let mut stdout = std::io::stdout().lock();
        protocol::write_event(&mut stdout, &ready).map_err(anyhow::Error::msg)?;
        drop(ready);
        return match protocol::run(&mut session, std::io::stdin().lock(), stdout)
            .map_err(anyhow::Error::msg)?
        {
            Outcome::Finished => Ok(()),
            Outcome::Failed(error) => Err(anyhow::Error::msg(error)),
        };
    };
    let start = scene.sim().session().tick();
    ensure!(
        scene.sim().session().current_house().is_some(),
        "no player house"
    );
    let trace = std::env::var_os("VERA_TRACE_HOUSES").is_some();
    if trace {
        trace_houses(scene.sim());
    }
    let mut hashes = Vec::new();
    let mut effect_count = 0usize;
    let mut messages = std::collections::BTreeMap::<String, u32>::new();
    if peer.is_some() {
        use vera20k_core::sim::{
            replay::{ReplayNetworkBoundary, prepare_authored_replay_world},
            world::{FrameEffects, TickLane},
        };
        prepare_authored_replay_world(&mut scene.runtime.simulation);
        scene
            .runtime
            .simulation
            .hash_state_every(std::num::NonZeroU64::MIN);
        let mut boundary = ReplayNetworkBoundary {
            checksum: Default::default(),
            every_frame_network: true,
        };
        for _ in 0..frames {
            let frame = scene.runtime.advance_frame(
                &[],
                headless_scenario::SIM_TICK_MS,
                TickLane::Ordinary,
                &mut FrameEffects::empty().with_network_commands(&mut boundary),
            )?;
            ensure!(frame.tick.frame_committed, "network frame did not commit");
            hashes.push(
                frame
                    .tick
                    .state_hash
                    .ok_or_else(|| anyhow::anyhow!("missing state hash"))?,
            );
        }
    } else {
        #[cfg(feature = "dev-overlays")]
        let trace_triggers = std::env::var_os("VERA_TRACE_TRIGGERS").is_some();
        #[cfg(feature = "dev-overlays")]
        if trace_triggers {
            scene.runtime.simulation.record_trigger_springs(true);
        }
        #[cfg(feature = "dev-overlays")]
        let trace_actor = std::env::var("VERA_TRACE_ACTOR").ok();
        for i in 0..frames {
            use vera20k_core::sim::{
                trigger_runtime::TriggerEffect,
                world::{FrameEffects, TickLane},
            };
            let step = scene.runtime.advance_frame(
                &[],
                headless_scenario::SIM_TICK_MS,
                TickLane::Ordinary,
                &mut FrameEffects::default(),
            )?;
            #[cfg(feature = "dev-overlays")]
            if trace_triggers {
                let (springs, _) = scene.runtime.simulation.take_trigger_trace();
                for spring in springs {
                    let mut record = serde_json::to_value(&spring)?;
                    for section in ["Triggers", "Events", "Actions"] {
                        if let Some(row) = scene
                            .map
                            .ini
                            .section_or_empty(section)
                            .raw_value(&spring.trigger)
                        {
                            record[section] = serde_json::Value::String(row.to_owned());
                        }
                    }
                    eprintln!("spring {record}");
                }
            }
            #[cfg(feature = "dev-overlays")]
            if let Some(kind) = &trace_actor
                && i % 15 == 0
            {
                trace_actor_teams(scene.sim(), &scene.map.ini, kind);
            }
            effect_count += step.trigger_effects.len();
            for effect in step.trigger_effects {
                if let TriggerEffect::LocalizedMessage { csf_label } = effect {
                    messages.entry(csf_label).or_insert(i + 1);
                }
            }
            if trace && matches!(i, 0 | 4 | 20 | 45 | 89 | 90) {
                trace_houses(scene.sim());
            }
        }
    }
    let committed = scene
        .sim()
        .session()
        .tick()
        .checked_sub(start)
        .ok_or_else(|| anyhow::anyhow!("scenario clock went backwards"))?;
    let sim = scene.sim();
    let mut launches = std::collections::BTreeMap::new();
    for (owner, weapons) in sim.super_weapons() {
        for (kind, instance) in weapons {
            if instance.ares_launch_count() > 0 {
                launches
                    .entry(sim.interner().resolve(*owner))
                    .or_insert_with(std::collections::BTreeMap::new)
                    .insert(sim.interner().resolve(*kind), instance.ares_launch_count());
            }
        }
    }
    let rules = &scene.runtime.resources.rules;
    println!(
        "{}",
        serde_json::json!({
            "map":map, "rules":assets.ini_roots().rules(), "ares":rules.ares(), "phobos":rules.phobos(),
            "houses":scene.sim().houses().len(), "theater":scene.map.header.theater,
            "triggers":scene.map.ini.section_or_empty("Triggers").entry_count(),
            "campaign_rows":scene.sim().session().campaign_house_difficulties().map(|(human,ai)|[human as i32,ai as i32]),
            "frames":committed, "lockstep":hashes, "outcome":format!("{:?}",scene.sim().session().outcome_request()),
            "defeated":scene.sim().local_player_defeated(),
            "globals":scene.sim().global_variables().iter().enumerate().filter_map(|(i,v)|v.then_some(i)).collect::<Vec<_>>(),
            "ares_launches":launches, "local_trigger_effects":effect_count, "first_messages":messages,
            "mode_trigger":scene.map.ini.section_or_empty("Triggers").is_present("MODEINT1"),
        })
    );
    ensure!(
        committed == u64::from(frames),
        "only {committed}/{frames} frames advanced"
    );
    Ok(())
}

/// Resolve human countries, colours and available starts for all co-op modes.
fn coop_session(map: &str, setup: &ClientCoop) -> Result<SkirmishLaunchSession> {
    let difficulty = match setup.difficulty {
        0 => AiDifficulty::Hard,
        1 => AiDifficulty::Normal,
        _ => AiDifficulty::Easy,
    };
    let country = |index: u8| LaunchCountry::from_country_index(u32::from(index));
    let enemies: Vec<_> = setup
        .opponents
        .iter()
        .map(|seat| (country(seat.country), difficulty))
        .collect();
    let mut session = headless_scenario::battle_session(map, &enemies);
    session.mode.override_file.clear();
    // Co-op allies may deliberately share the player's color. The catalog
    // specifies the excluded player colors separately from the AI roster.
    let mut colors = setup
        .colors
        .iter()
        .copied()
        .filter(|c| !setup.excluded_colors.contains(c));
    let countries: Vec<_> = (0..setup.side_count)
        .filter(|c| !setup.excluded_countries.contains(c))
        .collect();
    ensure!(!countries.is_empty(), "No eligible player countries");
    // Scripted house checks can depend on seat order even when the
    // catalog allows all permutations. Use the same roster for every peer.
    let countries = match std::env::var("VERA_COOP_COUNTRIES") {
        Ok(order) => {
            let selected = order
                .split(',')
                .map(|id| id.trim().parse::<u8>())
                .collect::<Result<Vec<_>, _>>()?;
            ensure!(
                selected.len() == usize::from(setup.players),
                "VERA_COOP_COUNTRIES requires {} human seats",
                setup.players
            );
            for id in &selected {
                ensure!(countries.contains(id), "Country {id} unavailable on {map}");
            }
            selected
        }
        Err(std::env::VarError::NotPresent) => countries,
        Err(err) => return Err(err.into()),
    };
    let mut starts = (0..8).filter(|s| !setup.opponents.iter().any(|seat| seat.start == *s));
    let template = session.humans.remove(0);
    for index in 0..setup.players {
        let mut human = template.clone();
        human.name = format!("Player{}", index + 1);
        human.raw_slot_index = Some(index);
        human.slot.country = country(countries[usize::from(index) % countries.len()]);
        human.slot.color_index = colors
            .next()
            .ok_or_else(|| anyhow::anyhow!("No eligible player color"))?;
        human.slot.team = LaunchTeam::Team(0);
        human.slot.start_position = LaunchStartPosition::Position(
            starts
                .next()
                .ok_or_else(|| anyhow::anyhow!("No free start"))?,
        );
        session.humans.push(human);
    }
    for (i, (ai, seat)) in session
        .opponents
        .iter_mut()
        .zip(&setup.opponents)
        .enumerate()
    {
        ai.raw_slot_index = setup.players + i as u8;
        ai.team = LaunchTeam::Team(u8::from(!seat.allied));
        ai.start_position = LaunchStartPosition::Position(seat.start);
        ai.color_index = seat.color;
    }
    let o = &mut session.options;
    o.unit_count = setup.unit_count.unwrap_or(o.unit_count);
    o.starting_credits = setup.credits.unwrap_or(o.starting_credits);
    o.tech_level = setup.tech_level.unwrap_or(o.tech_level);
    o.short_game = setup.short_game.unwrap_or(o.short_game);
    o.crates = setup.crates.unwrap_or(o.crates);
    o.mcv_redeploy = setup.redeploy.unwrap_or(o.mcv_redeploy);
    o.build_off_ally = setup.build_off_ally.unwrap_or(o.build_off_ally);
    Ok(session)
}

fn map_code(path: &Path) -> Result<IniFile> {
    let mut bytes = vera20k_core::util::content_crypt::read_bounded(path, 4 * 1024 * 1024)?;
    bytes.push(b'\n');
    let ini = IniFile::from_bytes(&bytes)?;
    for section in ini.section_names() {
        ensure!(
            !section.to_ascii_lowercase().starts_with("replacemap")
                && !section.eq_ignore_ascii_case("GameModeIncludes"),
            "Unsupported map code section {section}"
        );
    }
    Ok(ini)
}

fn trace_houses(sim: &vera20k_core::sim::world::Simulation) {
    eprintln!("frame={}", sim.session().tick());
    #[cfg(feature = "dev-overlays")]
    if std::env::var_os("VERA_TRACE_STARTS").is_some() {
        for (&index, &owner) in sim.session().start_slot_houses() {
            let waypoint = sim.session().waypoint_cell(index as i32);
            let terrain =
                waypoint.and_then(|(x, y)| sim.resolved_terrain()?.cell(x as u16, y as u16));
            let start = terrain.map(|c| {
                (
                    c.land_type,
                    c.zone_type,
                    c.overlay_blocks,
                    c.terrain_object_blocks,
                )
            });
            let positions = sim
                .entities()
                .values_sorted()
                .filter(|e| e.owner() == owner && sim.entities().is_object_alive(e.stable_id()))
                .take(6)
                .map(|e| {
                    (
                        sim.interner().resolve(e.type_ref()),
                        e.position.rx(),
                        e.position.ry(),
                    )
                })
                .collect::<Vec<_>>();
            eprintln!(
                "start {index} {} {waypoint:?} {start:?} {positions:?}",
                sim.interner().resolve(owner)
            );
        }
    }
    for house in sim.houses().in_order().filter(|h| !h.multiplay_passive()) {
        let mut types = std::collections::BTreeMap::new();
        for entity in sim
            .entities()
            .values_sorted()
            .filter(|e| e.owner() == house.name() && sim.entities().is_object_alive(e.stable_id()))
        {
            *types
                .entry(sim.interner().resolve(entity.type_ref()))
                .or_insert(0) += 1;
        }
        eprintln!(
            "{} human={} defeated={} {:?}",
            sim.interner().resolve(house.name()),
            house.is_human(),
            house.is_defeated(),
            types
        );
    }
}

/// Follow an objective unit and the actors targeting it during a scripted mission.
#[cfg(feature = "dev-overlays")]
fn trace_actor_teams(sim: &vera20k_core::sim::world::Simulation, ini: &IniFile, kind: &str) {
    let names = sim.interner();
    let roster = sim.team_script_vm();
    let entities = sim.entities();
    let watched = entities
        .iter_with_hot()
        .filter(|(_, e, h)| h.is_alive() && names.resolve(e.type_ref()).eq_ignore_ascii_case(kind))
        .map(|(id, _, _)| id)
        .collect::<Vec<_>>();
    for (id, e, hot) in entities.iter_with_hot() {
        let target = entities.attack_target_of(id).and_then(|t| t.object_id());
        if !watched.contains(&id) && !target.is_some_and(|t| watched.contains(&t)) {
            continue;
        }
        let team = roster.team_of(id).and_then(|t| roster.team(t)).map(|t| {
            let script = names.resolve(t.script_id());
            let line = t.cursor();
            serde_json::json!({
                "id":t.id(), "type":t.team_type_id().map(|k| names.resolve(k)),
                "script":script, "line":line,
                "order":ini.section_or_empty(script).raw_value(&line.to_string()),
                "formed":t.formed(),"suspended":t.is_suspended(),"members":t.members().collect::<Vec<_>>()
            })
        });
        eprintln!(
            "actor {}",
            serde_json::json!({
                "tick":sim.session().tick(), "id":id, "type":names.resolve(e.type_ref()),
                "owner":names.resolve(e.owner()), "cell":[e.position.rx(), e.position.ry()],
                "hp":hot.health().current(),"mission":format!("{:?}",entities.current_mission(id)),
                "target":target, "team":team,
            })
        );
    }
}
