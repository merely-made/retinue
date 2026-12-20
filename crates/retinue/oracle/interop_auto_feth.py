from __future__ import annotations

import ipaddress
import subprocess
import sys
import time

from datagram_gate import conclude, config_dir, exercise, ifac_lines, supervise, wait
from pty_bridge import Retinue, rns_config

SCENARIOS = ("plain", "unicast", "ifac", "mif")
STOCK, RETINUE = ("feth0", "feth2"), ("feth1", "feth3")


def link_locals(device: str) -> list[str]:
    out = subprocess.run(["ifconfig", device], capture_output=True, text=True).stdout
    return [str(ipaddress.IPv6Address(line.split()[1].split("%")[0]))
            for line in out.splitlines() if line.strip().startswith("inet6 fe80:")]


def link_local(device: str) -> str | None:
    found = link_locals(device)
    return found[-1] if found else None


def refusal(devices) -> str | None:
    missing = [d for d in devices if not link_locals(d)]
    if missing:
        return (f"no link-local on {', '.join(missing)}; create the pairs as root first "
                "(see this script's docstring)")
    extra = [(d, a) for d in devices for a in link_locals(d)[:-1]]
    if extra:
        fix = "\n".join(f"    sudo ifconfig {d} inet6 {a}%{d} delete" for d, a in extra)
        return ("more than one link-local per device, which stock cannot peer over "
                f"(see this script's docstring); as root:\n{fix}")
    return None


def peered(stock, addr: str) -> bool:
    return addr in dict(stock.peers)


def run(name: str) -> dict[str, bool]:
    import RNS

    pairs = 2 if name == "mif" else 1
    stock_devs, retinue_devs = STOCK[:pairs], RETINUE[:pairs]
    retinue_lls = [link_local(d) for d in retinue_devs]
    rns_config(config_dir(), "  [[auto]]\n    type = AutoInterface\n    enabled = yes\n"
               f"    devices = {', '.join(stock_devs)}\n" + ifac_lines(name == "ifac"))
    RNS.Reticulum(configdir=str(config_dir()))
    stock = next(i for i in RNS.Transport.interfaces if "auto" in str(i))
    args = [",".join(retinue_devs)] + (["--ifac"] if name == "ifac" else []) + (
        ["--no-multicast"] if name == "unicast" else [])
    retinue = Retinue("auto_peer", "auto", args)
    try:
        results = {"retinue adopted": retinue.wait_for(r"^DEST ", 300) is not None}
        start = time.time()
        within = 4 if name != "unicast" else 12
        results[f"stock peers hold retinue within {within} s"] = wait(
            lambda: all(peered(stock, ll) for ll in retinue_lls), within)
        print(f"  stock peered in {time.time() - start:.1f} s: {list(dict(stock.peers))}", flush=True)
        if name == "ifac":
            results["stock defaulted ifac_size to 16 bytes"] = stock.ifac_size == 16
        results.update(exercise(retinue))
        if name == "mif":
            RNS.Destination(RNS.Identity(), RNS.Destination.IN, RNS.Destination.SINGLE,
                            "retinue", "mif-probe").announce()
            time.sleep(1)
            retinue.close()
            counters = retinue.wait_for(r"COUNTERS .*mif_duplicates=(\d+)", 10)
            results["retinue dropped multi-link duplicates"] = bool(counters) and int(counters.group(1)) > 0
        if name == "plain":
            auto = type(stock)
            lo = auto.PEERING_TIMEOUT - auto.ANNOUNCE_INTERVAL
            hi = auto.PEERING_TIMEOUT + auto.PEER_JOB_INTERVAL + 1
            retinue.proc.kill()
            killed = time.time()
            wait(lambda: not peered(stock, retinue_lls[0]), hi + 8)
            gone = time.time() - killed
            results[f"stock dropped the dead peer after {gone:.1f} s ({lo:.1f}-{hi:.1f})"] = (
                lo <= gone <= hi)
        return results
    finally:
        retinue.close()


def main() -> int:
    if sys.argv[1:2] == ["--child"]:
        return conclude(f"AUTO FETH {sys.argv[2]}", lambda: run(sys.argv[2]))
    names = [a for a in sys.argv[1:] if a in SCENARIOS] or list(SCENARIOS)
    needed = STOCK + RETINUE if "mif" in names else STOCK[:1] + RETINUE[:1]
    why = refusal(needed)
    if why:
        print(f"AUTO FETH: REFUSED, {why}", flush=True)
        return 2
    return supervise(__file__, "AUTO FETH", "auto_peer", [[n] for n in names])


if __name__ == "__main__":
    raise SystemExit(main())
