# Source notices

Each notice applies to the repository-relative paths listed below it.

## Notice 1

```text
Copyright 2026 Mark Alan Boykin
This Source Code Form is subject to the terms of the Mozilla Public
License, v. 2.0. If a copy of the MPL was not distributed with this
file, You can obtain one at https://mozilla.org/MPL/2.0/.
SPDX-License-Identifier: MPL-2.0
```

- `apps/signalman-desktop/src/station.rs`
- `apps/signalman-desktop/src/station/route.rs`
- `crates/station-custody/examples/sennet_custody_receipt.rs`
- `crates/station-custody/examples/tucket_custody_receipt.rs`
- `crates/station-custody/src/authority.rs`
- `crates/station-custody/src/authority/sennet.rs`
- `crates/station-custody/src/authority/station_keys.rs`
- `crates/station-custody/src/authority/tucket.rs`
- `crates/station-custody/src/bin/station-claim.rs`
- `crates/station-custody/src/bin/station-provision.rs`
- `crates/station-custody/src/control.rs`
- `crates/station-custody/src/head.rs`
- `crates/station-custody/src/head/tests.rs`
- `crates/station-custody/src/lease.rs`
- `crates/station-custody/src/lib.rs`
- `crates/station-custody/src/readings.rs`
- `crates/station-custody/src/tests.rs`
- `crates/station-custody/tests/dr_c_pending.rs`
- `crates/station-route/src/cadence.rs`
- `crates/station-route/src/fixture.rs`
- `crates/station-route/src/lib.rs`
- `crates/station-route/src/projection.rs`
- `crates/station-route/src/seal.rs`
- `crates/station-route/src/serve.rs`
- `crates/station-route/src/station.rs`
- `crates/station-route/src/tests.rs`
- `crates/station-route/src/tests/seal.rs`
- `crates/station-route/src/viewer.rs`
- `validation/signalman_custody_receipts.py`

## Notice 2

```text
Copyright 2026 Mark AB (markik)
SPDX-License-Identifier: MIT OR Apache-2.0
```

- `crates/pipit/src/adpcm.rs`
- `crates/pipit/src/clip.rs`
- `crates/pipit/src/clip/tests.rs`
- `crates/pipit/src/lib.rs`
- `crates/pipit/src/lpc10.rs`
- `crates/pipit/src/lpc10/analysis.rs`
- `crates/pipit/src/lpc10/half.rs`
- `crates/pipit/src/lpc10/quant.rs`
- `crates/pipit/src/lpc10/synth.rs`
- `crates/pipit/src/lpc10/tests.rs`
- `crates/pipit/src/lpc10/tests/half_rate.rs`
- `crates/pipit/src/math.rs`

## Notice 3

```text
Design derived from Prns, github.com/KenAKAFrosty/Prns, Copyright (c) 2026 The Prns
Authors, MIT OR Apache-2.0 (MIT elected). The discipline is theirs; no Prns text is
copied here. See THIRD_PARTY_NOTICES.md and
design_docs/2026-08-10_prns_donor_ledger.md.
```

- `fuzz/fuzz_targets/outrider_lxmf_decode.rs`
- `fuzz/fuzz_targets/retinue_command_accept.rs`
- `fuzz/fuzz_targets/retinue_node_ingest.rs`
- `validation/manifest.toml`
- `validation/run.py`
- `validation/run_fuzz.py`
- `validation/security/flash-policy.toml`
- `validation/security/flash_classification.py`
- `validation/security/unsafe-policy.toml`
- `validation/security/unsafe_audit.py`

## Notice 4

```text
Copyright 2026 Mark Alan Boykin
SPDX-License-Identifier: MPL-2.0
```

- `apps/signalman/src/bin/signalman-survey-scene.rs`
- `apps/signalman/src/survey/scene.rs`
- `testing/iroh-control/src/board.rs`
- `testing/iroh-control/src/campaign.rs`
- `testing/iroh-control/src/campaign/support.rs`
- `testing/iroh-control/src/carrier.rs`
- `testing/iroh-control/src/main.rs`
- `testing/iroh-control/tests/campaign.rs`

## Notice 5

```text
Adapted from RNS 1.5.7 `Link.py` (80-106, 204, 419-438, 516-538, 722-802 and 1130-1135).
The initiator measures the request-to-proof time and reports it in the RTT packet; the
responder takes the larger of that and its own proof-to-RTT time. Both derive a
keepalive interval from the RTT: `rtt × 360 / 1.75`, held to 5..360 s. While either
direction has been quiet for an interval, the initiator sends a keepalive request at
most once per interval; the responder answers one only when it has itself sent nothing
for an interval. With nothing heard for two intervals the link goes stale, and
`rtt × 4 + 5 s` later it is torn down with a LINKCLOSE unless the peer was heard in the
meantime. A responder that never receives the RTT packet drops the link silently at
`6 s × (hops + 1) + 360 s`, as RNS does.
```

- `crates/retinue/src/link_liveness.rs`

## Notice 6

```text
Adapted from RNS 1.5.7 announce acceptance (`Transport.py` 2207-2296, 2340-2349).
```

- `crates/retinue/src/announce_freshness.rs`

## Notice 7

```text
Adapted from RNS 1.6.0 `RNS/Stamps.py`, Copyright (c) 2016-2026 Mark Qvist,
under the Reticulum License reproduced in this crate's LICENSE. The integer
lookup table is a protocol constant: deriving it with platform logarithms would
change acceptance at exact thresholds.
```

- `crates/retinue/src/stamp.rs`

## Notice 8

```text
Adapted from RNS Stamps.py (`store_destination_stamp`, `load_destination_stamp`),
copyright 2016-2026 Mark Qvist, under the Reticulum License. See this crate's LICENSE
and NOTICE.
```

- `crates/retinue/src/endpoint/stamp_store.rs`

## Notice 9

```text
Copyright 2026 Mark Alan Boykin
SPDX-License-Identifier: MPL-2.0
This Source Code Form is subject to the terms of the Mozilla Public
License, v. 2.0. If a copy of the MPL was not distributed with this
file, You can obtain one at https://mozilla.org/MPL/2.0/.
```

- `apps/pocket-nfc-probe/ProbeApp.swift`

## Notice 10

```text
Network stamp wire primitives, adapted from stock RNS 1.6.1.

RNS Stamps.py, Destination.py, Transport.py and Link.py, copyright 2016-2026
Mark Qvist, under the Reticulum License. See this crate's LICENSE and NOTICE.
```

- `crates/retinue/src/network_stamp.rs`

## Notice 11

```text
The envelope layout was read from
[Prns](https://github.com/KenAKAFrosty/Prns) (`prns-core/src/identity/signed_artifact.rs`,
Copyright (c) 2026 The Prns Authors, MIT OR Apache-2.0). The *vectors* this module is
tested against are not: they were produced by running RNS 1.5.2's own `rnid` executable
as a black box, which keeps them independent oracle evidence rather than
donor-conformance evidence. See `crates/retinue/oracle/capture_signed_artifact.py` and
`tests/fixtures/rns_signed_artifact.json`.
```

- `crates/retinue/src/artifact.rs`
