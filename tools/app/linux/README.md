# Contact Hub for Linux x86-64

The executables are built on Ubuntu 24.04. Run the bundle on an x86-64 desktop
with compatible GTK 3 and WebKitGTK 4.1 libraries and a working Secret Service
keyring. Linux tray support uses an AppIndicator library
and a desktop panel with Status Notifier support. Install `uv` and Python 3.12+
before preparing the plugin environments. The setup downloads locked plugin
dependencies and uses the Python interpreter already installed on the machine.

## Install for this user

Extract the verified archive and run this from its extracted directory:

```bash
./install
```

Look for **Contact Hub Desktop** in your application menu. To update, run
`./install` from the newly extracted bundle. It checks the bundled file
inventory and prepares both plugin environments at their final paths before
switching the menu launcher. If preparation fails, the previous release
remains active. Earlier releases stay in the installation until uninstall.
An interrupted setup keeps its own release directory. A retry can prepare a
fresh release while the original setup is still running. Once the original
setup exits, the next install or uninstall removes its unfinished copy.
Use `--python /absolute/path/to/python3` if setup needs a specific interpreter.

Use `./install --autostart` to start minimized at desktop login.
`./install --no-autostart` removes the login entry. Updates keep the existing
choice unless you pass one of those options.

Run `./install --uninstall` from an extracted bundle or use the installed
copy under `contact-hub-desktop/current/install` in your XDG data directory
(`~/.local/share` by default). This removes the menu, login entry and installed
releases. The app stores chats, settings and sessions separately. The older
Python Contact Hub has its own menu and data.

## Run from the extracted directory

Choose two new directories outside existing Contact Hub data. In this example
the bundle and its test data live under a fresh directory made by `mktemp`.

```bash
work=$(mktemp -d)
mkdir -m 700 "$work/app" "$work/data"
tar -xzf /absolute/path/to/contact-hub-linux.tar.gz --strip-components=1 -C "$work/app"
"$work/app/setup-plugins" /absolute/path/to/python3
CH_DATA_DIR="$work/data" "$work/app/bin/contact-hub"
```

Keep the full bundle together and set up its virtual environments after the
bundle has reached its final path. After a partial setup, use a fresh extraction.
`bin/ch` provides the command-line tools. The desktop launcher also accepts
`--start-minimized` and `--close-to-tray`.

For maintainers, assemble the bundle from the same commit and artifact checked
by a passing `tools/verification/cloud_report.py` report. Use the original Rust
artifact ZIP from the run, as downloaded through the GitHub artifacts API.

```bash
python3 tools/app/package_linux.py \
  --source /path/to/verified/git-checkout \
  --report /path/to/report.json \
  --rust-artifact /path/to/original-rust-artifact.zip \
  --output /new/path/contact-hub-linux.tar.gz
```

`BUILD.json` identifies the source commit and verified CI run and records the
file sizes, modes and SHA-256 checksums used for installation.
The bundle contains binaries, plugin sources, dependency locks and the Python
SDK. Account sessions, messages and user settings stay in the application data
directory. The desktop uses the system keyring for credentials.
