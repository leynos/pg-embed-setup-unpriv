"""Provide temporary directories for the root archive workflow harness.

The harness routes the workflow's ``mktemp`` calls here so tests can observe
the private archive and executable staging paths. This stand-in creates them
under the harness-provided root, records their paths, and prints each path for
the shell script to consume.

Directories start with mode 0o700. The injected ``archive-dir`` failure
exits with status 1 before creating or recording a directory for ``-d``.
"""

import os
import sys
import tempfile
from pathlib import Path

from recording import record

args = sys.argv[1:]
if args == ["-d"] and os.environ.get("STUB_FAIL_COMMAND") == "archive-dir":
    sys.exit(1)
root = Path(os.environ["STUB_ROOT"])
root.mkdir(parents=True, exist_ok=True)
created = Path(tempfile.mkdtemp(prefix="mktemp-", dir=str(root)))
created.chmod(0o700)
record({"cmd": "mktemp", "args": args, "path": str(created)})
print(created)
