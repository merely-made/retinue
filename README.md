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
| `truchman` | Sans-I/O I2P SAMv3 client with a tokio shell for destinations, naming and stream sessions. | published |
| `pipit` | Zero-dependency `no_std` speech codec (1.6/2.5 kbps LPC vocoder + framed IMA ADPCM). | published |
| `radio-face`, `radio-hand`, `radio-mirror` | On-device UI, board runtime, and the UI's browser (wasm) realization. | workspace only |
| `station-custody`, `station-route` | Standalone workspaces: Djinn station commissioning adapter and Graphshell route endpoint for station readings. | standalone |
| `retinue-sim` | In-process multi-node route-trace harness. | workspace only |

- **Apps:** `linkboy` (inspects, plans, and flashes firmware packages),
  `signalman` (`apps/signalman`, serial household radio host in its own
  workspace root), and `signalman-desktop` (`apps/signalman-desktop`, Cambium
  desktop UI in its own workspace root).
- **Firmware:** Heltec V4 (`tulle-heltec-v4-phy`) and Heltec T114
  (`tulle-t114-phy`) in `firmware/`, with package templates and staging under
  `firmware/packages/`.
- **Siblings:** native peer carriers, overlays, and sync sessions live in
  [Murm](https://github.com/merely-made/murm); HTTP/WebSocket and WebRTC wire
  crates live in [Genet](https://github.com/merely-made/genet). Active gates
  and plans are indexed in [`design_docs/DOC_README.md`](design_docs/DOC_README.md).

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

Enable commit hooks with `prek install` and run `prek run --all-files`;
`Cargo.lock` is untracked (`house resolved show <commit>`). See
[Signalman Comms, companion radios, and survey scenes](docs/signalman_and_surveys.md)
and the [mixed-backend propagation test](testing/mixed-propagation/README.md).

## License

Mozilla Public License 2.0 ([LICENSE](LICENSE)) for the workspace, except
`crates/retinue`, `crates/outrider`, `crates/tulle`, and `crates/radio-hand`,
which are under the [Reticulum License](crates/retinue/LICENSE) (see
[`design_docs/2026-10-05_reticulum_license_adoption.md`](design_docs/2026-10-05_reticulum_license_adoption.md);
apps and firmware linking them carry its notice and conditions and are not
GPLv3). `crates/pipit` and `vendor/` forks keep MIT/Apache-2.0 terms; see
[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).

We (me and a gaggle of robots with any training data settings off)
acknowledge Mark Qvist and the Reticulum contributors for the protocol,
its documentation, and the reference implementations. See the
[notices](THIRD_PARTY_NOTICES.md#reticulum).

---

*This readme is periodically refreshed with an automated workflow. I edit as needed but take it with a grain of salt!*
