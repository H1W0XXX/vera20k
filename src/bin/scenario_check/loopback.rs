//! Run the selected co-op seats together using real UDP on localhost.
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

struct Peer {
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

fn bind() -> Result<LanUdpTransport> {
    let addr = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0);
    let (timing, _) = RetryTiming::lan_gameplay(|| 0);
    Ok(LanUdpTransport::bind(
        UdpBindConfig {
            primary: addr,
            alternate: addr,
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
    let wires = (0..count).map(|_| bind()).collect::<Result<Vec<_>>>()?;
    let addresses = wires
        .iter()
        .map(|w| w.primary_addr())
        .collect::<std::io::Result<Vec<_>>>()?;
    let rate = NonZeroU32::new(5).unwrap();
    let mut peers = Vec::new();
    for (i, (scene, mut wire)) in scenes.iter_mut().zip(wires).enumerate() {
        for (j, &addr) in addresses.iter().enumerate() {
            if i != j {
                wire.connections_mut().add_peer(i32::from(ids[j]), addr)?;
            }
        }
        let sim = &mut scene.runtime.simulation;
        sim.prepare_authored_replay_world();
        sim.hash_state_every(NonZeroU64::MIN);
        let agreement = StartupAgreement::new(
            (0u8..).zip(ids.iter().copied()),
            0..count as u8,
            seed,
            AHEAD,
            30,
            rate,
            sim.state_hash(),
            scene.map.ini.content_hash(),
            env!("CARGO_PKG_VERSION"),
            "",
        )?;
        peers.push(Peer {
            live: LiveCommandSession::new(
                agreement,
                wire,
                ids[i],
                seed,
                rate,
                LiveCommandMode::Lan,
                None,
            )?,
            checksums: Default::default(),
            started: Instant::now(),
        });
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
