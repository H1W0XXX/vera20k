//! Live UDP for a single co-op participant or all seats on localhost.
use anyhow::{Context, Result, ensure};
use std::{
    net::{Ipv4Addr, SocketAddrV4},
    num::{NonZeroU32, NonZeroU64},
    time::{Duration, Instant},
};
use vera20k_core::{
    headless_scenario::{HeadlessScenario, SIM_TICK_MS},
    sim::{
        command::{CommandEnvelope, CommandRecord, StopRecord},
        command_queue::FrameChecksumState,
        world::{
            FrameEffects, NetworkCommandBoundary, NetworkCommandError, NetworkCommandQueues,
            NetworkQueueContext, NetworkQueuePass, Simulation, TickLane,
        },
    },
};
use vera20k_net::net::{
    live_commands::{LiveCommandMode, LiveCommandSession, StartupAgreement},
    reliable::{LanConnectionConfig, LanConnections, RetryTiming},
    udp::{LanUdpTransport, UdpBindConfig},
};

pub(super) const AHEAD: i32 = 10;

pub(super) struct Peer {
    live: LiveCommandSession,
    checksums: FrameChecksumState,
    started: Instant,
}

impl NetworkCommandBoundary for Peer {
    fn exchange_commands(
        &mut self,
        context: NetworkQueueContext,
        queues: &mut NetworkCommandQueues<'_>,
    ) -> Result<Option<NetworkQueuePass>, NetworkCommandError> {
        let ms = self.started.elapsed().as_millis() as u32;
        let ahead = queues.max_ahead_frames().unwrap_or(AHEAD);
        self.live
            .poll(
                queues,
                context,
                ahead,
                1000 + ms / 16,
                ms.wrapping_add(16000),
                0,
            )
            .map(Some)
            .map_err(|e| NetworkCommandError::Unavailable(e.to_string()))
    }
    fn record_frame_checksum(&mut self, frame: u32, checksum: u32) {
        self.checksums.record_frame_checksum(frame, checksum);
    }
    fn compare_frame_info(
        &self,
        record: &CommandRecord,
        frame: i32,
    ) -> Result<bool, NetworkCommandError> {
        NetworkCommandBoundary::compare_frame_info(&self.checksums, record, frame)
    }
}

fn bind(addr: SocketAddrV4) -> Result<LanUdpTransport> {
    let (timing, _) = RetryTiming::lan_gameplay(|| 0);
    Ok(LanUdpTransport::bind(
        UdpBindConfig {
            primary: addr,
            alternate: SocketAddrV4::new(*addr.ip(), 0),
        },
        LanConnections::new(LanConnectionConfig::default(), timing),
    )?)
}

fn local_id(scene: &HeadlessScenario) -> Result<i8> {
    let sim = scene.sim();
    let house = sim.session().current_house().context("no local house")?;
    Ok(i8::try_from(
        sim.houses()
            .index_of(house)
            .context("missing house index")?,
    )?)
}

pub(super) fn run(mut scenes: Vec<HeadlessScenario>, seed: u32, frames: u32) -> Result<()> {
    let count = scenes.len();
    ensure!(count >= 2, "UDP requires at least two human seats");
    let ids = scenes.iter().map(local_id).collect::<Result<Vec<_>>>()?;
    let wires = (0..count)
        .map(|_| bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)))
        .collect::<Result<Vec<_>>>()?;
    let addresses = wires
        .iter()
        .map(|w| w.primary_addr())
        .collect::<std::io::Result<Vec<_>>>()?;
    let mut peers = Vec::new();
    for (i, (scene, wire)) in scenes.iter_mut().zip(wires).enumerate() {
        peers.push(make_peer(scene, &ids, i, seed, wire, &addresses)?);
    }

    let mut applied = vec![Vec::new(); count];
    let mut issued = Vec::new();
    for frame in 0..frames {
        // Send an actual local order only from its owner's command queue.
        // Some co-op maps start all units in scripted reinforcements.
        if frame == 5 && frames >= 40 {
            for scene in &mut scenes {
                let sim = &mut scene.runtime.simulation;
                let owner = sim.session().current_house().context("no issuing house")?;
                let actor = sim
                    .entities()
                    .values_sorted()
                    .filter(|e| e.owner() == owner && sim.entities().is_object_alive(e.stable_id()))
                    .map(|e| e.stable_id())
                    .next();
                if let Some(actor) = actor {
                    let record = sim
                        .encode_stop_record(owner, actor)
                        .context("cannot encode stop")?;
                    issued.push((record.house_id(), i32::try_from(actor)?));
                    ensure!(
                        sim.issue_local_command(CommandEnvelope::synchronized(
                            record,
                            sim.session().tick()
                        )),
                        "stop rejected"
                    );
                }
            }
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut hashes = vec![None; count];
        while hashes.iter().any(Option::is_none) {
            for (i, (scene, peer)) in scenes.iter_mut().zip(&mut peers).enumerate() {
                if hashes[i].is_some() {
                    continue;
                }
                let mut on_command = |_: &Simulation, record: &CommandRecord, ok: bool| {
                    if let Some(stop) = StopRecord::decode(record) {
                        applied[i].push((stop.house_id, stop.entity_id, stop.frame, ok));
                    }
                };
                let mut effects = FrameEffects::empty()
                    .with_network_commands(peer)
                    .with_command_applied(&mut on_command);
                let rt = &mut scene.runtime;
                let out = if rt.simulation.pending_network_wait() {
                    rt.resume_network_wait(&mut effects)?
                } else {
                    rt.advance_frame(&[], SIM_TICK_MS, TickLane::Ordinary, &mut effects)?
                };
                ensure!(
                    out.network_failure.is_none(),
                    "network failure on seat {i}, frame {frame}: {:?}",
                    out.network_failure
                );
                if out.tick.frame_committed {
                    hashes[i] = Some(out.tick.state_hash.context("missing frame hash")?);
                }
            }
            ensure!(Instant::now() < deadline, "UDP stalled on frame {frame}");
            std::thread::yield_now();
        }
        ensure!(
            hashes.iter().all(|h| *h == hashes[0]),
            "desync on frame {frame}: {hashes:?}"
        );
    }
    ensure!(
        peers.iter().all(|p| !p.live.startup_pending()),
        "incomplete handshake"
    );
    ensure!(
        applied.iter().all(|a| a == &applied[0]),
        "different dispatch results: {applied:?}"
    );
    println!(
        "{}",
        serde_json::json!({"transport":"udp-loopback","seats":count,"frames":frames,"issued":issued,"dispatched_per_seat":applied[0],"sent":peers.iter().map(|p|p.live.sent_commands()).collect::<Vec<_>>() })
    );
    ensure!(
        issued.iter().all(|&(h, id)| applied[0]
            .iter()
            .any(|&(house, actor, _, _)| (house, actor) == (h, id))),
        "missing synchronized command"
    );
    Ok(())
}

fn endpoints(list: &str, seats: usize) -> Result<Vec<SocketAddrV4>> {
    let peers = list
        .split(',')
        .map(|s| s.trim().parse::<SocketAddrV4>())
        .collect::<Result<Vec<_>, _>>()?;
    ensure!(
        seats >= 2 && peers.len() == seats,
        "expected {seats} peer endpoints and at least two seats"
    );
    for (i, addr) in peers.iter().enumerate() {
        let ip = addr.ip();
        ensure!(
            addr.port() != 0 && !ip.is_unspecified() && !ip.is_multicast() && !ip.is_broadcast(),
            "expected a unicast address and nonzero port for seat {i}"
        );
        ensure!(
            !peers[..i].contains(addr),
            "duplicate endpoint for seat {i}"
        );
    }
    Ok(peers)
}

pub(super) fn connect(
    scene: &mut HeadlessScenario,
    names: &[String],
    seat: usize,
    seed: u32,
) -> Result<Peer> {
    let addresses = endpoints(
        &std::env::var("VERA_PEERS")
            .context("set VERA_PEERS to the comma-separated IPv4:port list in seat order")?,
        names.len(),
    )?;
    let sim = scene.sim();
    let ids = names
        .iter()
        .map(|name| {
            let house = sim.interner().get(name).context("missing player name")?;
            Ok(i8::try_from(
                sim.houses()
                    .index_of(house)
                    .context("missing player house")?,
            )?)
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        ids.get(seat) == Some(&local_id(scene)?),
        "wrong local house"
    );
    let wire = bind(addresses[seat]).context("binding local peer endpoint")?;
    make_peer(scene, &ids, seat, seed, wire, &addresses)
}

fn make_peer(
    scene: &mut HeadlessScenario,
    ids: &[i8],
    seat: usize,
    seed: u32,
    mut wire: LanUdpTransport,
    addresses: &[SocketAddrV4],
) -> Result<Peer> {
    for (i, &addr) in addresses.iter().enumerate() {
        if seat != i {
            wire.connections_mut().add_peer(i32::from(ids[i]), addr)?;
        }
    }
    let rules = &scene.runtime.resources.rules;
    let digest = format!(
        "{:016x}-{:016x}",
        rules.simulation_config_hash(),
        scene.map.ini.content_hash()
    );
    let sim = &mut scene.runtime.simulation;
    sim.prepare_authored_replay_world();
    sim.hash_state_every(NonZeroU64::MIN);
    let rate = NonZeroU32::new(5).unwrap();
    let agreement = StartupAgreement::new(
        (0u8..).zip(ids.iter().copied()),
        0..ids.len() as u8,
        seed,
        AHEAD,
        30,
        rate,
        sim.state_hash(),
        rules.file_inputs_hash(),
        env!("CARGO_PKG_VERSION"),
        &digest,
    )?;
    Ok(Peer {
        live: LiveCommandSession::new(
            agreement,
            wire,
            ids[seat],
            seed,
            rate,
            LiveCommandMode::Lan,
            None,
        )?,
        checksums: Default::default(),
        started: Instant::now(),
    })
}
