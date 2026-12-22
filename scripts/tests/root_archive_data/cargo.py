"""Stand in for Cargo while exercising the root archive workflow.

The root archive harness puts this module first on ``PATH`` so its script
invocations can be checked and recorded without compiling Rust or requiring
root-only paths. It validates runner-side sccache use, creates placeholder
worker and archive files, and reports root-run archive arguments to the shared
recorder.

Root runs require sudo, an empty wrapper, live tests, a private archive,
a checkout remap and an executable worker in a traversable directory.
Invalid build arguments exit with status 2, recorded contract violations
with 3 and an injected root-run failure with 5.
"""

import argparse
import os
import stat
import sys
from pathlib import Path

from recording import record

args = sys.argv[1:]
event = {
    "cmd": "cargo",
    "args": args,
    "sudo": os.environ.get("STUB_VIA_SUDO") == "1",
    "wrapper": os.environ.get("RUSTC_WRAPPER"),
    "live": os.environ.get("PG_EMBED_REQUIRE_LIVE"),
    "worker": os.environ.get("PG_EMBEDDED_WORKER"),
}
problems = []
cwd = Path.cwd()
is_runner_command = args[:1] == ["build"] or args[:2] == ["nextest", "archive"]
if is_runner_command and os.environ.get("RUSTC_WRAPPER") != "sccache":
    problems.append("runner command lost the sccache wrapper")
if args[:1] == ["build"]:
    parser = argparse.ArgumentParser(allow_abbrev=False, add_help=False)
    parser.add_argument("--bin", required=True, choices=["pg_worker"])
    parser.add_argument("--all-features", action="store_true", required=True)
    try:
        build = parser.parse_args(args[1:])
    except SystemExit:
        record(event | {"problems": ["unsupported build"]})
        raise
    event.update(binary=build.bin, all_features=build.all_features)
    target = cwd / "target" / "debug" / build.bin
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
    target.chmod(0o755)
elif args[:2] == ["nextest", "archive"]:
    archive = Path(args[args.index("--archive-file") + 1])
    archive.write_text("archive", encoding="utf-8")
    event["archive"] = str(archive)
    event["archive_parent_mode"] = oct(
        stat.S_IMODE(archive.parent.stat().st_mode)
    )
    event["root"] = str(cwd)
elif args[:2] == ["nextest", "run"]:
    archive = Path(args[args.index("--archive-file") + 1])
    remap = Path(args[args.index("--workspace-remap") + 1])
    worker = Path(os.environ.get("PG_EMBEDDED_WORKER", ""))
    event.update(
        {
            "archive": str(archive),
            "remap": str(remap),
            "archive_exists": archive.is_file(),
            "archive_parent_mode": oct(stat.S_IMODE(archive.parent.stat().st_mode))
            if archive.parent.exists()
            else None,
            "worker_exists": worker.is_file() and os.access(worker, os.X_OK),
            "worker_parent_mode": oct(stat.S_IMODE(worker.parent.stat().st_mode))
            if worker.is_absolute() and worker.parent.exists()
            else None,
        }
    )
    if not event["archive_exists"]:
        problems.append("archive is missing")
    if event["archive_parent_mode"] != "0o700":
        problems.append("archive directory is not private")
    if Path(str(event["remap"])).resolve() != cwd.resolve():
        problems.append("workspace remap does not name the checkout")
    if os.environ.get("STUB_VIA_SUDO") != "1":
        problems.append("root run was not invoked through sudo")
    if os.environ.get("RUSTC_WRAPPER") != "":
        problems.append("root run inherited a wrapper")
    if os.environ.get("PG_EMBED_REQUIRE_LIVE") != "1":
        problems.append("root run lost live-test enforcement")
    if not worker.is_absolute():
        problems.append("worker path is not absolute")
    if not event["worker_exists"]:
        problems.append("worker is not executable")
    parent = worker.parent
    if not parent.exists() or stat.S_IMODE(parent.stat().st_mode) != 0o755:
        problems.append("worker directory is not traversable")
    if os.environ.get("STUB_FAIL_COMMAND") == "root-run":
        record(event | {"problems": problems + ["injected failure"]})
        sys.exit(5)
else:
    problems.append("unsupported cargo command")
record(event | {"problems": problems})
if problems:
    sys.exit(3)
