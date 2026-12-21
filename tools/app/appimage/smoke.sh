#!/usr/bin/env bash
# Actions smoke with no platform accounts, credentials or network access.
set -euo pipefail
if [[ "${1:-}" == --desktop ]]; then
  gnome-keyring-daemon --foreground --components=secrets --unlock \
    < <(printf '%s' 'fixture-only-keyring') > "$HOME/keyring.log" 2>&1 &
  keyring_pid=$!
  trap 'kill "$keyring_pid" 2>/dev/null || true' EXIT
  gdbus wait --session --timeout=10 org.freedesktop.secrets
  service=/org/freedesktop/secrets
  collection=$service/collection/login
  default_alias=$(gdbus call --session --dest org.freedesktop.secrets --object-path "$service" \
    --method org.freedesktop.Secret.Service.ReadAlias default)
  if [[ "$default_alias" != "(objectpath '$collection',)" ]]; then
    printf '%s\n' 'The disposable Secret Service default collection is missing.' >&2
    cat "$HOME/keyring.log" >&2
    exit 1
  fi
  locked=$(gdbus call --session --dest org.freedesktop.secrets --object-path "$collection" \
    --method org.freedesktop.DBus.Properties.Get org.freedesktop.Secret.Collection Locked)
  if [[ "$locked" != '(<false>,)' ]]; then
    printf '%s\n' 'The disposable Secret Service default collection is locked.' >&2
    exit 1
  fi
  "$2" > "$HOME/desktop.log" 2>&1 &
  desktop_pid=$!
  trap 'kill "$desktop_pid" "$keyring_pid" 2>/dev/null || true; wait "$desktop_pid" 2>/dev/null || true' EXIT
  if ! timeout 35s xdotool search --sync --onlyvisible --name '^Contact Hub$' >/dev/null; then
    cat "$HOME/desktop.log" >&2
    exit 1
  fi
  kill -0 "$desktop_pid"
  test -s "$CH_DATA_DIR/hub.db"
  exit
fi

recipe=$(realpath -- "${BASH_SOURCE[0]}")
image=$(realpath -- "$1")
report=$(realpath -- "$2")
rust_artifact=$(realpath -- "$3")
work=$(mktemp -d -t ch-appimage-smoke-XXXXXXXX)
trap 'chmod -R u+w "$work/squashfs-root" 2>/dev/null || true; rm -rf -- "$work"' EXIT
umask 077
export HOME="$work/home" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data"
export XDG_CACHE_HOME="$work/cache" XDG_STATE_HOME="$work/state" XDG_RUNTIME_DIR="$work/runtime"
export CH_DATA_DIR="$work/contact-hub-ng" TMPDIR="$work/tmp"
export PYTHONHOME="$work/host-python" PYTHONPATH="$work/host-python"
mkdir -- "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$XDG_STATE_HOME" \
  "$XDG_RUNTIME_DIR" "$CH_DATA_DIR" "$TMPDIR" "$work/forbidden-bin"
for executable in python python3 uv; do
  printf '#!/bin/sh\nprintf "%%s\\n" "$0" >> "$HOME/host-tool-used"\nexit 99\n' \
    > "$work/forbidden-bin/$executable"
  chmod 700 "$work/forbidden-bin/$executable"
done
export PATH="$work/forbidden-bin:/usr/bin:/bin"

cd -- "$work"
APPIMAGE_EXTRACT_AND_RUN=1 "$image" --help | grep '^Usage: contact-hub ' >/dev/null
"$image" --appimage-extract > /dev/null
appdir="$work/squashfs-root"
chmod -R a-w "$appdir"
before=$(find "$appdir" -printf '%P\0' | sort -z | sha256sum)
"$appdir/python/bin/python3.13" -IBS "${recipe%/*}/smoke_plugins.py" "$appdir" "$report" "$rust_artifact"
"$appdir/bin/ch" --help | grep '^Usage: ch ' >/dev/null
dbus-run-session -- xvfb-run -a /bin/bash "$recipe" --desktop "$appdir/AppRun"
test ! -e "$HOME/host-tool-used"
test ! -e "$XDG_DATA_HOME/contact-hub"
test ! -e "$XDG_DATA_HOME/contact-hub-ng"
test "$before" = "$(find "$appdir" -printf '%P\0' | sort -z | sha256sum)"
printf '%s\n' 'AppImage smoke passed with verified binaries, bundled plugins and a disposable desktop profile.'
