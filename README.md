# Retinue: radio protocols, devices and Signalman

Retinue is the experimental Rust mesh layer of the Merely stack: 
Reticulum and LXMF implementations, a radio interface layer with adapters
for other mesh protocols, board firmware and an operator app. It is decidedly
experimental and hobbyist, but so's the rest of my stack :D

Building this taught me a bunch about how Reticulum works but I'm still learning.
Using RNS normally, or even w/ RustPython to run RNS in process also works. 
There are also other implementations available, like microReticulum, Reticulum-Go, 
Ratspeak's, etc.. I am mainly trying to make this one work well with a fork of
p2panda. A long term project, but that's what hobbies are for.

Each crate has its own README with more detail, and here's a generated overview.

## Crates

| Crate | What it is | crates.io |
| --- | --- | --- |
| `retinue` | Reticulum protocol: identity, announces, links, requests, Resources, routing. `no_std + alloc` core with a tokio shell. | published |
| `outrider` | LXMF: message codec, direct and opportunistic delivery, propagation client and server. | published |
| `postilion` | Shared radio-host library: a Station wraps one identity, one board, an announce cadence and a peer table. | published |
| `seneschal` | Board-management contract: signed control requests and replies, owner and configuration journal. | published |
| `tulle` | Radio interface layer: serial modem control, direct PHY, medium access. | published |
| `selvage` | LoRa PHY profiles shared by host and firmware. | published |
| `radio-face`, `radio-hand`, `radio-mirror` | On-device UI, board runtime, and the UI's browser (wasm) realization. | workspace only |
| `retinue-sim` | In-process multi-node route-trace harness. | workspace only |

Apps: `linkboy` (inspects, plans and flashes firmware packages), `signalman`
(runs a household radio from a serial port), and `signalman-desktop` (its
desktop face, rooted in its own workspace). Firmware for Heltec V4 and Heltec
T114 boards is in `firmware/`; `firmware/packages/` holds package templates and the
index, and a staging step builds the flashable packages (see its README).

## Use

```sh
cargo test -p retinue      # or any host crate by name

# Flashing tool
cargo run -p linkboy -- list
cargo run -p linkboy -- flash <device> <package>

# Radio host app (own workspace root)
cargo run --manifest-path apps/signalman/Cargo.toml --bin signalman -- <port> [name] [bw_khz] [phy|rnode]

# Firmware (workspace member, not a default member)
cargo build -p tulle-t114-phy --release --target thumbv7em-none-eabihf

# Desktop GUI (own workspace root)
cargo build --manifest-path apps/signalman-desktop/Cargo.toml
```

Run the [mixed-backend propagation test](testing/mixed-propagation/README.md) to compare TCP, raw Tulle and paired Tulle fetches in both directions.

Signalman's Comms path also supports Meshtastic channel text and MeshCore
private text through the existing resident radio runtime. The Messages face
keeps protocol-specific addresses and observed delivery facts; a host supplies
its commissioned public journal and authorized runtime. The standalone face
can reopen an existing journal with `SIGNALMAN_RADIO_JOURNAL`. See R3 in
`design_docs/archive_docs/2026-11-02/2026-10-13_murm_family_move_plan.md` for the software qualification
and the separate physical and headed acceptance gates. R4 adds stock
Meshtastic Stream API and MeshCore USB companion connections: select the
protocol in Messages, enter its serial port, realm and public journal path,
then Connect. The device supplies its public identity and owns radio keys and
execution. Queue acceptance and protocol acknowledgements remain distinct;
MeshCore contact prefixes must resolve to a unique full key. See the same
plan's R4 section for startup settings and the software-only qualification.

## Local checks

Enable the commit checks with `prek install --allow-missing-config`; run
`prek run --all-files` alongside the existing local gates. Check definitions
live in `.pre-commit-config.yaml`, with source-size exclusions and exceptions
in `line-ceiling.toml`. Shared house style and rollout: `mere/design_docs/mere_docs/implementation_strategy/2026-10-30_house_style_plan.md`.


## Portable survey scenes

`signalman::survey::scene::survey_scene` revalidates an admitted `Survey` and
exports a shared terrain/coverage recipe. GPX tracks become source guide paths,
with separate paths for separate segments; their endpoints are explicitly
labelled track samples. Radio identities from captures remain unplaced. No
observer/track association, RF time join, terrain inference or propagation
model is invented. The plane is marked unmeasured and has no coverage tiers.
The local equirectangular frame uses metres with north up and a 10 m margin;
its reference latitude and northwest corner are disclosed in the title.
Polar, antimeridian and over-budget extents are refused.

The exporter accepts a revalidated survey archive or bounded original files,
without opening a radio or obtaining credentials:

```sh
cargo run --manifest-path apps/signalman/Cargo.toml --features portable-scenes --bin signalman-survey-scene -- \
  survey.json terrain.scene.json
cargo run --manifest-path apps/signalman/Cargo.toml --features portable-scenes --bin signalman-survey-scene -- \
  --gpx track.gpx terrain.scene.json capture.json
```

The optional capture uses the existing survey-capture JSON schema. The direct
GPX form supplies no clock mappings; its join settings are unused. Both forms
refuse an existing output file. Graphshell's Portable scenes imports the result
with the shared renderer and inspection controls. These are application model
and file-export paths, not a new native survey panel or a radio qualification.

The portable-scene API is integrated in Mere's canonical `main` source.
The committed lockfile pins the shared scene cohort, so the commands above
need no temporary local source patches. Earlier local-cohort receipts remain
historical evidence; ordinary checks use `--locked` and `portable-scenes`.

## License

Mozilla Public License 2.0 ([LICENSE](LICENSE)) for the workspace, except
`crates/retinue`, `crates/outrider`, `crates/tulle` and `crates/radio-hand`.
Those are under the [Reticulum License](crates/retinue/LICENSE) (retinue and
outrider from 2026-10-05, tulle and radio-hand from 2026-10-09), so that the
reference implementations can be read and adapted into them. Releases through
retinue and outrider 0.2.0 and tulle 0.1.0 remain MPL-2.0.
Anything that links them carries the Reticulum License's notice and conditions
for those portions. That includes the apps and the firmware images, which are
therefore not GPLv3. See the
[decision record](design_docs/2026-10-05_reticulum_license_adoption.md).
Vendored third-party forks under `vendor/` (lora-phy, embedded-graphics,
embedded-graphics-core) keep their own MIT/Apache-2.0 terms.
[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) aggregates derivations;
per-crate NOTICE and PROVENANCE files record specifics.

We (me and a gaggle of robots with any training data settings off) 
acknowledge Mark Qvist and the Reticulum contributors for the protocol,
its documentation, and the reference implementations. See the
[notices](THIRD_PARTY_NOTICES.md#reticulum).


---

*This README was generated by AI and has/will be edited by the author upon
release.*
