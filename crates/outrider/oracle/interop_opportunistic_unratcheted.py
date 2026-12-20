import os

os.environ["OUTRIDER_NO_RATCHETS"] = "1"

from interop_opportunistic_send import main

if __name__ == "__main__":
    raise SystemExit(main())
