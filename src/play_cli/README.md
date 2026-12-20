# Play a skirmish from the CLI

`vera20k-play` starts an offline Yuri’s Revenge skirmish using the headless
scenario loader. It needs the local retail game files. Its process has no
window, graphics adapter, audio device or network listener.

```sh
python3 -m tools.cargo_run -- build --profile fast -p vera20k-core --bin vera20k-play
play_bin=$(python3 -m tools.cargo_run --resolve vera20k-play --profile fast)
"$play_bin" --map Dustbowl.mmx --opponents 1 --difficulty normal --seed 0x5eed
```

Use `--ra2-dir DIR`, `RA2_DIR` or `[Paths] GameDir` in `VERA.INI` to select
retail files, in that order. `--map` accepts a name in the retail game or a
loose map from the local filesystem. `--opponents` accepts 0–7, subject to the
map’s available starts. `--script FILE` streams requests from a file.
`--max-ticks N` caps committed ticks for a bounded run.

`--spectate` has the local player watch, as Skirmish's Observer does: the
opponents play each other, so it needs `--opponents 2` or more, each on a start
of its own. The local house holds nothing and takes no order; `tick` runs the
match, and it ends with `finished` and `match_ended` when one opponent is left.

```sh
"$play_bin" --map Dustbowl.mmx --opponents 2 --difficulty hard --spectate --max-ticks 40000
```

`--bot N=FILE` has the bot module `FILE` play opponent `N` (1–7) instead of the game's AI
([bot seats](../../docs/en/rfcs/0001-wasm-extension-modules.md#6j-bot-seats)). Every bot file must
be in one folder, which the run uses as its Bots folder. With `--spectate`, two bots play each other
and `finished` reports the final state hash:

```sh
"$play_bin" --map Dustbowl.mmx --opponents 2 --spectate --bot 1=bots/rush.wasm --bot 2=bots/armor.wasm
```

## Agent protocol

Read the `ready` event and check its `schema` (`vera20k.play.v1`). Its
`observation` includes the first roster and the local house. Send one UTF-8
JSON object per line on standard input, then read one flushed response on
standard output. Blank lines are ignored. Each request can occupy at most
64 KiB including the newline. Startup and I/O errors go to standard error.

The local unit list omits unselectable objects, including scripted placeholders.
An agent can look up its MCV in `observation.units`, use the returned `id` in
an order, then step the match and examine the resulting roster. The example
ID below is a placeholder and depends on the map and seed.

```jsonl
{"cmd":"state"}
{"cmd":"order","order":{"action":"deploy","unit":2182}}
{"cmd":"tick","ticks":60}
{"cmd":"build_options"}
{"cmd":"order","order":{"action":"build","type_name":"GAPOWR"}}
{"cmd":"tick","ticks":400}
{"cmd":"placement","type_name":"GAPOWR","x":81,"y":33}
```

`order` returns `queued` at the current tick. The simulation decides whether
the order takes effect when it dispatches it. Check the later observation to
verify the result. Several orders can be queued before advancing. Only
`tick` advances the match, in batches of 1–4096 ticks. Time stays paused while
the process waits for the next request. The CLI keeps the current match in
memory and streams responses without accumulating a transcript.

| Request | Response |
| --- | --- |
| `state` | `state` with tick, binary frame, state hash, map dimensions, local economy, own units, contacts and factory queue heads |
| `tick` with `ticks` | `state` for the committed tick or `finished` on a terminal frame or the tick limit |
| `build_options` | `build_options` with currently enabled types, their factory category and cost |
| `placement` with `type_name`, `x`, `y` | `placement` with the simulation’s placement preview |
| `cell` with `x`, `y` | `cell` with fog status and terrain level and native land type for revealed cells |
| `order` with `order` | `queued` or `error` |
| `quit`, or end of input | `finished` with a reason and the final observation |

The observation reports `input_locked` during a scripted input lock. A
`tick` response includes `observation.messages` when mission notices
arrived, including on a final tick. Each entry carries the simulation
`tick`, the original `label` and the resolved `text` or null. Repeated
messages stay in delivery order. A later `state` does not repeat them.
The mod checker uses the selected game's CSF and active Ares tables.

Coordinates are map cells (`rx`, `ry`). Object IDs are scoped to the match.
`units` includes units and buildings whose owner accepts local tactical
orders, including secondary campaign houses with `PlayerControl=yes`.
The `owner` field preserves their individual house names. Production and
economy still report the primary house. `contacts` shows other objects in currently visible cells. It can expose the actual type
of a cloaked or disguised object in such a cell. The hash is a 16-digit hex
string. Factory heads report `Building`, `Paused` or `Done`. Placement and
cell reads leave the simulation tick unchanged.

| Order action | Fields |
| --- | --- |
| `deploy`, `stop` | `unit` |
| `move`, `attack_move`, `attack_cell`, `guard` | `unit`, `x`, `y` |
| `attack` | `unit`, `target` |
| `capture`, `plant_c4` | `unit`, `building` |
| `rally` | `producers` (array of IDs), `x`, `y` |
| `build` | `type_name` |
| `cancel_build` | `type_name`, optional `all` (defaults to `false`) |
| `place`, `super_weapon` | `type_name`, `x`, `y` |
| `place_mobile` | `category` (`Infantry`, `Vehicle`, `Ship` or `Aircraft`) |
| `sell`, `repair` | `building` |
| `unload` | `transport` |

`error` with `fatal: false` leaves the process ready for another request. A
terminal `finished` event is followed by exit status 0. A startup, I/O or
fatal frame failure exits nonzero.

An external agent owns decisions and restart policy. For continuous play, it
can keep the child’s stdin open, alternate orders and step requests, record
responses it needs, and start a new child after `finished`. The first version
covers offline skirmish. Campaign, save/resume and online rooms are outside the
current protocol.

## Selected mod scenarios

Build the headless scenario driver from the workspace root. Keep the built
Terrain directory next to the executable. Supply the retail directory and the
selected mod directory separately. For a combined installation both arguments
can point to the same directory. Use a private working copy of the game data.

```sh
python3 -m tools.cargo_run -- build --profile fast -p vera20k-core --bin scenario-check
check=$(python3 -m tools.cargo_run --resolve scenario-check --profile fast)
ulimit -s 65536
"$check" "$retail" "$mod" mission AREDDAWN.MAP 120
"$check" "$retail" "$mod" 'coop:Mission Hard' MapsMO/Mission/coop_antigrav.map 120
printf '%s\n' '{"cmd":"tick","ticks":120}' '{"cmd":"quit"}' |
  "$check" "$retail" "$mod" 'coop:Challenge Medium' MapsMO/Challenge/c_freedom.map play
```

Use the campaign scenario name for `mission`. Use the relative map path and
an exact mode from the external client's map catalog for `coop:MODE`.
The latter reads ClientDefinitions, the map catalog, mode code and forced
options. By default it uses the minimum human count and the first available
sides, colors and starts. Set `VERA_COOP_PLAYERS` for the human count and
`VERA_COOP_AI` for the number of friendly computer players. With positive
`VERA_COOP_AI` the human count defaults to one. The combined count must fit
the catalog limits and leave room for fixed houses. Idle human seats receive
no orders. A map can stage its starting units outside the visible rectangle.
For a loose file without a catalog entry, `battle` takes an absolute path
and starts a generic skirmish. Its enemies, triggers and victory conditions
can differ from the intended co-op configuration.

When a briefing assigns a country to each player, set `VERA_COOP_COUNTRIES`
to the zero-based country indices in seat order, humans first and then
friendly computers. For example, `VERA_COOP_COUNTRIES=6,8,7` selects
PsiCorps, Headquaters and ScorpionCell in MO 3.3.6. The list must contain
one permitted country per participant, excluding fixed houses. The same
setting applies to `coop`, `lan`, `udp` and `peer`. Use identical lists on
every peer. Without a list the checker cycles through the eligible countries
in catalog order.

For a C4-capable infantry unit, use `plant_c4` to issue the same
Sabotage command as a desktop demolition click. As with `capture`,
the target must be a visible object. A queued order can still fail
during execution. Check the building and mission state after arrival.

A positive frame count prints a JSON summary. An early result can end the
simulation before the requested count, which returns a nonzero exit code.
Inspect `outcome`, `defeated` and `frames` together. The trigger count
describes definitions. The extension flags identify enabled engine behavior.
Neither measures completeness of scripted events or DLL compatibility.
Use `play` instead of a frame count for the local line protocol above.

For a deterministic replay check, run the same co-op map in separate
processes with `lan:0:MODE` and `lan:1:MODE` and compare the `lockstep`
arrays. Each seat must exist. The replay uses the same initial network
timing as a live peer. These runs use an empty command stream and
the replay network boundary. They do not connect peers or test a transport.

Use `udp:MODE` with a frame count to exercise the LAN gameplay transport on
loopback. For example, run the following on a two-player installation.

```sh
"$check" "$retail" "$mod" 'udp:Co-Op Medium' MapsMO/Cooperative/coop_amonster.map 120
```

Each human seat gets its own simulation and UDP sockets on 127.0.0.1 within
the same process. This bypasses lobby discovery and uses the same local files.
The driver checks startup, frame hashes and ordered Stop dispatch on each
peer. With at least 40 requested frames, it issues Stop from each seat with
a live actor at frame 5. Read `issued` for the selected house and actor IDs.
Each `dispatched_per_seat` tuple adds the execution frame and success flag.
An empty list means the run could check synchronization only. Some maps
start without units or remove them before the order reaches the actor.

### Interactive UDP peers

For a co-op match with at least two human seats, start a separate process
per seat. Use the same build, game data, mode, countries and endpoint list
in each process. Give each seat its own IPv4 address and UDP port, in
zero-based seat order. For a local two-player test run the following in
two shells, setting `seat=0` in the first shell and `seat=1` in the second.

```sh
export VERA_PEERS=127.0.0.1:46130,127.0.0.1:46131
export VERA_TRACE_COMMANDS=1
printf '%s\n' '{"cmd":"tick","ticks":120}' '{"cmd":"quit"}' |
  "$check" "$retail" "$mod" "peer:$seat:Co-Op Hard" MapsMO/Cooperative/coop_amonster.map play
```

The driver binds the endpoint of its own seat. Use a trusted private
network with direct UDP reachability. This skips the lobby and offers no
NAT traversal or reconnection. The initial `ready` describes local loading.
The first tick exchanges startup agreements and can reject a mismatch.
Advance all participants together. An idle peer can stall a tick for up
to 60 seconds. Each participant sends its own orders during play and
receives the same synchronized records. A `queued` response acknowledges
submission only. Set `VERA_TRACE_COMMANDS` for receiver results on stderr.
Compare observations at the same tick using `state_hash`. Units, contacts
and mission messages may be specific to the local house.

An empty replay cannot reproduce orders that the network peers issue
automatically, such as a naval yard's initial rally point. To check the
actual stream, set `VERA_VERIFY_REPLAY=1` on a `peer:` process. After
the session finishes, the checker reloads the selected scenario with
the same launch settings and replays all committed ticks, checking
the state hash on every tick. It prints a `verified` JSON line with the
frame and command counts on stderr, or exits nonzero on a mismatch.
Wait for process exit after the last protocol response. Recording takes
memory proportional to the length of the match and its command stream.

Set `VERA_TRACE_FINAL_STATE=1` on the scenario checker for one `final`
JSON line on stderr at the end of a play session or frame-count run
(except `udp:`). It reports the tick, per-house superweapon launch
counters and state hash components. Compare the same tick across peers.
The interner is diagnostic only and is outside the state hash. A
replay has no live packets, so compare its components separately from
peer checks. The JSON Lines control protocol on stdout is unchanged.

For a frame-count run other than `udp:`, use these optional stderr reports
to check the data actually loaded for the selected map. Both leave stdout
and gameplay unchanged.

- `VERA_TRACE_ARMOR=WH1,WH2` reports an `armor` JSON record for every object
  type with its authored armor name and final bound index. One `versus`
  record gives the multiplier and fire, retaliation and acquisition rules
  for each used index against the named warheads. An unknown warhead fails
  the report. An index of zero can mean either the stock `none` armor or a
  name the current rules pass did not resolve.
- `VERA_TRACE_MISSION_TEXT=1` lists admitted CSF supplements and reports one
  `message` per parsed message or timer caption (11 or 103) on a trigger.
  The slot is zero-based. `chars` is the number of characters after trimming,
  zero for blank text and null for a missing label. This enumerates potential
  references, including disabled triggers. It does not prove they fired.

The solo campaign supports `mission:easy`, `mission:normal` and
`mission:hard`. Plain `mission` starts at normal difficulty. For these
standalone starts, the JSON field `campaign_rows` reports the actual human
and computer difficulty rows installed by the simulation. Each run starts
fresh, without carrying units or campaign progress from another scenario.

In local frame-count runs, `local_trigger_effects` counts the presentation
effects emitted by the simulation and `first_messages` maps each localized
message label to the first step that emitted it (steps start at one).
These effects help distinguish a loaded trigger from one that fired. The
counts exclude gameplay actions without a presentation effect.

The JSON field `ares_launches` groups nonzero Ares launch counts by house
and superweapon type at the end of the run. These counts include launches
from all sources. Compare them with an unchanged map when testing a
specific trigger in a separate copy.

For trigger traces in a local frame-count or local `play` run, build `scenario-check`
with `--features dev-overlays` and set `VERA_TRACE_TRIGGERS=1`. Each
`spring ` line on standard error carries one JSON record with the frame,
trigger ID, caller, object, cell and dispatched action results. A handled
action can have no effect, for example when a waypoint is absent. Check
the resulting simulation state too. The ordinary build omits this recorder.

The dev trigger trace includes the authored Triggers, Events and Actions rows
when available. The simulation still uses its parsed trigger records.

For a local fixed-length run (mission, battle or co-op), `VERA_TRACE_FLOW=225`
adds parsed trigger definitions and map team, script, task force and house
rows on stderr. It samples the initial, first and last states and every 225
iterations. Supply any positive interval. Each JSON line starts with its
record type. The house record includes the live AI plan, selected building,
credits, effective power and on-map structures with installed upgrades.
The teams record gives the team ID, type, script, cursor, formation and
suspension state and member count. The deploy record gives the tick, ID,
type, owner, cell X and Y, building type and self-deployment site refusal.
A refused footprint can change as units move. A sampled cursor does not
prove the order completed. Pair this with the trigger trace to examine
ownership transfers and the progress of the base after a handoff.
This option needs dev overlays and does not inspect live network sessions.

With dev overlays, `VERA_TRACE_ACTOR` names one or more comma-separated
object types. In local `play` mode both diagnostics run inside each tick
request and write to stderr, leaving the JSON Lines response stream
unchanged. Every 15 simulation frames the checker shows the watched
actor's position, health, attackers and live team script line.

For a `peer:` session, combine either trace with `VERA_VERIFY_REPLAY=1`.
The checker writes diagnostics during playback, after it has checked each
tick against the live state hash. Wait for the final `verified` line and
a successful exit before using the trace. The live transport never waits
on these diagnostics. A `lan:` frame-count run traces its empty command
stream directly. The `udp:` frame-count harness does not trace triggers.

`VERA_TRACE_SECTIONS` takes comma-separated section
names to inspect the authored map orders alongside that trace.
