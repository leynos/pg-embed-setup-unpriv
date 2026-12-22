"""Model the workflow's sudo environment transition for harness tests.

The root archive harness routes ``sudo -E env`` through this stand-in rather
than changing the test process's privileges. It records the forwarded wrapper
setting, applies the requested environment assignments, marks the child as
running through sudo, and executes the command so other stand-ins can record
the resulting root-side archive run.

Invocations without the ``-E env`` prefix exit with status 2.
"""

import os
import sys

from recording import record

args = sys.argv[1:]
if args[:2] != ["-E", "env"]:
    sys.exit(2)
environment = os.environ.copy()
index = 2
while index < len(args) and "=" in args[index] and not args[index].startswith("-"):
    name, value = args[index].split("=", 1)
    environment[name] = value
    index += 1
command = args[index:]
environment["STUB_VIA_SUDO"] = "1"
record(
    {
        "cmd": "sudo",
        "args": args,
        "wrapper": environment.get("RUSTC_WRAPPER"),
    }
)
os.execvpe(command[0], command, environment)
