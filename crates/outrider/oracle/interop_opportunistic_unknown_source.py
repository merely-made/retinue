import os

os.environ["OUTRIDER_SILENT_SENDER"] = "1"

from interop_opportunistic_send import main

if __name__ == "__main__":
    raise SystemExit(main())
