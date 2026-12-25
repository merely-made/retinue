# Signalman's conversations in the `conversations` domain

**Status (2026-12-25):** S1 to S4 are built and tested with made-up identities
and two test devices on one computer. It hasn't run on screen, against an
installed Djinn, or on two real devices. S5: 20,000 messages save and open
([Size](#size)); how long they take to reach a second device is not measured.
Mark accepted the domain name, the order and the fresh start on 2026-12-23, and
on 2026-12-25 that a stock Meshtastic or MeshCore radio is confirmed once by its
person (O1). S6 is built and tested with written journals and no real radio.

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
| `radio/<protocol>/<address>/<id>` | One text a confirmed stock radio sent or received: the radio group's name, channel, peer, author, time, text and how far it has come |

A message record never changes after it is written. `<id>` is the LXMF message
hash, so the same message fetched on two devices is one record.

Journals of radio operations, station grants, channel keys, ports, captures,
availability and appearance stay on the device. So do drafts being typed.

The domain starts empty. `messages.redb` and the companion journals stay on
disk, unread by the new store.

## Accounts and proof

An account record is refused unless its proof holds, and a message is refused
unless its account is in the domain.

- **Reticulum stations (O6's first path).** A station's keys come from the
  wallet on its own device, and each of a person's devices has its own wallet
  seed. An attestation from the wallet would therefore make one person's two
  devices look like two people. Two signatures are kept instead: the person's
  persona key signs the station's address, and the station signs that it accepts
  that person. The validator checks both, that the address belongs to the
  station's key, and that every account in the domain names the same person.
  Signalman shares an account only into the store of the person it names.
- **Stock radios.** Their keys stay in the radio, and Djinn derives none of
  them. The person confirms in Signalman that a connected radio is theirs, and
  their persona key signs its public address. That is their word alone: the radio
  has agreed to nothing. Until then its conversations stay on the device.

Signalman declares that it opens the domain and asks Djinn to sign station
addresses, so its owner is asked once to approve the wider access.

## Sending

Only the device that runs a station sends for it. Each device derives a
different station address, so a device sends a queued message only when the
message's account is its own running station, and leaves the others alone.

With several stations in one store, Signalman can't tell its own address from
the stored messages. The device records its own station address.

## Stock radios

- An account is `account/meshtastic/<node>` or `account/meshcore/<key>`, beside
  the stations, and every account must name the same person.
- The radio's journal on the device it is connected to stays the owner of what it
  sends. Texts are copied from it to the domain and never back into a journal, so
  no other device can send them.
- Confirming a radio copies the journal's earlier texts too. A radio needs one
  confirmation, whichever of the person's devices it is connected to later.
- A journal numbers the texts it sends from one, so two journals of one radio
  share numbers. A record is named by a hash of everything in the text that never
  changes.
- If Djinn refuses a radio's texts, stations' messages still save.
- Another device lists these texts under the protocol's page, by radio, and
  cannot answer them there.
- A journal is read when its radio connects. Texts that had not reached Djinn
  when Signalman closed go at the next connection.

## On the device

`Merely/Signalman/conversations/device.redb` holds changes that Djinn hasn't
taken yet, the station's address and accounts, and a mark of what this device
last saw. Each change is written there before the window moves on. A background
thread hands the changes to Djinn and then removes them, so mail that arrives by
radio is kept while Djinn is closed or locked. Voice clips are kept beside it, in
a folder for each person. `SIGNALMAN_CONVERSATIONS` names another folder.

The Messages page says why changes are staying on the device, and offers to open
the shared messages again. Signalman doesn't retry by itself after a failed
open, because each try may ask for an unlock. When two devices disagree in a way
the rules below can't settle, the page asks which version to keep.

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
- **S3. Signalman saves and opens through the domain (built 2026-12-24).** Done when messages and
  contacts survive a restart, the window keeps working while Djinn is closed,
  and old files are byte-identical before and after.
- **S4. Two devices (built 2026-12-24, two test devices on one computer).** Done when both devices' messages and contacts end the
  same on each, each sends only its own queued mail, and a voice clip recorded
  on one plays on the other.
- **S5. Size.** Done when opening, adding a message and syncing are measured at
  1,000 and 20,000 messages, with the limits written here. D3 left this
  unmeasured.
- **S6. Stock radios (built 2026-12-25, without a real radio).** Done when a radio the person confirmed keeps its
  conversations in the domain and shows them on a second device, one they have
  not confirmed stays on its device, and only the device a radio is connected to
  sends for it.

## Size

Measured on O-PC on 2026-12-25, one device, short text messages, release build,
against a resident in the same process. The measurement is
`sharing::tests::resident::a_long_history_is_timed`.

| | 1,000 | 4,000 | 10,000 | 20,000 |
|---|---|---|---|---|
| Whole backlog queued and kept | 4.9 s | 41 s | 196 s | 476 s |
| One more message reaches Djinn | 0.1 s | 0.35 s | 0.9 s | 1.9 s |
| Open again | 1.0 s | 1.9 s | 3.1 s | 6.8 s |
| Djinn's store on disk | 11 MB | 36 MB | not noted | 139 MB |

- One more message shows in 12 to 22 ms among 20,000. Saving is in the
  background and does not hold up the window.
- A backlog goes to Djinn 100 messages at a time, or 64 KB of text. In one save
  Djinn refused 1,000: it takes a large save in parts, but only where the
  records are whole at each cut, and a long run of messages has no such place
  near enough.
- The validator is given the messages a save changes and what they name, so a
  history has no size limit of its own (Graphshell,
  `2026-12-25_domain_change_check_plan.md`). Before that, Djinn refused this
  history at 16.98 MB.
- A save still costs more as the history grows, because the application copies
  and compares all its records each time.
- A voice clip's record names its message, so that a clip can be checked with
  that message and not with every other one.

## Open questions

- **O1. How is a stock Meshtastic or MeshCore radio linked to a person?**
  Answered on 2026-12-25: confirm it once.
  - *Confirm it once.* The person confirms in Signalman that a
    connected radio is theirs, and their key signs that statement with the
    radio's public address. It records the person's word; it does not prove the
    radio agreed.
  - *Keep them on the device.* Only accounts that can prove the link sync.
- **O3.** Whether a person can take back a confirmation, and whether that removes
  the radio's texts from every device or only stops new ones. Nothing does either
  today.
- **O2.** Whether old messages should ever be removed from every device.
