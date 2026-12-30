#!/usr/bin/env bash
# Reads and uses the notes app like a screen reader does. The compositor is a hidden Sway, and D-Bus and the
# accessibility service run in a session of their own. It never touches the desktop of the user.
#
# Needs sway, dbus-run-session, at-spi2-core, and python3 with gi.
set -euo pipefail
cd "$(dirname "$0")/.."

build=(cargo build --profile checks --locked --package wadi-ui --features accessibility --example notes)
"${build[@]}"
program=$("${build[@]}" --message-format=json 2>/dev/null |
    python3 -c 'import json, sys
found = [json.loads(line).get("executable") for line in sys.stdin]
print(next(program for program in found if program))')
reader=$PWD/scripts/read-screen.py
work=$(mktemp -d)
trap 'kill "$compositor" 2>/dev/null; rm -rf "$work"' EXIT

export XDG_RUNTIME_DIR=$work/runtime XDG_CONFIG_HOME=$work/config HOME=$work GSETTINGS_BACKEND=memory
mkdir -m 700 "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME"
unset WAYLAND_DISPLAY DISPLAY SWAYSOCK HYPRLAND_INSTANCE_SIGNATURE DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS
# The other implementation needs systemd.
export ATSPI_DBUS_IMPLEMENTATION=dbus-daemon
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_HEADLESS_OUTPUTS=1
echo 'output * mode 1280x720@60Hz' >"$work/settings"
sway -c "$work/settings" 2>"$work/log" &
compositor=$!
for _ in $(seq 100); do
    WAYLAND_DISPLAY=$(find "$XDG_RUNTIME_DIR" -name 'wayland-*' ! -name '*.lock' -printf %f)
    [[ -n $WAYLAND_DISPLAY ]] && break
    sleep 0.1
done
export WAYLAND_DISPLAY
code=0
timeout 120 dbus-run-session -- python3 "$reader" "$program" 2>"$work/errors" || code=$?
# The library in Python does not know every message of `accesskit`, and says so.
grep -vE '^$|^dbus-daemon|atspi-WARNING|xdg-desktop-portal|^SpiRegistry|^A connection to the bus' "$work/errors" >&2 || true
exit "$code"
