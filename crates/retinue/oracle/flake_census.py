from __future__ import annotations

import collections
import re
import subprocess
import sys
from pathlib import Path

USAGE_TEXT = """Census a flaky live gate by FAILURE MODE rather than by rate.

Counting is the expensive instrument. Separating a 13% failure rate from a 7% one
needs roughly 390 runs per arm, so a 30-run block cannot say anything at all -- and
reading one as though it could is how an afternoon gets spent attributing a local
harness bug to an upstream release.

Classifying is the cheap instrument, and it is strictly more informative. Each
failure carries a mechanism instead of one bit. On 2026-08-23 seven classified
failures of `interop_reqresp` located three distinct bugs -- a discarded inbound
link request, an announce lost to the gate's handler-registration window, and a
peer dropped during connection setup -- none of which any number of counted runs
would have surfaced.

So: run a gate n times, fingerprint every failure, group the fingerprints, and keep
one exemplar log per group. A gate with zero failures in 300 runs is bounded under
1%; a gate with failures tells you their shapes.

Usage:

    ./.venv/Scripts/python.exe flake_census.py interop_reqresp.py 120

Writes exemplar logs to `census/mode<N>.log`, numbered to match the printed table.
"""

HERE = Path(__file__).resolve().parent
CENSUS = HERE / "census"

VENV = HERE / ".venv" / "Scripts" / "python.exe"
if not VENV.exists():
    VENV = HERE / ".venv" / "bin" / "python"

SIGNALS = [
    ("done", re.compile(r"DONE ([\w= ]+)")),
    ("traceback", re.compile(r"Traceback")),
    ("io_error", re.compile(r"IO_ERROR|peer closed")),
    ("timeout_line", re.compile(r"TIMEOUT (\w+)")),
    ("sock_closed", re.compile(r"was closed, attempting to reconnect")),
    ("link_estab", re.compile(r"ESTABLISHED|LINK_ACCEPTED")),
]

VERDICT = re.compile(r"^\s*([A-Za-z0-9 /_>-]+?):\s+(PASS|FAIL)\s*$", re.MULTILINE)

BUILD_FAILURE = re.compile(
    r"error\[E\d+\]|could not compile|found possibly newer version|"
    r"failed to run custom build|error: linking with|no such subcommand",
)


def concurrent_builders() -> str:
    def count(image: str) -> int | None:
        try:
            r = subprocess.run(
                ["powershell", "-NoProfile", "-Command",
                 f"(Get-Process {image} -ErrorAction SilentlyContinue).Count"],
                capture_output=True, text=True, errors="replace", timeout=45)
            return int((r.stdout.strip() or "0"))
        except Exception:
            pass
        try:
            r = subprocess.run(
                ["tasklist", "/NH", "/FI", f"IMAGENAME eq {image}.exe"],
                capture_output=True, text=True, errors="replace", timeout=45)
            return r.stdout.lower().count(f"{image}.exe")
        except Exception:
            return None

    rustc, cargo = count("rustc"), count("cargo")
    if rustc is None and cargo is None:
        return "unknown"
    return f"{rustc if rustc is not None else '?'} rustc / {cargo if cargo is not None else '?'} cargo"


def fingerprint(log: str) -> tuple[str, ...]:
    parts = [f"{label}={m.group(1).strip()}" if m and m.groups() else
             (f"+{label}" if m else f"-{label}")
             for label, rx in SIGNALS
             for m in (rx.search(log),)]
    parts.extend(f"{name.strip()}={verdict}" for name, verdict in VERDICT.findall(log))
    return tuple(parts)


def main() -> int:
    if len(sys.argv) < 2:
        print(USAGE_TEXT)
        return 2
    gate = sys.argv[1]
    runs = int(sys.argv[2]) if len(sys.argv) > 2 else 120
    if not (HERE / gate).exists():
        print(f"no such gate: {gate}")
        return 2

    CENSUS.mkdir(exist_ok=True)
    modes: dict[tuple[str, ...], list[int]] = collections.defaultdict(list)
    exemplar: dict[tuple[str, ...], str] = {}
    passes = 0
    discarded: list[int] = []

    load_before = concurrent_builders()
    print(f"  load at start: {load_before}")

    for i in range(1, runs + 1):
        done = subprocess.run(
            [str(VENV), "-u", str(HERE / gate)],
            cwd=HERE, capture_output=True, text=True, errors="replace",
        )
        log = done.stdout + done.stderr
        if done.returncode == 0:
            passes += 1
            verdict = "pass"
        elif BUILD_FAILURE.search(log):
            discarded.append(i)
            verdict = "discarded (build, not the gate)"
        else:
            key = fingerprint(log)
            modes[key].append(i)
            exemplar.setdefault(key, log)
            verdict = "FAIL"
        print(f"  run {i}/{runs}: {verdict}", flush=True)

    runs -= len(discarded)
    fails = runs - passes
    ranked = sorted(modes.items(), key=lambda kv: -len(kv[1]))

    print("\n" + "=" * 74)
    print(f"CENSUS {gate}: {passes} pass / {fails} fail of {runs}"
          f"  ({100.0 * fails / runs:.1f}%)  in {len(ranked)} distinct mode(s)")
    print(f"load: {load_before} at start, {concurrent_builders()} at end")
    if discarded:
        print(f"discarded {len(discarded)} run(s) that died building rather than in "
              f"the gate: {discarded}")
    print("=" * 74)
    if not fails:
        print(f"\nNo failures in {runs} runs. Bounded under {100.0 * 3 / runs:.1f}%"
              f" (rule of three, 95% confidence).")
    for n, (key, hits) in enumerate(ranked, start=1):
        (CENSUS / f"mode{n}.log").write_text(exemplar[key], encoding="utf-8")
        print(f"\nMODE {n}  x{len(hits)}   runs {hits}   (exemplar: census/mode{n}.log)")
        for part in key:
            if not part.startswith("-"):
                print(f"     {part}")
        absent = [p[1:] for p in key if p.startswith("-")]
        if absent:
            print(f"     ABSENT: {', '.join(absent)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
