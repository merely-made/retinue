"""Set stock RNS's stamp switches to a named release's defaults, in every Python process.

The live gate runners put this directory on PYTHONPATH with RETINUE_STOCK_RULES set, so a
gate and any lxmd it starts load stock with those switches before reading their config.
Stock's config can only switch stamping on, so this is the one way to turn it off.
RETINUE_STOCK_COST, a number, sets every network stamp cost and value (destination, path
request, link request) to it, so stock mines cheap stamps while still stamping and
enforcing everything. Without RETINUE_STOCK_RULES this file does nothing.
"""

import os

_RULES = {
    "1.6.0": dict(STAMPS_ENFORCED=False, LR_STAMPS_ENFORCED=False, STAMP_DESTINATIONS=False,
                  STAMP_PRS=False, ALWAYS_STAMP_LRS=False),
    "1.6.1": dict(STAMPS_ENFORCED=False, LR_STAMPS_ENFORCED=False, STAMP_DESTINATIONS=True,
                  STAMP_PRS=True, ALWAYS_STAMP_LRS=False),
    "1.6.2": dict(STAMPS_ENFORCED=True, LR_STAMPS_ENFORCED=True, STAMP_DESTINATIONS=True,
                  STAMP_PRS=True, ALWAYS_STAMP_LRS=True),
}

_version = os.environ.get("RETINUE_STOCK_RULES")
if _version:
    if _version not in _RULES:
        raise SystemExit(f"RETINUE_STOCK_RULES={_version}: want one of {', '.join(_RULES)}")
    try:
        from RNS.Transport import Transport as _Transport
    except ImportError:
        _Transport = None
    if _Transport is not None:
        for _name, _value in _RULES[_version].items():
            setattr(_Transport, _name, _value)
        _cost = os.environ.get("RETINUE_STOCK_COST")
        if _cost:
            for _name in ("DESTINATION_COST", "DESTINATION_VALUE", "PR_COST", "PR_VALUE", "LR_COST"):
                setattr(_Transport, _name, float(_cost))
