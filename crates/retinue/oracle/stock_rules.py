"""Environment for a gate process that runs stock RNS under a named release's stamp rules.

The gate runners run stock on the pinned release's own rules, 1.6.2, unless
RETINUE_STOCK_RULES names 1.6.0 or 1.6.1 to reproduce an earlier campaign. The same release
goes to Rust examples as RETINUE_STOCK_RNS, so both sides follow one set of rules.

Stamp costs are not what these gates test, and stock mines a 25-bit destination stamp in
Python, so the runners set every network stamp cost on both sides to RETINUE_STOCK_COST,
8 by default. Stamping and enforcement stay on. RETINUE_STOCK_COST=stock keeps stock's own
costs; the stamp matrix always does.
"""

from __future__ import annotations

import os
from pathlib import Path

HOOK = Path(__file__).resolve().parent / "stock_rules_hook"
DEFAULT_RULES = "1.6.2"
DEFAULT_COST = "8"


def gate_env(base: dict[str, str] | None = None) -> dict[str, str]:
    env = dict(os.environ if base is None else base)
    rules = env.get("RETINUE_STOCK_RULES") or DEFAULT_RULES
    env["RETINUE_STOCK_RULES"] = rules
    env.setdefault("RETINUE_STOCK_RNS", rules)
    cost = env.get("RETINUE_STOCK_COST") or DEFAULT_COST
    if cost == "stock":
        env.pop("RETINUE_STOCK_COST", None)
    else:
        env["RETINUE_STOCK_COST"] = str(float(cost))
    env["PYTHONPATH"] = os.pathsep.join(p for p in (str(HOOK), env.get("PYTHONPATH")) if p)
    return env
