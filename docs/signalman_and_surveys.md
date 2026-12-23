# Signalman Comms, Companion Radios, and Survey Scenes

## Signalman Messages and station custody

Signalman's desktop Messages view routes its versioned text-over-LXMF profile
through Murm's shared `mere-comms` adapter (`comms` feature) and a durable
application journal.

- **Station custody (`SIGNALMAN_STATION_PORT`):** pairs with Dramatis/Djinn via
  [`crates/station-custody`](../crates/station-custody/README.md) so the
  attended station actor dispatches queued intents and persists authenticated
  receive events. Saved public identities allow offline drafts, while live
  transmission requires an active station grant.
- **Meshtastic and MeshCore:** reached through resident radio runtimes or stock
  USB companion radios (`Meshtastic Stream API` and `MeshCore USB`) where the
  physical radio holds its own keys and executes transmission. In Messages,
  select the protocol, serial port, realm, and public journal path (reopenable
  standalone via `SIGNALMAN_RADIO_JOURNAL`), then click **Connect**. Queue
  acceptance and protocol acknowledgements are tracked separately, and MeshCore
  contact prefixes must resolve to a unique full key.

## Portable survey scenes (`signalman-survey-scene`)

`signalman::survey::scene::survey_scene` revalidates an admitted `Survey` (or
bounded raw GPX + optional survey-capture JSON files) and exports a shared
terrain/coverage scene recipe for Graphshell's Portable scenes viewer without
opening a radio or requesting credentials:

```sh
cargo run --manifest-path apps/signalman/Cargo.toml --features portable-scenes --bin signalman-survey-scene -- \
  survey.json terrain.scene.json

cargo run --manifest-path apps/signalman/Cargo.toml --features portable-scenes --bin signalman-survey-scene -- \
  --gpx track.gpx terrain.scene.json capture.json
```

GPX segments export as separate labelled guide paths in a local equirectangular
metre frame (north up, 10 m margin, reference latitude and northwest corner
disclosed in the title; polar, antimeridian, and over-budget extents are
refused, as are existing output paths). Captured radio identities remain
unplaced, and the ground plane is marked unmeasured without coverage tiers or
invented RF propagation models.
