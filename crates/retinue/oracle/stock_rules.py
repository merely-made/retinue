"""Environment for a gate process that runs stock RNS under a named release's stamp rules.

The live matrices check links, resources, routing and LXMF, not network stamps; the stamp
matrix (`interop_network_stamps.py`) checks those against stock's own defaults. So the gate
runners pin stock's stamp switches to the 1.6.0 rules their Rust peers were written for,
unless RETINUE_STOCK_RULES names 1.6.1 or 1.6.2. The same release goes to Rust examples as
RETINUE_STOCK_RNS, so both sides follow one set of rules.
"""

from __future__ import annotations

import os
from pathlib import Path

HOOK = Path(__file__).resolve().parent / "stock_rules_hook"
DEFAULT_RULES = "1.6.0"


def gate_env(base: dict[str, str] | None = None) -> dict[str, str]:
    env = dict(os.environ if base is None else base)
    rules = env.get("RETINUE_STOCK_RULES") or DEFAULT_RULES
    env["RETINUE_STOCK_RULES"] = rules
    env.setdefault("RETINUE_STOCK_RNS", rules)
    env["PYTHONPATH"] = os.pathsep.join(p for p in (str(HOOK), env.get("PYTHONPATH")) if p)
    return env
