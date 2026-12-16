"""Round-trip one message each way between Signalman's message layer and stock LXMF.

Stock is the Python reference, LXMF 1.3.2 on RNS 1.6.2, used only through its public
API, installed in a virtualenv outside this repository. From the repository root:

    /path/to/venv/bin/python apps/signalman/oracle/stock_lxmf_round_trip.py

It starts the `stock_lxmf` example (or the executable `SIGNALMAN_STOCK_LXMF` names),
which listens for a Reticulum TCP interface on loopback, and runs stock in this
process as a TCP client from a fresh config directory. Stock mines its destination
stamp in Python, which under 1.6.2's own costs can take minutes. To make it cheap,
run under retinue's gate rules, which give both sides one network stamp cost:

    PYTHONPATH=crates/retinue/oracle/stock_rules_hook RETINUE_STOCK_RULES=1.6.2 \\
      RETINUE_STOCK_RNS=1.6.2 RETINUE_STOCK_COST=8 /path/to/venv/bin/python ...

Passes only when both directions hold:
  1. Signalman sends; stock's delivery callback gets an empty title and the plain
     text as content, with the message hash Signalman keyed its journal on before
     sending, and with its signature and stamp valid.
  2. Stock sends a titled plain message; stock records it DELIVERED, which needs
     Signalman's proof; Signalman's journal holds it under stock's message hash,
     with its title and content, received directly.
"""

from __future__ import annotations

import os
import re
import shutil
import subprocess
import tempfile
import threading
import time
from pathlib import Path

import LXMF
import RNS


HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
STOCK_SEED = bytes([0x53] * 64)
STOCK_TITLE = b"STOCK TITLE"
STOCK_CONTENT = b"STOCK BODY"
SIGNALMAN_CONTENT = b"SIGNALMAN BODY"
STAMP_COST = 8
ANNOUNCE_WAIT = 600
DELIVERY_WAIT = 60


class Example:
    """The Signalman process, its output read line by line."""

    def __init__(self) -> None:
        executable = os.environ.get("SIGNALMAN_STOCK_LXMF")
        command = (
            [executable]
            if executable
            else ["cargo", "run", "--quiet", "-p", "signalman", "--example", "stock_lxmf"]
        )
        self.process = subprocess.Popen(
            command, cwd=REPO, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, text=True, bufsize=1,
        )
        self.lines: list[str] = []
        threading.Thread(target=self._pump, daemon=True).start()

    def _pump(self) -> None:
        assert self.process.stdout is not None
        for raw in self.process.stdout:
            line = raw.rstrip()
            self.lines.append(line)
            print(f"  [signalman] {line}", flush=True)

    def match(self, pattern: str, timeout: float) -> str | None:
        deadline = time.time() + timeout
        while True:
            for line in list(self.lines):
                found = re.fullmatch(pattern, line)
                if found:
                    return found.group(1)
            if time.time() >= deadline or self.process.poll() is not None:
                return None
            time.sleep(0.1)

    def tell(self, line: str) -> None:
        assert self.process.stdin is not None
        self.process.stdin.write(line + "\n")
        self.process.stdin.flush()

    def stop(self) -> None:
        try:
            self.process.wait(timeout=15)
        except subprocess.TimeoutExpired:
            self.process.kill()


def verdict(label: str, ok: bool) -> bool:
    print(f"{label}: {'PASS' if ok else 'FAIL'}", flush=True)
    return ok


def main() -> int:
    print(f"LXMF {LXMF.__version__} / RNS {RNS.__version__}", flush=True)
    example = Example()
    port = example.match(r"LISTENING (\d+)", 900)
    signalman_hex = example.match(r"DESTINATION ([0-9a-f]{32})", 30)
    if port is None or signalman_hex is None:
        example.process.kill()
        print("signalman did not start")
        return 1
    signalman_destination = bytes.fromhex(signalman_hex)

    config = Path(tempfile.mkdtemp(prefix="signalman-lxmf-stock-"))
    (config / "config").write_text(
        "[reticulum]\n"
        "  enable_transport=No\n"
        "  share_instance=No\n"
        "  panic_on_interface_error=No\n"
        "\n[logging]\n"
        "  loglevel=4\n"
        "\n[interfaces]\n"
        "  [[signalman]]\n"
        "    type=TCPClientInterface\n"
        "    enabled=yes\n"
        "    target_host=127.0.0.1\n"
        f"    target_port={port}\n",
        encoding="utf-8",
    )
    exit_code = 1
    started = time.time()
    RNS.Reticulum(configdir=str(config))
    try:
        identity = RNS.Identity.from_bytes(STOCK_SEED)
        router = LXMF.LXMRouter(
            identity=identity, storagepath=str(config / "lxmf"), enforce_stamps=True
        )
        source = router.register_delivery_identity(
            identity, display_name="Stock LXMF", stamp_cost=STAMP_COST
        )
        delivered: list[LXMF.LXMessage] = []
        arrived = threading.Event()

        def on_delivery(message: LXMF.LXMessage) -> None:
            delivered.append(message)
            arrived.set()

        router.register_delivery_callback(on_delivery)
        heard: list[RNS.Identity] = []
        heard_event = threading.Event()

        class SignalmanAnnounce:
            aspect_filter = "lxmf.delivery"

            def received_announce(self, destination_hash, announced_identity, app_data) -> None:
                if destination_hash == signalman_destination and not heard_event.is_set():
                    heard.append(announced_identity)
                    heard_event.set()

        RNS.Transport.register_announce_handler(SignalmanAnnounce())
        source.announce()
        if not verdict("stock heard Signalman's announce",
                       heard_event.wait(timeout=ANNOUNCE_WAIT)):
            return exit_code
        # Signalman sends once it has heard stock, so keep announcing until it has.
        example.tell(f"STOCK {source.hash.hex()}")
        deadline = time.time() + ANNOUNCE_WAIT
        while not arrived.wait(timeout=5) and time.time() < deadline:
            if example.match(r"SENT ([0-9a-f]{64})", 0) is None:
                source.announce()

        # 1. Signalman sends to stock.
        sent_id = example.match(r"SENT ([0-9a-f]{64})", 30)
        transport_id = example.match(r"TRANSPORT ([0-9a-f]{64})", 5)
        status = example.match(r"STATUS (.+)", 10)
        got = delivered[0] if delivered else None
        print(f"  stock: direction 1 settled at {time.time() - started:.1f} s", flush=True)
        one = all([
            verdict("stock received Signalman's message", got is not None),
            verdict("stock reads an empty title and the plain text",
                    got is not None and bytes(got.title) == b""
                    and bytes(got.content) == SIGNALMAN_CONTENT),
            verdict("Signalman's journal id is stock's message hash",
                    got is not None and sent_id == transport_id == bytes(got.hash).hex()),
            verdict("stock's signature check passed",
                    got is not None and got.signature_validated),
            verdict(f"stock found its stamp valid at cost {STAMP_COST}",
                    got is not None and got.stamp_valid),
            verdict("Signalman records it handed to radio", status == "handed to radio"),
        ])

        # 2. Stock sends to Signalman.
        two = False
        if heard:
            outbound = RNS.Destination(heard[0], RNS.Destination.OUT, RNS.Destination.SINGLE,
                                       "lxmf", "delivery")
            message = LXMF.LXMessage(outbound, source, STOCK_CONTENT, title=STOCK_TITLE)
            router.handle_outbound(message)
            deadline = time.time() + DELIVERY_WAIT
            while time.time() < deadline and message.state != LXMF.LXMessage.DELIVERED:
                time.sleep(0.1)
            print(f"  stock: sent {message.hash.hex()}, state {message.state}, "
                  f"at {time.time() - started:.1f} s", flush=True)
            received_id = example.match(r"RECEIVED ([0-9a-f]{64})", 30)
            title = example.match(r"TITLE ([0-9a-f]*)", 5)
            content = example.match(r"CONTENT ([0-9a-f]*)", 5)
            received_status = example.match(r"RECEIVED_STATUS (\S+)", 5)
            two = all([
                verdict("stock records it DELIVERED, on Signalman's proof",
                        message.state == LXMF.LXMessage.DELIVERED),
                verdict("Signalman keys it on stock's message hash",
                        received_id == message.hash.hex()),
                verdict("Signalman reads its title and content",
                        title == STOCK_TITLE.hex() and content == STOCK_CONTENT.hex()),
                verdict("Signalman records it received directly",
                        received_status == "received_directly"),
            ])

        example.stop()
        verdict("SIGNALMAN_TO_STOCK", one)
        verdict("STOCK_TO_SIGNALMAN", two)
        ok = verdict("SIGNALMAN_LXMF_STOCK_ROUND_TRIP", one and two)
        exit_code = 0 if ok else 1
        return exit_code
    finally:
        if example.process.poll() is None:
            example.process.kill()
        RNS.Reticulum.exit_handler()
        shutil.rmtree(config, ignore_errors=True)
        RNS.exit(exit_code)


if __name__ == "__main__":
    raise SystemExit(main())
