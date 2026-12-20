"""Judge how the two sccache-sensitive CI steps use `RUSTC_WRAPPER`.

`setup-rust` exports `RUSTC_WRAPPER` for the whole job. The unprivileged test
step must override it with an empty value (which counts as unset) so its build
matches the staging step's plain-rustc tree. The root archive step keeps the
inherited wrapper for its runner-user builds and archives, empties the wrapper
at the `sudo -E env` boundary as a guard, and runs only pre-built nextest
archives as root.

The root step's permitted sequence is runner-user builds of `pg_worker` and the
root playbook example, staging those executables, two `cargo nextest archive`
commands for the Makefile's two selections, two archive runs through
`run_as_root`, and a runner-user `make test-doc` after both archive runs.
"""

from __future__ import annotations

from root_archive_judge import ROOT_STEP, root_faults
from workflow_reader import Workflow

UNPRIVILEGED_STEP = "Test with all features (unprivileged)"


def wrapper_faults(workflow: Workflow) -> list[str]:
    r"""Return what is wrong with how the two steps handle the wrapper.

    Parameters
    ----------
    workflow : Workflow
        The parsed workflow to judge.

    Returns
    -------
    list[str]
        One message per fault, each naming the step at fault; empty when both
        steps run the required plain and archived test shapes.

    Examples
    --------
    >>> empty = Workflow.parse("x.yml", '"on": push\njobs: {}\n')
    >>> faults = wrapper_faults(empty)
    >>> faults[0]
    'no step named Test with all features (unprivileged)'
    >>> faults[1]
    'no step named Build and run nextest archives (root)'
    """
    steps = {str(step.get("name")): step for _job, step in workflow.steps()}
    faults: list[str] = []
    unprivileged = steps.get(UNPRIVILEGED_STEP)
    if unprivileged is None:
        faults.append(f"no step named {UNPRIVILEGED_STEP}")
    elif (unprivileged.get("env") or {}).get("RUSTC_WRAPPER", None) != "":
        faults.append(f"{UNPRIVILEGED_STEP} does not set RUSTC_WRAPPER to an empty value")
    root = steps.get(ROOT_STEP)
    if root is None:
        faults.append(f"no step named {ROOT_STEP}")
    else:
        faults.extend(root_faults(root))
    return faults
