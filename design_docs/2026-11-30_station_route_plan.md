# Station route: a household station's readings and operations on a Graphshell route

**Status (2026-12-03):** in progress. Adopts P2, P3 and P5 of Distillery's
[station agent plan](https://github.com/merely-made/distillery/blob/main/design_docs/implementation_strategy/2026-11-29_station_agent_plan.md)
(`distillery:station-agent D15`). SR1 is built against a fixture (F2, F3)
and SR2 signs what the station records (F5). SR3 is built and tested in
process (F6, F7, D7-D10): the route is mounted in Signalman's desktop and
offered at Djinn. Signalman states custody and the route in one declaration
(D11, F8). It has not yet been served by a live Djinn, and no key has been
released by one; that check needs the owner's yes to Signalman and one
provider permission (F8).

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

D4 and D5 answer two questions put on 2026-12-02 when SR2 was started and
`station-custody` was read for it (F4). D3 was asked as though one key
existed.

- **D4. Readings get a key of their own (Mark, 2026-12-02):** shown F4: "A
  readings key of its own", over the control signer and over the Reticulum
  identity.

  Links: amends station-route D3 · summary Each station has a readings key, a Personae child under its own wallet namespace attested by the owner's wallet like the control signer; it signs readings and nothing else.

- **D5. A reading carries a detached signature (Mark, 2026-12-02):**
  "Detached signature per reading", over entries in a signed log.

  Links: summary A signed reading is an Ed25519 signature over a labelled, deterministic CBOR record of the station, board, boot, sequence, uptime and values; history stays the collector's until P7 decides it.

- **D6. The readings key is released apart (Mark, 2026-12-02):** shown that
  Djinn refuses a whole release when one salt in it is not granted (F5):
  "Separate release", over keeping the key in the station's one release and
  over serving unsigned readings when the grant is missing.

  Links: refines station-route D4 · summary The readings key has its own release call and is no part of the station credential; a station opens without it, and without it the route is not served and says why.

D7 to D10 answer four questions put on 2026-12-02 after Signalman's desktop
and Djinn's provider route were read for SR3 (F6).

- **D7. SR3 feeds the station's own counters (Mark, 2026-12-02):** shown
  that the station actor collects no radio readings yet (F6): "Station
  counters now", over serving no readings until SR4 and over pulling the
  board's radio readings into SR3.

  Links: amends distillery:station-agent D7 · summary At each cadence tick the station records a signed reading for its attached board from the management snapshot it already holds; the radio's own readings arrive at SR4 as a second reading kind.

- **D8. Waiting requests sit in Network (Mark, 2026-12-02):** "In Network,
  by the station", over a section of their own and over a strip shown in
  every section.

  Links: summary Signalman's Network section shows the route's status and its waiting requests under the station's status, each with approve and refuse.

- **D9. The route is offered unless switched off (Mark, 2026-12-02):** "On,
  with an off switch", over offering it only when asked and over no switch.

  Links: summary A station that opens offers its route to Djinn unless `SIGNALMAN_STATION_ROUTE=off`; a refusal is shown and the station runs on.

- **D10. Approved cadences are saved (Mark, 2026-12-02):** "Saved in the
  station's data root", over keeping them in memory. Waiting requests are
  dropped at restart.

  Links: summary Approved cadences are written as JSON in the station's data root and read back when the station opens.

- **D11. One declaration on every hello (Mark, 2026-12-03):** shown that
  Djinn asks the owner once, about the first declaration it sees, and that
  Signalman's custody hello named less than its provider hello (F8): "Fix
  in Signalman", over adding the provider route to the grant by hand on
  each machine.

  Links: summary Every connection Signalman opens to Djinn states the same declaration, custody and the offered route together, so the owner's one yes covers both.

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
Each reading the station records is signed with the station's readings key
(D4) and names the board it came from (`distillery:station-agent D12`).
- Done when: a recorded reading verifies against the station's readings
  key, and that key is shown to be this station's by the wallet's
  attestation; a reading altered after signing, or one claiming another
  board, fails verification and is not shown as signed; and the signature
  covers the board's boot id, sequence and uptime as well as the values, so
  a replayed reading is detectable.
- A detached signature over a deterministic CBOR record (D5).

### SR3. Mounted in Signalman and served through Djinn
Signalman's desktop mounts the endpoint beside its station actor, feeds it
a reading of the station's own counters at each board's cadence (D7), and
serves it through Djinn's projection-provider route unless switched off
(D9). Waiting requests and the route's status show in the Network section
(D8); approved cadences are saved (D10).
- Done when: with Djinn running on O-PC, a viewer admitted on the route (the
  Graphshell host, or `graphshell-mcp --read-only`) reads the readings
  projection; a request made through the route appears as pending in
  Signalman's window; the owner's approval there changes the collection
  cadence the station actor uses; and withdrawing the route at Djinn ends
  the viewer's reach.
- The readings key is asked for apart from the station's keys (D6). Done
  when: with the owner's grant not covering the readings namespace, the
  station opens as before and Signalman says the route is not served and
  why; with it covered, the readings served are signed.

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
- **F4 (2026-12-02).** What Signalman holds for a station is a
  `SitedStationCredential` (`crates/station-custody/src/lib.rs:229`) with two
  keys, neither offered for signing arbitrary bytes: the Reticulum identity
  the station announces, and the control signer, a Personae child with the
  wallet's attestation that signs grant and revoke frames for unattended
  heads (`src/control.rs:44`). Djinn releases wallet keys to Signalman only
  under namespaces its declaration names (`src/authority.rs`,
  `STATION_NAMESPACES`), which already hold one per purpose (station control,
  station storage); the salts of those two are defined in Personae. Djinn's
  own extra floor covers only the Tucket and Sennet namespaces
  (`dramatis/crates/dramatis-resident/src/custody.rs`, `station_floor`), so a
  new namespace needs no change there, only the owner's grant covering it.
  The compact-feed plan's CF1 ruled that a feed "does not reuse Reticulum,
  Personae or device identities" as feed identities. D3's "public device id"
  is a UUID, not a key.
- **F8 (2026-12-03).** What the owner grants, corrected, and D11 as built.
  - F6 and F7 name three entries for the owner to add. Djinn's current
    resident reads differently
    (`graphshell/host/ports/mere-resident/src/applications.rs`, capability
    door D25): there are no default grants. The first time an application
    with no grant connects, Djinn refuses that connection, asks the owner,
    and writes a yes covering exactly what the hello declared, pinned on
    Windows to the executable. It asks only for an application with no
    grant at all (`door/app_broker.rs`, on `NotAllowed`); a granted
    application that declares one more route is refused as not granted and
    the owner is not asked.
  - On O-PC on 2026-12-03 the owner's settings grant Isocosm and Cleromancy
    and hold no Signalman grant and no `projection_providers` entry.
  - So the readings namespace needs no hand edit: the custody declaration
    has named it since SR2 and the first yes covers it. The provider route
    did need one as SR3 was built, because custody connected first with a
    declaration naming only `custody`.
  - As built for D11: `DjinnStationAuthority` holds the declaration it
    states (`declaring`, `declared`; its own by default), and the desktop
    makes one from custody's plus the route's offer
    (`src/station/route.rs`, `authority`) for the custody calls and the
    provider connection alike. It is stated whether or not the route is
    offered this run, so switching the route on later needs no new grant.
  - Still the owner's to add by hand: a `projection_providers` entry for
    `signalman` on `signalman-station` naming its viewers, loaded when
    Djinn restarts.
  - A machine that granted Signalman before D11 keeps a grant without the
    provider route, and Djinn will not ask again; the owner adds the route
    to that grant or removes the grant to be asked afresh. None is known.
- **F7 (2026-12-02).** SR3 as built, and what is not yet shown.
  - `station-route` gains two features. `serve` offers the route at Djinn
    and answers one viewer per admitted application (`src/serve.rs`); it
    adds the provider route and the offer to the host's own declaration. A
    viewer Djinn names no application for is recorded by its subject.
    `fixture` adds `Viewer::ask`, an application's cadence request in one
    call, for a host's tests.
  - Signalman's desktop mounts it in `src/station/route.rs`. When a station
    opens, the actor asks Djinn for the readings key in its own call (D6),
    sets the route up signing with it, tells the window, and offers it on a
    task of the actor's runtime. A refusal at any step is a status the
    window shows; the station runs on.
  - The actor records one reading per cadence from the snapshot it already
    polls: interfaces attached, routes known, links open, announces heard
    and the outbound queue (D7). `boot` is the time the station opened.
  - The window's Network section shows the route's status, the board's
    cadence, its last reading and each waiting request with approve and
    refuse (`src/views/route.rs`, D8). Approval is a call on the mounted
    station from the window, and saves the cadence to
    `station-cadences.json` in the data root (D10).
  - Choices made in building, each open to change:
    - The route is named `signalman-station`, with at most 4 viewers.
    - The attached board is named by its serial port. SR4 gives boards
      identities of their own.
    - A board starts at 5 minutes. A saved cadence the station no longer
      offers is ignored; a cadence file that cannot be read keeps the route
      from mounting and is left as it is.
    - The offer is made once, when the station opens. If Djinn refuses it
      or later withdraws it, Signalman is restarted to offer again.
    - The window learns of a new request at the actor's next 2 s poll.
  - Gates: `station-route` 23 tests with both features and clippy with
    warnings denied; in the desktop, 4 unit tests of the feed and the saved
    cadences, and 3 window tests in which a request made through a viewer
    waits, is refused or approved by clicking, and the approved cadence
    survives a reopen; the Network and accessibility face tests still pass.
  - Not shown: a viewer admitted by a live Djinn reading the route, a
    signed reading served, the missing-grant case against a real refusal,
    and withdrawal at Djinn. These need three entries in the owner's Djinn
    settings: Signalman's grant gaining the route `mere.projection-provider`
    and the wallet salt prefix `mere/signalman/station-readings/v1/`, and a
    `projection_providers` entry for `signalman` on `signalman-station`
    naming its viewers.
  - Found beside it: building the desktop resolved a month of family
    changes, and `tests/management_shell.rs`'s keyboard test now fails
    because the shared window chrome gained caption controls ahead of the
    section tabs (`graphshell` `caption_controls.rs`, 2026-11-29). Not
    SR3's, and left as found.
- **F6 (2026-12-02).** What SR3 stands on.
  - Serving is Knot's pattern (F1): a second connection to Djinn, opened on
    `mere.projection-provider` with a declaration that names that route and
    offers this one, handed to `projection_provider::serve` with a factory
    that makes one viewer per admitted app. Signalman's declaration today
    names the custody route only (`crates/station-custody/src/authority.rs`).
  - Three things are the owner's to grant at Djinn: the route
    `mere.projection-provider` and the readings namespace in Signalman's
    grant, and a provider permission naming Signalman, this route, its
    viewers and a session limit
    (`graphshell/host/ports/mere-resident/src/door/projection_offers.rs`,
    `ProviderPermission`).
  - Djinn checks each item against the declaration and against the grant,
    separately (`armillary/crates/ostiary/src/declaration/authority.rs`).
    Declaring more does not disturb a grant, which closes what F5 left open.
  - The station actor (`apps/signalman-desktop/src/station.rs`) polls a
    management snapshot every 2 s: the station's identity, interfaces,
    routes, links, announces heard and routing and queue counters
    (`crates/postilion/src/management.rs`). It collects no noise floor,
    channel load or airtime; RSSI and SNR exist per received frame inside
    `radio-hand`'s RNode host and go no further. That is SR4's ground, and
    why D7 was asked.
  - The window has Network, Messages and Radio sections; the station's
    status and snapshot are in Network (`src/views/network.rs`).
- **F5 (2026-12-02).** SR2 as built.
  - `crates/station-route/src/seal.rs`: a `SignedReading` is the record, the
    key, the signature and the key's attestation. The record is canonical
    CBOR (`station.reading/v1`: station name, board, boot, sequence, uptime,
    values), decoded strictly with unknown fields refused; the signature is
    Ed25519 over `READING_CONTEXT` followed by the record, checked with
    `verify_strict`. The crate knows no custody: it signs through a
    `ReadingSigner` it is handed (`StationRoute::signed`), and
    `StationRoute::new` still makes an unsigning station for fixtures.
  - `crates/station-custody/src/readings.rs`: the key is a Personae child
    under `mere/signalman/station-readings/v1/` followed by the device id.
    The salt is defined there, not in Personae, which holds the control and
    storage salts. `verify_reading_key` checks an attestation against a
    key, the owner's wallet key and a device id, holding no secret.
    `station-custody` takes `station-route` only for its tests, so the host
    writes the few lines that make a `SitedStationReadingSigner` a
    `ReadingSigner` at SR3.
  - Djinn admits a release salt by salt and refuses the call if one is not
    declared and granted (`dramatis/crates/castellan-client/src/custody.rs:444`).
    The first build put the readings salt in `station_salts`, which would
    have kept an existing station from opening until the owner's grant
    reached the new namespace. D6 took it out: `station_salts` is as it was,
    the namespace is in the declaration, and
    `DjinnStationAuthority::release_readings` asks for the one salt.
    Signalman desktop's code is untouched.
  - Choices made in building, each open to change:
    - A measure that is not a finite number is refused when recorded
      (`RecordError::NotFinite`), since it has no one encoding to sign.
    - The projection checks each seal against the station's name and the
      reading it holds before it badges a card `signed`; one that fails is
      badged `signature does not verify` and offers no signed copy.
    - The signed reading travels as the card's media resource, and the card
      shows the signing key in hex. A viewer fetches the resource and checks
      it; the card's own text is not what is signed.
  - Not shown yet: a release by a live Djinn, and whether adding a namespace
    to the declaration alone makes the owner grant again. Both are SR3's.
  - Gates: `station-route` 19 tests, `station-custody` 22 unit tests with
    its other suites, clippy with warnings denied on `station-route`, no
    lint on the new `station-custody` lines, `house convergence` for both
    manifests and `house line-ceiling`.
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
- **2026-12-02:** D4–D6 answered; SR2 built in `station-route` and
  `station-custody` (F4, F5). SR3 is next and is where a live Djinn first
  releases the readings key.
- **2026-12-02:** SR3 assessed (F6) and D7-D10 answered. No code changed.
- **2026-12-02:** SR3 built and tested in process (F7). The live check
  against Djinn on O-PC is outstanding and waits on the owner's grants.
- **2026-12-03:** SR3 landed on main. D11 answered and built (F8), which
  corrects what F6 and F7 say the owner grants.
