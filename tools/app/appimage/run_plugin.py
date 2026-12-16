"""Run one of the packaged plugins with its own wheel set and the bundled SDK."""

from pathlib import Path
import runpy
import sys


root = Path(__file__).resolve().parent
directory = Path(sys.argv[1])
modules = {root / "plugins/telegram": "telegram_plugin", root / "plugins/max": "max_plugin"}
module = modules.get(directory)
if module is None or sys.argv[2:] != ["-m", module]:
    raise SystemExit("Invalid AppImage plugin entry point.")

sys.path.extend(str(path) for path in (directory, directory / "site-packages", root / "sdk/python/src"))
sys.argv = [module]
runpy.run_module(module, run_name="__main__", alter_sys=True)
