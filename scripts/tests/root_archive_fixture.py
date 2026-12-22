"""Independent root-step fixture and guarded mutation helper.

Load ``root_archive_data/root_step.sh`` as the independent reference
sequence. Tests use ``_changed`` to vary one fragment at a time and fail
immediately if the intended mutation no longer matches the fixture.
"""

from pathlib import Path

_ROOT_SCRIPT = (Path(__file__).with_name("root_archive_data") / "root_step.sh").read_text(
    encoding="utf-8"
)


def _changed(old: str, new: str, *, source: str = _ROOT_SCRIPT) -> str:
    """Replace one reference-script fragment and require it to exist."""
    assert old in source, f"the mutation target {old!r} must exist"
    return source.replace(old, new, 1)
