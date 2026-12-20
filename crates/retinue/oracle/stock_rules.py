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
