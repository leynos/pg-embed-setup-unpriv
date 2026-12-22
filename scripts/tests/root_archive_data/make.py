"""Stand in for Make during root archive workflow execution tests.

The root archive harness routes the workflow's doctest command through this
module. It checks that doctests retain runner privileges, sccache and live-test
enforcement, then sends the invocation and any contract failures to the shared
recorder.

Only ``make test-doc`` is accepted. Contract violations and injected
failures exit with status 4.
"""

import os
import sys

from recording import record

args = sys.argv[1:]
event = {
    "cmd": "make",
    "args": args,
    "sudo": os.environ.get("STUB_VIA_SUDO") == "1",
    "wrapper": os.environ.get("RUSTC_WRAPPER"),
    "live": os.environ.get("PG_EMBED_REQUIRE_LIVE"),
}
problems = []
if args != ["test-doc"]:
    problems.append("unexpected make command")
if event["sudo"]:
    problems.append("make test-doc ran as root")
if event["wrapper"] != "sccache":
    problems.append("make test-doc lost the sccache wrapper")
if event["live"] != "1":
    problems.append("make test-doc lost live-test enforcement")
if os.environ.get("STUB_FAIL_COMMAND") == "make":
    problems.append("injected failure")
record(event | {"problems": problems})
if problems:
    sys.exit(4)
