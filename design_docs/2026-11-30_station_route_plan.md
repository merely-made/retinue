# Station route: a household station's readings and operations on a Graphshell route

**Status (2026-12-02):** in progress. Adopts P2, P3 and P5 of Distillery's
[station agent plan](https://github.com/merely-made/distillery/blob/main/design_docs/implementation_strategy/2026-11-29_station_agent_plan.md)
(`distillery:station-agent D15`). SR1 is built against a fixture (F2, F3);
nothing is signed, mounted in Signalman or served through Djinn yet.

**For:** Signalman's station serving one Graphshell route through Djinn's
door, so the desktop, the local model (Distillery's `athanor::route`) and an
outside agent (Turnstone's `graphshell-mcp`) all read the station's readings
and ask for its one operation in the same place, and nothing changes without
the owner's approval.

**Not here:** the decision turn and the model (Distillery); the MCP server
(Turnstone); Djinn's admission of apps and routes (Armillary); the station's
custody and lease (`station-custody`, already built). The station agent plan
holds the whole and the phases that are not Retinue's (P1, P4, P6–P9).

## Rulings carried

Answered under the station agent plan; quoted here in the words given.

- **`distillery:station-agent D5`:** the station's operations live on a
  Graphshell route: "A Graphshell route on the station".
- **`distillery:station-agent D7`:** the first readings are the radio's own:
  "Radio readings the boards already make" (noise floor, RSSI, channel load,
  airtime).
- **`distillery:station-agent D9`:** a model is offered only actions with an
  input form: "Only actions with a form". The cadence intent carries one.
- **`distillery:station-agent D12`:** "Station signs now, board later". The
  station signs each reading it records with its station key and names the
  attached board it came from.
- **`distillery:station-agent D13`:** "Station collection cadence". The
  approved intent changes how often the station samples and records a board;
  no board command.
- **`distillery:station-agent D14`:** "New Retinue crate". The endpoint is a
  crate testable alone against a fixture, mounted by Signalman's desktop
  beside its station actor.
- **`distillery:station-agent D15`:** "A Retinue plan". This document.

## Decisions

No `doctrine.md` exists in this repository, so these are cases without a
statement to file them under (DOC_POLICY §11).

- **D1. The owner approves inside the station (Mark, 2026-12-01):** "In-process
  only", over approve and refuse intents advertised only to Signalman's own
  app id.

  Links: summary Approving or refusing a pending request is a call inside the station process (Signalman's window, later the LXMF reply handler); it never crosses the route, so no admitted app can approve.

- **D2. Default cadence choices (Mark, 2026-12-01):** "1m, 5m, 15m, 1h", over
  10s to 5m and over seven choices from 10s to 1h.

  Links: summary The station's configuration starts the cadence form at one minute, five minutes, fifteen minutes and one hour.

- **D3. The station-scoped key signs readings (Mark, 2026-12-01):**
  "Station-scoped key", over a separate reading key under the same custody.

  Links: summary Readings are signed with the station key Djinn already releases to Signalman and verify against the station's public device id.

## The shape

- **One crate, `station-route`.** It holds the endpoint: a readings
  projection (one instance per board, each card the latest reading with its
  station signature), a boards projection (each board's cadence, with the
  advertised intent `station.cadence.set` and an `ActionFormV1` whose
  choices come from the station's configuration), and a waiting-requests
  projection. Its core depends on
  `chirograph` and `graphshell-endpoint` only; serving through Djinn is a
  `serve` feature that takes `graphshell-door`'s `projection-provider`, as
  Knot does (`knot-editor/src/bin/knot_endpoint.rs`).
- **Waiting is `Accepted` plus a pending request.** A route has no pending
  result; `Accepted` already means dispatch acceptance, never completion
  (`distillery:station-agent F18`). An admitted cadence request is recorded
  as pending with the app that asked, the intent, its values and the
  revision it was read at, and shown in the pending projection until the
  owner approves or refuses it.
- **Readings and requests are separate stores.** No intent the route
  advertises writes into the readings; readings enter only from the
  station's collector, signed as they are recorded.
- **The cadence is a station setting per board.** It governs how often the
  station polls a board's RNode stats and drains its observations. The
  board is not told.

## Phases

### SR1. The endpoint against a fixture
The `station-route` crate with its three projections, the cadence intent and
the pending store, driven by a fixture collector and an in-process carrier.
Built (F2); the last condition was met by a probe, not a committed test
(F3).
- Done when: a fixture reading appears in the readings projection; a
  cadence request with a value the form offers is accepted and appears as
  pending with its app, values and revision; a value outside the form, an
  unadvertised intent and a stale revision are refused or reported stale
  with nothing recorded; approving a pending request changes that board's
  collection cadence and refusing one changes nothing; a request against a
  superseded revision cannot be approved; no advertised intent reaches the
  readings store; and Distillery's `athanor::route::offered` offers exactly
  the cadence action from this endpoint's snapshot.
- Approval is an in-process call (D1); the form's choices start at 1m, 5m,
  15m and 1h from station configuration (D2).

### SR2. Station-signed readings
Each reading the station records is signed with the station's key and names
the board it came from (D12).
- Done when: a recorded reading verifies against the station's public
  device id; a reading altered after signing, or one claiming another board,
  fails verification and is not shown as signed; and the signature covers
  the board's boot id, sequence and uptime as well as the values, so a
  replayed reading is detectable.
- Signed with the station-scoped key Djinn releases to Signalman (D3).

### SR3. Mounted in Signalman and served through Djinn
Signalman's desktop mounts the endpoint beside its station actor, feeds it
the station's collected readings, and serves it through Djinn's
projection-provider route.
- Done when: with Djinn running on O-PC, a viewer admitted on the route (the
  Graphshell host, or `graphshell-mcp --read-only`) reads the readings
  projection; a request made through the route appears as pending in
  Signalman's window; the owner's approval there changes the collection
  cadence the station actor uses; and withdrawing the route at Djinn ends
  the viewer's reach.

### SR4. Readings from the boards (station agent P3)
The Heltec V4s and the T114 report the radio readings they already make:
noise floor, RSSI, channel load and airtime (D7).
- Done when: a receipt shows those readings from one board arriving at the
  station at the configured cadence, within the board's bounded state, and a
  second reading kind can be added without changing the readings projection
  or the route's intents.
- Needs: whether these readings reach the station over the air or only over
  USB (`distillery:station-agent F10`, F20); a weather sensor is a later
  reading kind on the same path.

### SR5. Approval over LXMF (station agent P5)
A pending request is summarized in one LXMF message to a handheld, and a
signed reply resolves it.
- Done when: the summary fits one message under a byte bound chosen under
  Open forks; a reply signed by the owner approves or refuses exactly the
  request and revision it names; a replayed reply, a reply to a superseded
  revision and a reply from another key are refused; and Signalman's window
  shows the same outcome.
- Needs: SR1 and SR3.

## Open forks

Each is Mark's to answer before the phase it gates.

- **Where the Athanor check lives (SR1, F3).** A development dependency on
  `mere-athanor`'s `route` feature here, a test in Distillery that takes
  this crate, or left to the end-to-end slice (station agent P9).
- **Readings on air (SR4).** LXMF's telemetry field or a plain Reticulum
  packet (`distillery:station-agent` Open forks).
- **The approval summary's byte bound (SR5).**

## Findings

- **F1 (2026-11-30).** Knot serves its route by implementing
  `graphshell-endpoint`'s `CompleteEndpoint`, `ResumableProjectionSource` and
  `ProjectionNoticeSource` and handing a factory to
  `graphshell_door::projection_provider::serve`, which offers the route on
  Djinn's `mere.projection-provider` route and opens one endpoint per
  admitted viewer
  (`graphshell/host/crates/graphshell/graphshell-door/src/projection_provider.rs:26`,
  `knot-editor/crates/knot-editor/src/bin/knot_endpoint.rs:427`).
- **F2 (2026-12-02).** SR1 is `crates/station-route`, a workspace member:
  `StationRoute` is the station's side (`add_board`, `record`, `cadence`,
  `pending`, `approve`, `refuse`) and `Viewer` is one admitted application's
  endpoint, made by `StationRoute::viewer(app)` so a request is recorded
  under the app it came from. Fourteen tests pass (`src/tests.rs`), one of
  them through `graphshell-endpoint`'s `LocalCarrier`; clippy with
  `-D warnings` and `house convergence` pass, and the crate is in the
  generated clippy hook. It takes `chirograph`, `graphshell-endpoint` and
  `sceno` from Graphshell's main and nothing from Djinn. Choices made in
  building it, open to Mark:
  - Readings carry their own revision; boards and waiting requests share a
    second. A new reading therefore never makes a cadence request stale, and
    a request waiting on a board does make a later one re-read.
  - Asking for the cadence a board already has is refused.
  - Approving a request drops the others waiting on that board and returns
    them; there is no separate superseded state, and a dropped request is
    simply no longer waiting.
  - At most eight requests wait at once (`StationConfig::max_pending`); the
    next is refused.
  - A viewer must have read the boards before it invokes, as Knot requires.
  - The station keeps only each board's latest reading, and refuses one no
    newer than it within the same boot. History is the collector's.
  - Nothing answered is kept: `approve` and `refuse` return what they did.
  - A reading's card is badged `unsigned` until SR2.
- **F3 (2026-12-02).** Distillery's `athanor::route::offered` offers exactly
  the cadence action, once per board, from the boards snapshot and nothing
  from the readings or the waiting requests; a scripted
  `athanor::route::turn` over `LocalCarrier` was accepted and left one
  request waiting under the viewer's app name with the cadence unchanged.
  This was a scratch crate joining the two by path, at Distillery `97c6b2a`,
  and is not a committed test: one in this crate would make Retinue take
  Distillery as a development dependency (Open forks).
- The station agent plan's F17–F20 record what this plan was cut from:
  Retinue serves no route yet, a route has no pending result, nothing signs
  a board's reading, and boards have no reporting cadence.

## Progress

- **2026-11-30:** plan cut from the station agent plan's P2, P3 and P5 on
  Mark's word (D15). No code changed.
- **2026-12-01:** D1–D3 answered; SR1 and SR2 are unblocked. No code
  changed.
- **2026-12-02:** SR1 built as `crates/station-route` (F2) and checked
  against Distillery's route adapter by a probe (F3).
