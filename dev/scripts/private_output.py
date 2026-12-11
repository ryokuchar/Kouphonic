"""Validate new development outputs without traversing retained-input links."""
from pathlib import Path
import os
import stat

ROOT = Path(__file__).absolute().parents[2]
AREAS = {"build", "verification", "fixture-maps", "native-builds"}


def private_output(path, *, area=None, fresh=False):
    """Return a lexical project-local output path; reject every reparse ancestor.

    The caller still owns exclusive creation and a quiescent output namespace.
    Resolving links first would lose the evidence needed to reject them.
    """
    path = Path(path)
    # Windows GetFullPath/abspath may erase trailing-dot/space aliases.
    for part in path.parts:
        if part not in (path.anchor, ".", "..") and part.endswith((".", " ")):
            raise ValueError("Unsafe Windows output component: " + part)
    path = Path(os.path.abspath(path if path.is_absolute() else ROOT / path))
    allowed = ROOT / "local-private"
    try:
        relative = path.relative_to(allowed)
    except ValueError as exc:
        raise ValueError("Output must stay below local-private") from exc
    if len(relative.parts) < 2 or relative.parts[0] not in AREAS:
        raise ValueError("Output must stay in an active local-private output area")
    if area is not None and (area not in AREAS or relative.parts[0] != area):
        raise ValueError("Output must stay below local-private/" + str(area))
    for part in relative.parts:
        stem = part.split(".", 1)[0].upper()
        if (part.endswith((".", " ")) or any(c in part for c in '<>:"|?*')
                or any(ord(c) < 32 for c in part)
                or stem in {"CON", "PRN", "AUX", "NUL"}
                or stem in {f"{kind}{n}" for kind in ("COM", "LPT") for n in range(1, 10)}):
            raise ValueError("Unsafe Windows output component: " + part)
    for probe in (path, *path.parents):
        try:
            info = probe.lstat()
        except FileNotFoundError:
            continue
        if stat.S_ISLNK(info.st_mode) or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT:
            raise ValueError("Reparse point in output path: " + str(probe))
    if fresh and os.path.lexists(path):
        raise ValueError("Fresh output required: " + str(path))
    return path
