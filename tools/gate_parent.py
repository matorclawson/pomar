"""Validate the gate parent before allocating any files. Never change shared modes."""
import os
import stat
from pathlib import Path

SCRATCH = Path("/Users/Shared/zeo/tmp")
MARKERS = ("sessions.sock", "seats", "sessions", "environments", "workspace.ext4",
           "manager.sock", "seat.lock", "sessions.lock", "agent.sock", "seat.json",
           "agent-host.sock", "live-seats", "venue.json")


def validate(raw):
    path = Path(raw)
    uid = os.geteuid()
    if not path.is_absolute() or str(path.resolve(strict=True)) != raw:
        raise SystemExit("noncanonical scratch parent")
    shared = raw.lower() == "/users/shared" or raw.lower().startswith("/users/shared/")
    if shared and SCRATCH != path and SCRATCH not in path.parents:
        raise SystemExit("protected shared directory")
    if shared:
        base = SCRATCH.parent.lstat()
        if base.st_uid not in (0, uid) or base.st_mode & 0o022:
            raise SystemExit("unsafe shared ancestor")
    for folder in (path, *path.parents):
        if folder == path or folder == SCRATCH or SCRATCH in folder.parents:
            st = folder.lstat()
            modes = (0o700, 0o755) if folder == SCRATCH else (0o700,)
            if not stat.S_ISDIR(st.st_mode) or st.st_uid != uid or stat.S_IMODE(st.st_mode) not in modes:
                raise SystemExit("unsafe scratch ownership or permissions")
        if folder.parent != folder:
            for name in MARKERS:
                try:
                    (folder/name).lstat()
                except FileNotFoundError:
                    continue
                raise SystemExit("protected Pomar state")
    if len(os.fsencode(raw + "/p19.XXXXXX/v/retained/demo/i-0123456789abcdef/history.sock")) >= 104:
        raise SystemExit("socket path too long")


if __name__ == "__main__":
    validate(os.environ["POMAR_TEST_TMP_ROOT"])
