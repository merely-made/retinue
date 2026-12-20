from __future__ import annotations

import json
from pathlib import Path

import RNS
from RNS.Buffer import StreamDataMessage

HERE = Path(__file__).resolve().parent
FIXTURES = HERE.parent / "tests" / "fixtures"


def main() -> int:
    print(f"RNS {RNS.__version__}")

    vectors = []
    matrix = [
        (0, b"", False, False),
        (0, b"hi", False, False),
        (1, b"hi", False, False),
        (255, b"hi", False, False),
        (256, b"hi", False, False),
        (StreamDataMessage.STREAM_ID_MAX, b"hi", False, False),
        (7, b"", True, False),
        (7, b"AB", True, False),
        (7, b"AB", False, True),
        (7, b"AB", True, True),
    ]
    for sid, data, eof, comp in matrix:
        packed = StreamDataMessage(stream_id=sid, data=data, eof=eof, compressed=comp).pack()
        header = (0x8000 if eof else 0) | (0x4000 if comp else 0) | sid
        assert packed[0:2] == header.to_bytes(2, "big"), packed.hex()
        assert packed[2:] == data, packed.hex()
        vectors.append({
            "stream_id": sid,
            "eof": eof,
            "compressed": comp,
            "data_hex": data.hex(),
            "packed_hex": packed.hex(),
        })
        print(f"  sid={sid:<6} eof={int(eof)} comp={int(comp)} len={len(data):<3} -> {packed.hex()}")

    constants = {name: getattr(StreamDataMessage, name) for name in [
        "MSGTYPE", "STREAM_ID_MAX", "MAX_DATA_LEN", "OVERHEAD",
    ]}

    FIXTURES.mkdir(parents=True, exist_ok=True)
    (FIXTURES / "buffer_wire.json").write_text(
        json.dumps(
            {
                "description": (
                    "RNS 1.3.8 Buffer stream-frame wire, observed black-box. A stream chunk "
                    "is a Channel message with msgtype STREAM (0xff00); the frame is "
                    "[u16 BE header][data], header = eof<<15 | compressed<<14 | stream_id "
                    "(14-bit). packed_hex is RNS's own StreamDataMessage.pack() output; a Rust "
                    "gold test reproduces it. Data is stored verbatim: the compressed flag "
                    "marks a bz2 transform applied to `data` upstream, not a framing change."
                ),
                "rns_version": RNS.__version__,
                "frame_layout": "header:u16be (eof:1 | compressed:1 | stream_id:14) | data",
                "constants": constants,
                "frame_vectors": vectors,
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )

    print(f"stream msgtype = {hex(constants['MSGTYPE'])}, stream_id_max = {constants['STREAM_ID_MAX']}")
    print(f"max_data_len = {constants['MAX_DATA_LEN']}, overhead = {constants['OVERHEAD']}")
    print(f"wrote buffer_wire.json ({len(vectors)} frame vectors + {len(constants)} constants)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
