"""Launch the verified desktop binary from a mounted or extracted AppImage."""

import os
from pathlib import Path
import sys


def require_external(root, variable, path):
    if not path.is_absolute() or path.resolve().is_relative_to(root):
        raise SystemExit(f"{variable} must be an absolute path outside the AppImage.")


def launch(root, args):
    desktop = root / "libexec/contact-hub"
    if args == ["--help"]:
        os.execv(desktop, [desktop, "--help"])

    # Validate overrides before entering the application, including symlinks to
    # the AppDir on extract-and-run. Keep the desktop's regular XDG defaults.
    home = Path.home()
    require_external(root, "HOME", home)
    for variable, fallback in (("XDG_DATA_HOME", ".local/share"), ("XDG_CONFIG_HOME", ".config"),
                               ("XDG_STATE_HOME", ".local/state"), ("XDG_CACHE_HOME", ".cache")):
        require_external(root, variable, Path(os.environ.get(variable) or home / fallback))
    data_home = Path(os.environ.get("XDG_DATA_HOME") or home / ".local/share")
    require_external(root, "CH_DATA_DIR", Path(os.environ.get("CH_DATA_DIR") or data_home / "contact-hub-ng"))
    for variable in ("XDG_RUNTIME_DIR", "TMPDIR", "TEMP", "TMP"):
        if value := os.environ.get(variable):
            require_external(root, variable, Path(value))
    if Path.cwd().is_relative_to(root):
        os.chdir(home)
    os.execv(desktop, [desktop, "--plugins-dir", root / "plugins", *args])


if __name__ == "__main__":
    launch(Path(__file__).resolve().parent, sys.argv[1:])
