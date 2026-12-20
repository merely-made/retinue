from __future__ import annotations

import json
from pathlib import Path

import RNS
from RNS.Channel import Channel, Envelope, MessageBase

HERE = Path(__file__).resolve().parent
FIXTURES = HERE.parent / "tests" / "fixtures"


class ProbeMessage(MessageBase):

    MSGTYPE = 0xABCD

    def __init__(self, payload: bytes = b""):
        self.payload = payload

    def pack(self) -> bytes:
        return self.payload

    def unpack(self, raw: bytes) -> None:
        self.payload = raw


def main() -> int:
    print(f"RNS {RNS.__version__}")

    vectors = []
    for seq, payload in [(7, b"hello"), (0, b""), (65535, b"AB"), (258, bytes(range(20)))]:
        packed = Envelope(outlet=None, message=ProbeMessage(payload), sequence=seq).pack()
        assert packed[0:2] == ProbeMessage.MSGTYPE.to_bytes(2, "big")
        assert packed[2:4] == seq.to_bytes(2, "big")
        assert int.from_bytes(packed[4:6], "big") == len(payload)
        assert packed[6:] == payload
        vectors.append(
            {"sequence": seq, "msgtype": ProbeMessage.MSGTYPE, "payload_hex": payload.hex(), "packed_hex": packed.hex()}
        )
        print(f"  seq={seq:<5} len={len(payload):<3} -> {packed.hex()}")

    constants = {name: getattr(Channel, name) for name in [
        "SEQ_MAX", "SEQ_MODULUS",
        "WINDOW", "WINDOW_MIN", "WINDOW_MAX", "WINDOW_FLEXIBILITY",
        "WINDOW_MAX_SLOW", "WINDOW_MAX_MEDIUM", "WINDOW_MAX_FAST",
        "WINDOW_MIN_LIMIT_SLOW", "WINDOW_MIN_LIMIT_MEDIUM", "WINDOW_MIN_LIMIT_FAST",
        "RTT_SLOW", "RTT_MEDIUM", "RTT_FAST", "FAST_RATE_THRESHOLD",
    ]}

    FIXTURES.mkdir(parents=True, exist_ok=True)
    (FIXTURES / "channel_wire.json").write_text(
        json.dumps(
            {
                "description": (
                    "RNS 1.3.8 Channel wire, observed black-box. The envelope is "
                    "[msgtype u16 BE][sequence u16 BE][length u16 BE][payload], carried in a "
                    "link data packet with context CHANNEL (14). Sequence is windowed 16-bit. "
                    "packed_hex is RNS's own Envelope.pack() output; a Rust test reproduces it."
                ),
                "rns_version": RNS.__version__,
                "packet_context_channel": RNS.Packet.CHANNEL,
                "envelope_layout": "msgtype:u16be | sequence:u16be | length:u16be | payload",
                "constants": constants,
                "envelope_vectors": vectors,
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )

    print(f"packet context CHANNEL = {RNS.Packet.CHANNEL}")
    print(f"seq modulus = {constants['SEQ_MODULUS']}, window {constants['WINDOW']}..{constants['WINDOW_MAX']}")
    print(f"wrote channel_wire.json ({len(vectors)} envelope vectors + {len(constants)} constants)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
