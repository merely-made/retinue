# Signalman's conversations in the `conversations` domain

**Status (2026-12-24):** S1 and S2 are built and tested; Signalman doesn't use
them yet. Mark accepted the domain
name, the order and the fresh start on 2026-12-23. How a stock Meshtastic or
MeshCore radio is linked to a person is open (O1).

**For:** a person's messages and contacts follow them to every paired device
through Djinn. It carries out the Signalman row of Mere's domain adoption plan
(`mere/design_docs/mere_docs/implementation_strategy/2026-11-05_domain_adoption_plan.md`)
under its D3, D6, D7 and O6.

**Not here:** Misfin, which Signalman does not carry; sending through another
device's radio; grouping one correspondent's threads across transports.

## What Signalman keeps today

- `Merely/Signalman/messages.redb` holds two JSON slots: the whole journal of
  LXMF `MessageEvent`s, rewritten on each event, and a gaz `ContactBook`.
- Each Meshtastic or MeshCore companion keeps its own journal file of at most
  2,048 `RadioRecord`s, with radio facts beside each message.
- Station custody, availability, radio captures, appearance and the firmware
  catalog are kept apart from messages.

## What moves

| Record | Holds |
|---|---|
| `account/<protocol>/<address>` | A transport account of this person and the proof that it is theirs |
| `message/<account>/<id>` | One message as sent or received: peers, authored time, title, text, direction, when it was first seen |
| `status/<account>/<id>` | The latest delivery status of an outgoing message, and when it was seen |
| `voice/<hash>` | A reference to a voice clip's bytes, which are fetched when played |
| `contact/<key>` | One gaz contact |

A message record never changes after it is written. `<id>` is the LXMF message
hash, so the same message fetched on two devices is one record.

Journals of radio operations, station grants, channel keys, ports, captures,
availability and appearance stay on the device. So do drafts being typed.

The domain starts empty. `messages.redb` and the companion journals stay on
disk, unread by the new store.

## Accounts and proof

An account record is refused unless its proof holds, and a message is refused
unless its account is in the domain.

- **Reticulum stations (O6's first path).** Djinn already derives a station's
  address from the person's wallet and the station's device id. Its attestation
  of the signing key (`DerivedKeyAttestation`) names the person's key and the
  station's key. The record holds that attestation and the salt. The validator
  checks the signature, that the attested key is the account's key, and that
  every account in the domain names the same person. Signalman checks that the
  person is the one whose store it opened.
- **Stock radios.** Their keys stay in the radio, and Djinn derives none of
  them. See O1. Until it is answered their conversations stay on the device.

Signalman has to declare that it asks Djinn to attest station keys, so its owner
is asked once to approve the wider access.

## Sending

Only the device that runs a station sends for it. Each device derives a
different station address, so a device sends a queued message only when the
message's account is its own running station. Today a mismatch marks the message
failed; in a shared store that would fail another device's mail, so it must be
left alone instead.

Signalman also guesses its own address from the stored messages when no station
is connected. With several stations in one store that guess is wrong, so the
device records its own station address.

## Combining two devices

- Messages are added on both sides and never conflict.
- Of two delivery statuses, the one further along wins. A cancelled or failed
  message stays so unless the network reports that it was handed on.
- A contact edited on both devices keeps both sets of addresses; the later edit
  names it.
- Deleting a contact on one device and editing it on the other keeps the edit.

## Layout

- `crates/signalman-messages` holds messages, voice clips, delivery statuses and
  the message book, with no radio or store behind them. Signalman re-exports it.
- `apps/signalman-records` (`conversation-records`) writes, reads, merges and
  checks the domain's records.
- `apps/signalman-records/authority-guest` is the validator Djinn runs.
- Outrider's `codec` feature gives the LXMF message format without Tokio, so the
  validator can check a sent message's id. A voice message's id is checked where
  its clip is, because the validator doesn't see the clip.

## Work

- **S1. Records and validator (built 2026-12-24).** A pure crate that splits and joins the message
  book and contacts, merges two copies, and checks the rules above, with its
  guest. Done when a book round-trips unchanged and each broken rule is refused.
- **S2. Accounts (built 2026-12-24, against test identities).** Done when a station's account is accepted from a test vault,
  and a proof from another person, for another key or with a changed salt is
  refused.
- **S3. Signalman saves and opens through the domain.** Done when messages and
  contacts survive a restart, the window keeps working while Djinn is closed,
  and old files are byte-identical before and after.
- **S4. Two devices.** Done when both devices' messages and contacts end the
  same on each, each sends only its own queued mail, and a voice clip recorded
  on one plays on the other.
- **S5. Size.** Done when opening, adding a message and syncing are measured at
  1,000 and 20,000 messages, with the limits written here. D3 left this
  unmeasured.
- **S6. Stock radios**, once O1 is answered.

## Open questions

- **O1. How is a stock Meshtastic or MeshCore radio linked to a person?**
  - *Confirm it once (recommended).* The person confirms in Signalman that a
    connected radio is theirs, and their key signs that statement with the
    radio's public address. It records the person's word; it does not prove the
    radio agreed.
  - *Keep them on the device.* Only accounts that can prove the link sync.
- **O2.** Whether old messages should ever be removed from every device.
