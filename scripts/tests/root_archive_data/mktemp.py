"""Record mktemp invocations for the root archive workflow tests."""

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
