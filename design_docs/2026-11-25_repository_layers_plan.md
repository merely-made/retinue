# Repository layers: replication, peer, mesh

**Status, 2026-12-04: layers, names and history decided. The Murm cut landed
2026-11-25. Replication does not move: Stickleback stays in Eidetic (D5), and
stream, spaces and discovery stay in the fork (D7, D8).** This replaces the repository boundaries Murm, P2mere and Eidetic grew into with
three layers: Replication in `p2mere`, Peer in `murm`, Mesh in `retinue`.
It owns the target layout and the evidence behind it. The
[transport consolidation plan](2026-10-28_transport_consolidation_plan.md)
still owns the open work that moves family code onto Murm's endpoints.

**For:** Mark, 2026-11-25, asked which domains Murm could be split along:
"Here we are trying to redraw the lines to improve things. Not make the old
ones into canon." He also said redundancy "can be judged, not just a tag".
Repository names and current edges are the cost list, not the boundaries.

## Decisions

### repository_layers D1 — three repositories by layer

Question (2026-11-25): three layers (replication, peer, mesh), two (replication
inside peer), four (mesh split into Reticulum and devices), or redraw the code
inside the current repositories first? Answer: "Three layers (Recommended)".

| Layer | What it owns | Members | Rust lines |
| --- | --- | --- | --- |
| Replication | What a signed log is, how it is stored, processed, verified and reconciled. No carrier. | `p2mere-core`, `-store`, `-sync` (the protocol), `-stream`, `-encryption`, `-auth`, `-spaces`; `stickleback` from Eidetic | ~63k |
| Peer | Carriers, sessions, admission, release-log carriage, conversations | `mere-transport` (with `IrohTransport` as the iroh carrier); `murm-overlay` (address book, gossip, discovery manager, mDNS, moved from `p2mere-net`) over `p2mere-discovery`; `murm-sync` as the one session layer; (Amended 2026-12-08 by murm_under_p2mere A4, D12 and D14: this row named `p2mere-net` as the iroh carrier and gossip.) `murm-webrtc`, `murm-i2p`, `retained-repair`, `transport-conformance`; `murm-resolve`, `murm-holder`; `murm`, `mere-comms`, `murm-ocapn` | ~66k |
| Mesh | Reticulum, LXMF, radios, boards, device apps | `retinue`, `outrider`, `pipit`, `retinue-sim`, `truchman`, oracles, fuzz; `tulle`, `selvage`, `seneschal`, `radio-hand`, `radio-face`, `radio-mirror`, `postilion`, `station-custody`; firmware, vendor, `linkboy`, `signalman`, `signalman-desktop`, benches, `iroh-control` | ~200k, plus 36k vendored |

Edges between layers:

| From | To | Why |
| --- | --- | --- |
| Peer | Replication | Sessions run the log model. |
| Peer | Mesh | Optional: the Reticulum carrier, and `truchman` for I2P. |
| Mesh | Peer | Signalman's optional `comms` feature (`mere-comms`). |
| Replication | Eidetic, Dramatis | Stickleback uses `muniment`, and `insigne` and `personae`. |
| Ten other repositories | Replication | The data model. |

P2mere has no family dependency today; Stickleback brings the two above.
Eidetic then stops depending on P2mere, because Stickleback is its only crate
that does.

The umbrella `p2mere` crate and `p2mere-blobs` are not carried forward: no
family crate depends on them.

D5 (2026-12-04) reverses Stickleback's move: it stays in Eidetic, so the
Replication row loses `stickleback`, the "Replication → Eidetic, Dramatis"
edge goes, and Eidetic keeps depending on P2mere. D8 moves
`p2mere-discovery` from the Peer row to Replication.

Links: area repositories · draws on transport consolidation (boundary) · plans the replication, peer and mesh cuts · summary three repositories by layer; old repository names are not boundaries

### repository_layers D2 — names, and the fork stays its own repository

Question (2026-11-25): what are Replication and Mesh called, and should the
P2mere fork live in another family repository? Answer: "mesh is retinue.
p2mere is replication, or we should consider where that fork should live, if
there's another replication home (mere? graphshell? gemot?) etc. peer is
murm."

| Layer | Repository |
| --- | --- |
| Replication | `merely-made/p2mere` |
| Peer | `merely-made/murm` |
| Mesh | `merely-made/retinue` |

Mark left the other homes open. The agent read them the same day and found
none better. The reasons below are the agent's, drawn from the evidence
section.

- **Consumers do not see the home.** Every family manifest takes `p2mere-*`
  from crates.io by version, and none names `p2mere.git`. The home decides
  only where intakes and patches happen.
- **It is a live fork.** It is level with upstream's 2026-11-18 tip and takes
  intakes by plain merge. Inside another repository it becomes a subtree:
  merges need the subtree strategy, and GitHub's fork link goes.
- **Little of it is the family's.** Outside `net`, the fork differs from
  upstream by about 100 source lines. With `net` in Murm, what is left changes
  when upstream changes.
- **Mere, Graphshell and Gemot sit above Peer.** Each takes `murm-sync` from
  Murm, and Murm depends on Replication. A replication change would release
  from a repository that then needs Murm's update of it. All three are
  MPL-2.0 against the fork's MIT OR Apache-2.0, and Mere is 343 MB on GitHub
  against the fork's 6 MB.
- **Eidetic is the nearer candidate.** Its README names replication, it holds
  Stickleback, and the nine other consumers of `p2mere-core` already depend
  on it. It would still carry upstream's history as a subtree for nothing a
  consumer sees. It gives up Stickleback, and the word, instead.

Links: area repositories · refines D1 · summary Replication is p2mere, Peer is murm, Mesh is retinue; the fork stays its own repository

### repository_layers D3 — Retinue keeps the old history

Question (2026-11-25): which repository keeps Murm's inherited history:
`retinue`, `murm`, or neither? Answer: "Retinue keeps it".

The existing repository takes the name `retinue` back and keeps every commit.
`murm` is a new repository cut from `native/`.

Links: area repositories · refines D2 · summary the existing repository becomes retinue with its history; murm is cut fresh from native

### repository_layers D4 — cut Murm now, on git dependencies

Question (2026-11-25): Cargo fetches every git source in a graph, so while
Murm takes `retinue` and `truchman` from `retinue.git`, each Peer consumer
still clones Retinue's 1.94 GB. Cut now on git dependencies, publish Retinue
0.4.0 first, build the cut locally only, or hold? Answer: "Cut now on git
(Recommended)".

The question overstated the cost. Cargo resolves a workspace member's
optional dependencies, but a dependency's only when something asks for them.
Only consumers that can turn on the Reticulum or I2P carrier clone Retinue;
see "Left by the cut".

Links: area repositories · refines D3 · summary Murm is cut now and takes retinue and truchman from retinue.git; a published Retinue is what makes the Reticulum-carrier consumers light

### repository_layers D5 — Stickleback stays in Eidetic

Question (2026-12-04): where does Stickleback live? It is 12,902 lines of
MPL-2.0 in Eidetic, depending on `muniment` (Eidetic) and on `insigne` and
`personae` (Dramatis). D1 moves it into P2mere and the move has not happened.
Outside `net`, the fork differs from upstream by about 100 source lines, and
murm_under_p2mere D12 took `net` out of the fork because family code there
made intakes costly. Put as a reversal of D1. Answer: "Stays in Eidetic
(Recommended)".

P2mere stays upstream's text plus small patches, MIT OR Apache-2.0, with no
family dependency. Eidetic keeps depending on `p2mere-core`, `-store` and
`-encryption`. Gemot's, Isocosm's and Murm's manifests do not change. Moving
it as D1 ruled, and splitting the processor from the Muniment adapter, were
the options not taken.

This reverses three things in D1: `stickleback` in the Replication row, the
"Replication → Eidetic, Dramatis" edge, and "Eidetic then stops depending on
P2mere". The rest of D1 stands. The log domain stays split as the evidence
section found it: P2mere holds the model and the sync protocol, Stickleback in
Eidetic holds validated storage, causal processing and retention.

Links: area repositories · contradicts D1 · summary Stickleback stays in Eidetic; P2mere takes no family dependency

### repository_layers D6 — log signing through a derived-key handle in Stickleback

Question (2026-12-04): how does Dramatis take custody of log signing keys?
`p2panda_core::Signer` is `fn sign(&self, bytes) -> Signature`, synchronous
and infallible. `Header::build` takes `&impl Signer`, but only `SigningKey`
implements it. Five sites rebuild a key from a seed instead: Stickleback
`group_lane/operations.rs:119` and `edition/chain.rs:136`; Gemot
`commons/encrypted.rs:240`, `relay/store.rs:302`, `mien/store.rs:160`.
murm_under_p2mere D2 ruled out signing each address record through custody,
because Djinn can wait on a prompt. Answer: "Derived-key handle in Stickleback
(Recommended)".

A sealed per-protocol derived key implements `Signer` inside Stickleback,
which already depends on `insigne` and `personae`. `Signer` is unchanged:
no core patch and no prompt per operation. The five sites take
`&impl Signer`. Dramatis takes no P2mere dependency. The handle in Dramatis,
and a fallible `Signer` patched into `p2mere-core`, were the options not
taken. Not built.

Links: area repositories · draws on murm_under_p2mere D2 · governs the Replication and Dramatis seam · summary a derived-key handle in Stickleback implements p2mere-core's Signer; Signer is unchanged and Dramatis takes no P2mere dependency

### repository_layers D7 — stream and spaces are carried, not adopted

Question (2026-12-04): what happens to `p2mere-stream` (3,918 lines) and
`p2mere-spaces` (8,706 lines)? No family code runs either (see the corrected
evidence line). The stack's own equivalents are Stickleback's
`OperationProcessor`, `causal` and `fold_domain` for stream, and Gemot's
`MootGroup` plus Stickleback's group session (about 2,300 lines) for spaces.
Mark asked for a comparison first; it is under "Stream and spaces compared"
below. Carry unmodified and port the pieces worth having, adopt Spaces, or
delete both from the fork? Answer: "Carry both".

Both stay in the fork as upstream's text, so intakes remain plain merges.
Stickleback and Gemot remain the implementations. Stickleback's
`prune_proof.rs` test against upstream's `LogPrune` stays as a parity check.
Adopting Spaces, adopting both, and deleting both were the options not taken.

Links: area repositories · refines D1 · summary p2mere-stream and p2mere-spaces stay in the fork unmodified; Stickleback and Gemot remain the implementations

### repository_layers D8 — discovery is Replication and stays in the fork

Question (2026-12-04): which layer owns `p2mere-discovery`? D1 lists it under
Peer; the Murm plan's diagram lists it under Replication. It is 1,606 lines,
depends only on `core` and `store`, and differs from upstream only in its
manifest. Its protocol is three messages over any `Sink` and `Stream`,
generic over node id and transport info (`traits.rs`, `psi_hash.rs:26`). Its
one consumer, `murm-overlay`, depends on iroh. In the fork, or moved into
`murm-overlay`? Answer: "fork".

It stays a carrier-free protocol crate that follows upstream by merge, so a
Reticulum session can run it for murm_under_p2mere B3 without depending on an
iroh crate. D1's Peer row loses `p2mere-discovery`; the Murm plan's diagram
already agrees. Moving it into `murm-overlay` was the option not taken.

Links: area repositories · refines D1 · draws on murm_under_p2mere D6 · summary p2mere-discovery is a Replication crate and stays in the fork

## Evidence, 2026-11-25

Read from `origin/main` across `Code/repos`.

- **Who uses P2mere.** `core` and `store`: distillery, eidetic, esp, gemot,
  graphshell, isocosm, knot-editor, mere, murm, turnstone. `sync`: gemot,
  isocosm, murm. `encryption`: eidetic, gemot, murm. `net`: murm, graphshell,
  isocosm, knot-editor. `spaces` and `auth`: gemot. `stream`: eidetic.
  (Corrected 2026-12-04: Gemot's crates use `auth` only; `spaces` is named
  by its `probes/spaces-eval` alone, and `stream` by one `cfg(test)` module
  in Stickleback, `prune_proof.rs`.) The
  umbrella crate (16.3k lines) and `blobs`: none. Only `net` (15.8k lines) and
  the umbrella reach iroh.
- **Two session layers for one protocol.** `p2mere-net` drives log sync over
  iroh with its own gossip, discovery and address book. `murm-sync` wraps it
  (`JoinedSpace`) and also drives the same `TopicLogSync` over any admitted
  stream (`StreamSync`), catch-up only. Most P2mere patches to `net` exist so
  Murm can sit beside it: admitted external ALPN handlers, a store-agnostic
  address book, the shutdown drain, per-instance sync ids. Release-log D8
  ranks coherence across carriers other than iroh as stack-defining.
  (Resolved 2026-12-07 by murm_under_p2mere B4: `JoinedSpace` runs on
  `StreamSync` live mode on any carrier, the overlay's sync manager and its
  `LogSync` patches are deleted, and the kept `net` modules are
  `murm-overlay`.)
- **The log domain is split four ways.** P2mere holds the model and the sync
  protocol. Stickleback holds validated storage, causal processing and
  `verify_edition_chain`, and is the only Eidetic crate that depends on
  P2mere. Gemot's `site-model` verifies site logs (`verify_site_log`). Murm
  holds resolve and holder.
- **Coupling.** In the month to 2026-11-25:
  - 2 of the 72 commits touching `native/` also touched anything else.
  - 9 of the 54 commits touching `retinue` or `outrider` also touched radio
    or app crates.
  - Murm took P2mere from 0.8 to 0.12.1 in three weeks.
  - Of P2mere's 67 commits since 2026-11-03, the umbrella crate took 31,
    `spaces` 17, `net` 15, `store` 12, and `sync` and `encryption` 9 each.
- **Where the fork's own code is.** Against upstream's 2026-11-18 tip the
  fork changes 51 files, +2036 −413. `net` is 25 of them, +1527 −176. Source
  changes elsewhere: +79 −16 in `encryption`, +14 −8 in `core`, +5 −2 in the
  umbrella. `store`, `sync`, `stream`, `auth`, `spaces`, `discovery` and
  `blobs` differ only in manifests: package names, feature gates and
  dependency versions.
- **Where upstream works.** Of upstream's 93 commits since the 2026-10-07
  merge-base, the umbrella took 53, `spaces` 24, `store` 13, `net` and
  `stream` 8 each, `sync`, `encryption` and `auth` 5 each, `discovery` 3, and
  `core` and `blobs` 2 each. The family has put 22 commits into `net` since
  July.
- **How consumers reach it.** `p2mere-*` comes from crates.io by version in
  every family manifest. Stickleback comes from `eidetic.git` in Gemot,
  Isocosm and Murm; Isocosm keys it `murm-replication`. Stickleback itself
  uses `p2mere-core`, `-store` and `-encryption`, `muniment` from Eidetic, and
  `insigne` and `personae` from Dramatis.
- **Clone weight is inherited history.** Murm's tree is about 20 MB; GitHub
  reports 1.94 GB. `main` holds 66,072 commits from 50 roots. 54,283 of them
  are dated 2012 to 2025: Servo's history and other upstreams', which came in
  with code promoted from Mere and Genet. 3,260 commits touch today's
  `crates`, `native`, `apps`, `firmware` or `vendor`, and 114 touch `native`.
  The Servo roots are also in Genet's history, and most of the other roots in
  Mere's.
- **Licences.** The Reticulum License covers `retinue`, `outrider`, `tulle`
  and `radio-hand`, all in Mesh. P2mere's crates keep upstream's MIT OR
  Apache-2.0. Murm's native crates are MPL-2.0.
- **Not redundant.** The Reticulum carrier is an adapter over Retinue's
  `Endpoint`. `truchman` is one SAM client under two I2P carriers. Retinue's
  `Node` and `Endpoint` routing became one core on 2026-11-19
  ([shared transport core](2026-11-18_shared_transport_core_plan.md)).

## Stream and spaces compared, 2026-12-04

Read from `Code/crates/p2mere` at 0.12.1, Eidetic and Gemot `main`, and
Gemot's `probes/spaces-eval` (R25). Nothing was run for this comparison.

| | `p2mere-stream` | Stickleback |
| --- | --- | --- |
| Shape | `Processor<T>` layers stacked by `PipelineBuilder`, single-threaded, not `Send` | One `OperationProcessor`, `Send + Sync` |
| Gate before insert | None; ingest checks signature, duplicate and log continuity | `OperationPolicy::admit` picks topic, log and history action |
| Write | Topic association and operation as separate calls inside begin and commit (`ingest/operation.rs`) | One backend batch, with prune and payload erasure (`store/commit.rs`) |
| Out of order | In-memory ring buffer (`ingest/ooo.rs`), and a store-backed `Orderer` with ready and pending lists | `ProcessError::MissingPredecessor` returned to the caller; parking is per lane (`group_lane`, Gemot's `commons/parking.rs`) |

`MunimentStore`'s `Transaction` is a documented no-op (`store.rs:412`), so
stream's ingest over it would be two batches. Stickleback's own path is
atomic.

The R25 probe runs seven criteria on Spaces and on the family's code.
Rotation after removal, cold reopen, running without SQLite and late-member
reads match. Three differ:

| Criterion | Spaces | Family |
| --- | --- | --- |
| Concurrent add and remove | Converges | Converges, but `MootGroup`'s `epoch` counts local changes, so replicas hold the same members under different epoch numbers |
| Nested devices | A person is a group of devices; the space holds the group | `MootGroup` is one flat group of Personae roots; devices are resolved in Stickleback's session |
| Offline revoked peer | Ejected, and a message they wrote before learning of it is dropped | Catches up and installs no new epoch |

Spaces' `Credentials` hold the signing key and identity secret by value, its
member id is the verifying key, and its docs say neither key can be rotated
without losing every space (`credentials.rs`). That conflicts with D6.

Five pieces of the two crates are worth having in the stack. None is built,
and none is ruled as work:

- `OrdererStore` implemented on Muniment, as one durable pending park in
  Stickleback in place of the per-lane ones.
- A `Processor` adapter over `OperationProcessor`, so Stickleback can sit as
  a layer in an upstream pipeline.
- Nested device groups in Gemot, on the `GroupCrdt` it already wraps.
- An epoch id that is the same on every replica.
- A filter for late messages from removed authors.

## The Murm cut, 2026-11-25

- **Repositories.** This repository is `merely-made/retinue` again and keeps
  every commit, so old Murm commit ids resolve under that name.
  `merely-made/murm` is new: `native/` at its root with
  `crates/retained-repair` and `testing/transport-conformance`, 234 commits
  and about 7 MB (Murm `3705ef3`). The 114 commits that touched `native/` already carried the
  Mere ancestry (`source-import.json`).
- **Murm's side.** It takes `retinue` and `truchman` from `retinue.git`. Its
  line-ceiling exceptions, dependency bans, licence policy and hooks came
  with it.
- **Retinue's side** (`78cb1911ee3`). `native/`, `retained-repair` and
  `transport-conformance` are gone. Signalman's optional `comms` feature
  takes `mere-comms` from `murm.git`. The root workspace and
  `apps/signalman-desktop` patch `retinue.git` back to the local crates, so
  a build holds one `retinue`.
- **Consumers.** Eleven repositories name `murm.git`; seven name only Peer
  crates and changed nothing. Four named Mesh crates there and now take them
  from `retinue.git`: Graphshell (`retinue`, `999fbb91`), Turnstone
  (`retinue`, `c97fc850`), Gemot's `site-host` (`retinue`, `fc56925`) and
  merelyllc.com (`radio-mirror`, `dbf4cfb`). Their patch lines that sent Mesh
  crates to `murm.git` are removed. Patch lines that send Peer crates from
  `retinue.git` to `murm.git` stay, and are correct now. Mere's example
  config and transport catalog name `../retinue/crates/...` (`8b213189f`).
- **The site.** merelyllc.com's registry keyed id `retinue` to
  `merely-made/murm`, so the rename made the Pages metadata refresh fail with
  a duplicate id. `3356f42` reverses the site's October change to Murm URLs:
  the registry entry, device and firmware locators, radio pages and smoke
  script say Retinue again. Its 112 tests pass.
- **Checked.** Murm's workspace and Signalman with `comms` compile. Signalman
  desktop, Graphshell's host, Turnstone, Gemot's `site-host` and
  merelyllc.com's `radio-mirror` resolve with one `retinue`. The other eight
  consumers resolve from scratch at their `origin/main`. Nothing was
  test-run: the cut moves files and three manifest lines.

Left by the cut:

- **Some consumers still clone Retinue.** A consumer's graph holds `retinue`
  or `truchman` only if its workspace can turn on `transport/reticulum` or
  `transport/i2p`, or takes `murm` or `murm-i2p`. Resolved from scratch on
  2026-11-25, Gemot, Graphshell, Knot-editor and Turnstone hold `retinue` and
  clone the 1.94 GB; merelyllc.com's `radio-mirror` takes Mesh crates
  directly. Cleromancy, Distillery, Esp, Inker, Isocosm and Mere do not, and
  now fetch a 7 MB repository. From crates.io none would clone it. `truchman`
  0.1.1 there is current. `retinue` 0.3.0 there is from 2026-10-06, 250
  commits back, before the shared transport core and the RNS 1.6.1 stamp
  policy that `mere-transport` uses.
- **Local locks.** No consumer tracks a live `Cargo.lock`. A checkout whose
  local lock names Murm revisions from before the cut keeps building them
  while Cargo's cache holds them. Once that cache is gone they cannot be
  fetched from Murm, because they exist only in Retinue, and the checkout
  needs `cargo update` for the Peer packages.
- **Plans.** The plans that govern Peer code are still in this repository's
  `design_docs`: transport consolidation, secure sessions, this plan. Murm's
  README links to them. The index here still calls the whole programme Murm.
- **The site's registry.** It has no entry for Murm, so its graph still
  draws Mere to Retinue where the direct edge is now Mere to Murm. Five
  evidence lines in `content/specs.toml` say `murm/native/crates/...`.
- **Stale links.** `design_docs/archive_docs` still says `merely-made/murm`; so
  do other repositories' links to `merely-made/murm/blob/<commit>`, which now
  need `retinue`. `firmware/packages` was corrected on 2026-12-23.
- **Other machines.** A clone made as `murm` before the cut holds Retinue's
  history. Its remote needs the `retinue` URL, and Murm needs a fresh clone.

## Open

- **Dropped crates and intakes.** Upstream puts most of its work into the
  umbrella crate. Deleting the umbrella, `blobs`, `net` and `discovery` from
  the fork makes every intake that touches them a delete conflict. Left as
  upstream ships them, outside the workspace and unpublished, they keep
  intakes plain merges, and the fork's `net` can return to upstream's text.
- **`net` stops following upstream.** Once it is Murm's, upstream's changes
  to it arrive by hand or not at all.
- **One session layer.** `StreamSync` has no live mode, and `JoinedSpace`
  still runs `p2mere-net`'s iroh-bound log sync. One layer with iroh as one
  carrier would retire the `net` patches above. (Landed 2026-12-07,
  murm_under_p2mere B2 and B4.)
- **Order.** `p2mere-net` can leave P2mere only once Graphshell, Isocosm and
  Knot-editor stop naming it directly (consolidation T2–T5). Stickleback
  does not move (D5). (Overtaken 2026-12-02 by murm_under_p2mere D12: the
  kept modules moved into Murm before those consumers moved, and the fork
  dropped its `net` crate.)
- **Not yet judged.** Whether Gemot's `verify_site_log` duplicates
  Stickleback's editions. Whether Signalman's own message layer (about 1k
  lines, plus a 246-line adapter) duplicates `mere-comms`.
- **History, then Retinue 0.4.0.** D3 leaves the 1.94 GB with Retinue. Mark,
  2026-11-25: "we should publish 0.4.0 once we've addressed the big size of
  2gb by archiving/cleaning. but that's for later." So the order is: archive
  or clean the inherited history, then publish `retinue` 0.4.0, then Murm and
  the consumers can take it from crates.io. A cut that follows Mesh's paths
  sheds the history; Genet and Mere hold most of it already.

Deleted on GitHub 2026-11-25, at Mark's instruction, once each was confirmed
rehomed with its history: `merely-made/mora` (in Knot-editor), `turquet` (in
Cleromancy), `pipit` (here) and `wavicle` (in Woodshed). Full bundles are in
`Code/output/retired-repos-20261125`. The site's registry and relations
dropped them in merelyllc.com `e4aa7f1` and `187aafe`; Wavicle's seven spec
claims moved under Woodshed, and the 42 filed under Mora, Turquet and Pipit
moved under Knot-editor, Cleromancy and Retinue (`614defb`). The four crates
were republished from their new homes on 2026-11-26 so crates.io links
there: wavicle 0.2.0, mora 0.2.0, pipit 0.2.1 and turquet 0.17.0.

Cleared 2026-11-25: the `repos/retinue` symlink (Mere `268c7a1f4`), the local
Pipit clone, `merely-made/pipit` (archived), the Murm and Retinue Cargo git
caches, and Eidetic's unused `mere-transport` workspace dependency (Eidetic
`16430c3`). Murm's licence policy now allows Zlib (Murm `9780caa`, Mark's
choice), which settles `slotmap` from iroh's `n0-watcher`.
