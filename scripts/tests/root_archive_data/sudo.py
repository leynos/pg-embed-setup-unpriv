"""Record sudo invocations for the root archive workflow tests."""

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
