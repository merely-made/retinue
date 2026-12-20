from __future__ import annotations

import time

from ingress_harness import Retinue, Stock, free_port, kill_all, tcp, verdict, wait_until

TITLE = "ANNOUNCE RATE INTEROP"
ANNOUNCES, SPACING_S, EXPECTED = 8, 2.0, 6


def main() -> int:
    stock_port = free_port()
    stock = Stock("transport", True, tcp("server", "transport", stock_port))
    retinue = Retinue({"RETINUE_LISTEN": "0", "RETINUE_ROUTING": "1"})
    observers = {
        "retinue": (Stock("observer-r", False, tcp("client", "up", retinue.port)), retinue.identity),
        "stock": (Stock("observer-s", False, tcp("client", "up", stock_port)), stock.transport_id),
    }
    announcer = Stock("announcer", False, tcp("client", "retinue", retinue.port)
                      + tcp("client", "stock", stock_port))
    for node, names in [(o, ["up"]) for o, _ in observers.values()] + [(announcer, ["retinue", "stock"])]:
        wait_until(lambda: node.call("online", names=names), 20)
    time.sleep(1.0)

    dest = announcer.call("dests", n=1, aspect="chatty")[0]
    for _ in range(ANNOUNCES):
        announcer.call("announce", index=0)
        time.sleep(SPACING_S)
    time.sleep(8.0)

    print("\n" + "=" * 72)
    ok = True
    for name, (observer, transport) in observers.items():
        relayed = observer.call("relayed", dest=dest, transport=transport)
        has_path = observer.call("has_path", dest=dest)
        ok &= verdict(f"{name}: relayed {EXPECTED} of {ANNOUNCES} emissions", len(relayed) == EXPECTED,
                      f"{len(relayed)}")
        ok &= verdict(f"{name}: the observer holds the path", bool(has_path))
    print("=" * 72)
    print(f"{TITLE}: {'PASS' if ok else 'FAIL'}", flush=True)
    kill_all()
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
