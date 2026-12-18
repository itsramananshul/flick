"""A brain for `page_client.py` only: the real `flick serve`, with an acting
lock of its own. The page client posts nothing to this computer (its pointer
and keys exist in a headless browser), so it must not keep the user's own
Flick from acting. Never connect a client that acts on a real screen to it.

    FLICK_PAGE_TOKEN=... python benchmarks/page_brain.py serve --port 8799 ...
"""

import sys
import tempfile
from pathlib import Path

from flick import cli
from flick.safety import acting

if __name__ == "__main__":
    lock = Path(tempfile.mkdtemp(prefix="flick-page-brain-")) / acting.FILE_NAME
    acting.lock_path = lambda: lock
    sys.exit(cli.main(sys.argv[1:]))
