//! Exercise a selected mod's scenario bootstrap and first simulation frames.
#[cfg(feature = "dev-overlays")]
#[path = "scenario_check/flow.rs"]
mod flow;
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
    client_coop::map_code,
    headless_scenario::{self, SelectedScenario},
    rules::ini_parser::IniFile,
    sim::{scenario_bootstrap::MatchLaunchDescriptor, world::Simulation},
    skirmish_launch::{AiDifficulty, LaunchCountry, SkirmishLaunchSession},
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
        let roster = coop_session(map, &setup)?;
        for seat in 0..roster.humans.len() {
            let mut session = roster.clone();
            session.local_player_index = seat;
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
    let mut client_files = Vec::new();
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
            client_files = setup
                .code
                .iter()
                .filter_map(|path| path.file_name()?.to_str())
                .collect();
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
            // Replay the same timing settings as a live peer, including before
            // House construction. Only the command transport differs.
            if peer.is_some() {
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
    let verify = if live && std::env::var_os("VERA_VERIFY_REPLAY").is_some() {
        let SelectedScenario::Lan(launch, code) = &scenario else {
            anyhow::bail!("replay verification requires a LAN scenario")
        };
        Some((*launch, *code))
    } else {
        None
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
        #[cfg(feature = "dev-overlays")]
        let trace = peer
            .is_none()
            .then(ScenarioTrace::from_env)
            .filter(ScenarioTrace::enabled)
            .map(|trace| (trace, scene.map.ini.clone()));
        let (mut session, ready) = Session::from_loaded(scene, map.to_owned(), seed, None, false)
            .map_err(anyhow::Error::msg)?;
        #[cfg(feature = "dev-overlays")]
        if let Some((trace, ini)) = trace {
            session.set_frame_trace(trace.springs, move |sim, springs| {
                trace
                    .write(sim, &ini, springs)
                    .map_err(|error| error.to_string())
            });
        }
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
        if verify.is_some() {
            session.record_network_match().map_err(anyhow::Error::msg)?;
        }
        let mut stdout = std::io::stdout().lock();
        protocol::write_event(&mut stdout, &ready).map_err(anyhow::Error::msg)?;
        drop(ready);
        let outcome = protocol::run(&mut session, std::io::stdin().lock(), stdout)
            .map_err(anyhow::Error::msg)?;
        trace_final(session.sim());
        return match outcome {
            Outcome::Finished => {
                if let Some((launch, code)) = verify {
                    let ticks = session.take_recording().context("missing LAN recording")?;
                    drop(session);
                    let replay = headless_scenario::load_selected(
                        retail,
                        map,
                        seed,
                        &mut assets,
                        SelectedScenario::Lan(launch, code),
                    )
                    .map_err(anyhow::Error::msg)?;
                    verify_recording(replay, ticks)?;
                }
                Ok(())
            }
            Outcome::Failed(error) => Err(anyhow::Error::msg(error)),
        };
    };
    if std::env::var_os("VERA_TRACE_MISSION_TEXT").is_some() {
        let (table, supplements) =
            vera20k_core::assets::csf_file::CsfFile::load_active(assets.ships_ares(), |name| {
                assets.get_ref(name)
            })
            .context("loading mission text for the action report")?;
        eprintln!("supplements {}", serde_json::to_string(&supplements)?);
        let mut triggers: Vec<_> = scene.map.triggers.keys().collect();
        triggers.sort_unstable();
        for id in triggers {
            let Some(actions) = scene.map.actions.get(id) else {
                continue;
            };
            for (slot, action) in actions.entries().iter().enumerate() {
                if !matches!(action.kind, 11 | 103) {
                    continue;
                }
                let label = action.csf_label();
                let chars = table.get(label).map(|s| s.trim().chars().count());
                let record = serde_json::json!({
                    "trigger": id, "slot": slot, "action": action.kind,
                    "label": label, "chars": chars,
                });
                eprintln!("message {record}");
            }
        }
    }
    #[cfg(feature = "dev-overlays")]
    let flow_interval = std::env::var("VERA_TRACE_FLOW")
        .ok()
        .map(|s| s.parse::<std::num::NonZeroU32>())
        .transpose()
        .context("VERA_TRACE_FLOW requires a positive sampling interval")?;
    #[cfg(feature = "dev-overlays")]
    if flow_interval.is_some() {
        flow::definitions(&scene.map);
        flow::snapshot(scene.sim(), &scene.runtime.resources.rules);
    }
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
        #[cfg(feature = "dev-overlays")]
        let diagnostics = ScenarioTrace::start(&mut scene.runtime.simulation);
        for _ in 0..frames {
            let frame = scene.runtime.advance_frame(
                &[],
                headless_scenario::SIM_TICK_MS,
                TickLane::Ordinary,
                &mut FrameEffects::empty().with_network_commands(&mut boundary),
            )?;
            ensure!(frame.tick.frame_committed, "network frame did not commit");
            #[cfg(feature = "dev-overlays")]
            diagnostics.drain(&mut scene.runtime.simulation, &scene.map.ini)?;
            hashes.push(
                frame
                    .tick
                    .state_hash
                    .ok_or_else(|| anyhow::anyhow!("missing state hash"))?,
            );
        }
    } else {
        #[cfg(feature = "dev-overlays")]
        let diagnostics = ScenarioTrace::start(&mut scene.runtime.simulation);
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
            diagnostics.drain(&mut scene.runtime.simulation, &scene.map.ini)?;
            #[cfg(feature = "dev-overlays")]
            if flow_interval.is_some_and(|n| i == 0 || i + 1 == frames || (i + 1) % n.get() == 0) {
                flow::snapshot(scene.sim(), &scene.runtime.resources.rules);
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
    trace_final(sim);
    let launches = launch_counts(sim);
    let rules = &scene.runtime.resources.rules;
    let options = sim.session().game_options();
    // Inspect the live bindings after all rules, mode and scenario passes.
    // An earlier pass can report an unknown name before the registry is ready.
    if let Ok(list) = std::env::var("VERA_TRACE_ARMOR") {
        let mut warheads = Vec::new();
        for name in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let warhead = rules
                .warhead(name)
                .with_context(|| format!("unknown trace warhead {name}"))?;
            warheads.push((name, warhead));
        }
        let mut interactions = std::collections::BTreeMap::new();
        for object in rules.all_objects() {
            let armor = object.armor_id();
            let index = armor.index();
            let binding = serde_json::json!({
                "object": object.id, "armor": object.armor, "index": index,
            });
            eprintln!("armor {binding}");
            interactions.entry(index).or_insert_with(|| {
                let mut effects = std::collections::BTreeMap::new();
                for &(name, warhead) in &warheads {
                    let effect = warhead.interaction(armor);
                    effects.insert(
                        name,
                        serde_json::json!({
                            "multiplier": f64::from_bits(effect.multiplier().bits()),
                            "fire": effect.can_fire(),
                            "retaliate": effect.can_retaliate(),
                            "acquire": effect.can_passively_acquire(),
                        }),
                    );
                }
                effects
            });
        }
        eprintln!("versus {}", serde_json::to_string(&interactions)?);
    }
    let mut checked_types = std::collections::BTreeMap::new();
    if let Ok(types) = std::env::var("VERA_TRACE_RULE_TYPES") {
        for name in types.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let value = rules.object(name).map(|object| {
                serde_json::json!({"tech_level":object.tech_level, "spyable":object.spyable})
            });
            checked_types.insert(name.to_owned(), value);
        }
    }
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
            "client_files":client_files, "checked_types":checked_types,
            "game_options":{
                "multi_engineer":options.multi_engineer, "fog_of_war":options.fog_of_war,
                "build_off_ally":options.build_off_ally, "ally_change_allowed":options.ally_change_allowed,
                "short_game":options.short_game, "credits":options.starting_credits,
            },
            "mode_trigger":scene.map.ini.section_or_empty("Triggers").is_present("MODEINT1"),
        })
    );
    ensure!(
        committed == u64::from(frames),
        "only {committed}/{frames} frames advanced"
    );
    Ok(())
}

/// Run the real admissions through the replay queue on a fresh copy of
/// the selected mod scenario. No untrusted command file is involved.
fn verify_recording(
    mut scene: headless_scenario::HeadlessScenario,
    ticks: Vec<vera20k_core::play_cli::RecordedFrame>,
) -> Result<()> {
    use vera20k_core::sim::{
        replay::ReplayNetworkBoundary,
        world::{FrameEffects, TickLane},
    };
    let runtime = &mut scene.runtime;
    runtime.simulation.prepare_authored_replay_world();
    runtime
        .simulation
        .hash_state_every(std::num::NonZeroU64::MIN);
    let mut boundary = ReplayNetworkBoundary {
        checksum: Default::default(),
        every_frame_network: true,
    };
    // Observe the replay only. Blocking diagnostic writes during the live
    // session could stall a peer while its partner waits for commands.
    #[cfg(feature = "dev-overlays")]
    let diagnostics = ScenarioTrace::start(&mut runtime.simulation);
    let mut commands = 0usize;
    for entry in ticks {
        commands += entry.commands.len();
        let due = runtime.simulation.take_due_replay_commands(entry.commands);
        let step = runtime.advance_frame(
            &due,
            headless_scenario::SIM_TICK_MS,
            TickLane::Ordinary,
            &mut FrameEffects::empty().with_network_commands(&mut boundary),
        )?;
        ensure!(
            step.tick.frame_committed
                && step.tick.tick == entry.tick
                && step.network_failure.is_none()
                && !step.network_waiting
                && !step.outcome_waiting,
            "LAN playback failed at tick {}",
            entry.tick
        );
        ensure!(
            step.tick.state_hash.is_some() && step.tick.state_hash == entry.state_hash,
            "LAN playback state mismatch at tick {} after {} commands",
            entry.tick,
            commands
        );
        #[cfg(feature = "dev-overlays")]
        diagnostics.drain(&mut runtime.simulation, &scene.map.ini)?;
    }
    eprintln!(
        "verified {}",
        serde_json::json!({"frames": scene.sim().session().tick(), "commands": commands})
    );
    Ok(())
}

fn launch_counts(
    sim: &Simulation,
) -> std::collections::BTreeMap<&str, std::collections::BTreeMap<&str, i32>> {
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
    launches
}

fn trace_final(sim: &Simulation) {
    if std::env::var_os("VERA_TRACE_FINAL_STATE").is_none() {
        return;
    }
    eprintln!(
        "final {}",
        serde_json::json!({
            "tick": sim.session().tick(),
            "ares_launches": launch_counts(sim),
            "owners": sim.state_hash_owners().as_slice(),
        })
    );
}

fn coop_session(map: &str, setup: &ClientCoop) -> Result<SkirmishLaunchSession> {
    let order = std::env::var_os("VERA_COOP_COUNTRIES")
        .map(|value| {
            value
                .into_string()
                .map_err(|_| anyhow::anyhow!("invalid country list"))
        })
        .transpose()?;
    let count = |name: &str, default: usize| -> Result<usize> {
        match std::env::var(name) {
            Ok(text) => Ok(text.parse()?),
            Err(std::env::VarError::NotPresent) => Ok(default),
            Err(e) => Err(e.into()),
        }
    };
    let allies = count("VERA_COOP_AI", 0)?;
    let humans = count(
        "VERA_COOP_PLAYERS",
        if allies == 0 {
            usize::from(setup.players)
        } else {
            1
        },
    )?;
    vera20k_core::client_coop::session_with_roster(map, setup, order.as_deref(), humans, allies)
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

#[cfg(feature = "dev-overlays")]
struct ScenarioTrace {
    springs: bool,
    actors: Vec<String>,
}

#[cfg(feature = "dev-overlays")]
impl ScenarioTrace {
    fn from_env() -> Self {
        Self {
            springs: std::env::var_os("VERA_TRACE_TRIGGERS").is_some(),
            actors: std::env::var("VERA_TRACE_ACTOR")
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect(),
        }
    }

    fn enabled(&self) -> bool {
        self.springs || !self.actors.is_empty()
    }

    fn start(sim: &mut Simulation) -> Self {
        let trace = Self::from_env();
        if trace.springs {
            sim.record_trigger_springs(true);
        }
        trace
    }

    fn drain(&self, sim: &mut Simulation, ini: &IniFile) -> Result<()> {
        if self.enabled() {
            let (springs, _) = sim.take_trigger_trace();
            self.write(sim, ini, &springs)?;
        }
        Ok(())
    }

    fn write(
        &self,
        sim: &Simulation,
        ini: &IniFile,
        springs: &[vera20k_core::sim::trigger_runtime::TriggerSpringRecord],
    ) -> Result<()> {
        for spring in springs {
            let mut record = serde_json::to_value(spring)?;
            for section in ["Triggers", "Events", "Actions"] {
                if let Some(row) = ini.section_or_empty(section).raw_value(&spring.trigger) {
                    record[section] = serde_json::Value::String(row.to_owned());
                }
            }
            eprintln!("spring {record}");
        }
        if !self.actors.is_empty() && sim.session().tick() % 15 == 1 {
            trace_actor_teams(sim, ini, &self.actors);
        }
        Ok(())
    }
}

/// Follow an objective unit and the actors targeting it during a scripted mission.
#[cfg(feature = "dev-overlays")]
fn trace_actor_teams(sim: &Simulation, ini: &IniFile, kinds: &[String]) {
    let names = sim.interner();
    let roster = sim.team_script_vm();
    let entities = sim.entities();
    let watched = entities
        .iter_with_hot()
        .filter(|(_, e, h)| {
            h.is_alive()
                && kinds
                    .iter()
                    .any(|kind| names.resolve(e.type_ref()).eq_ignore_ascii_case(kind))
        })
        .map(|(id, _, _)| id)
        .collect::<std::collections::BTreeSet<_>>();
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
