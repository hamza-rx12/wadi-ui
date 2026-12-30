#!/usr/bin/env bash
# Random use of everything in one program, in a hidden Sway with D-Bus and the accessibility service of its own. It
# never touches the desktop of the user. Every round prints a line, so stopping it early loses nothing.
#
# Needs sway, dbus-run-session, at-spi2-core, gdbus, xkbcli, and python3 with gi.
# Usage: soak.sh [HOURS] [FEATURES], such as: soak.sh 2 accessibility,gpu
set -euo pipefail
cd "$(dirname "$0")/.."

export WADI_UI_HOURS=${1:-1}
build=(cargo test --profile checks --locked --package wadi-ui --features "${2:-accessibility}" --test soak --no-run)
"${build[@]}"
program=$("${build[@]}" --message-format=json 2>/dev/null |
    python3 -c 'import json, sys
found = [json.loads(line) for line in sys.stdin]
print(next(one["executable"] for one in found if one.get("target", {}).get("name") == "soak"))')
work=$(mktemp -d)
trap 'kill "$WADI_UI_COMPOSITOR_PID" 2>/dev/null; rm -rf "$work"' EXIT

export XDG_RUNTIME_DIR=$work/runtime XDG_CONFIG_HOME=$work/config HOME=$work GSETTINGS_BACKEND=memory
mkdir -m 700 "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME"
unset WAYLAND_DISPLAY DISPLAY SWAYSOCK HYPRLAND_INSTANCE_SIGNATURE DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS
# The other implementation needs systemd.
export ATSPI_DBUS_IMPLEMENTATION=dbus-daemon WADI_UI_PRIVATE_SESSION=sway
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_HEADLESS_OUTPUTS=2
cat >"$work/settings" <<'END'
output * mode 1280x720@60Hz bg #203040 solid_color
output HEADLESS-1 position 0 0
output HEADLESS-2 position 1280 0
for_window [app_id="wadi-ui.test"] floating enable
END
sway -c "$work/settings" 2>"$work/log" &
export WADI_UI_COMPOSITOR_PID=$!
for _ in $(seq 100); do
    WAYLAND_DISPLAY=$(find "$XDG_RUNTIME_DIR" -name 'wayland-*' ! -name '*.lock' -printf %f)
    SWAYSOCK=$(find "$XDG_RUNTIME_DIR" -name 'sway-ipc*')
    [[ -n $WAYLAND_DISPLAY && -n $SWAYSOCK ]] && break
    sleep 0.1
done
export WAYLAND_DISPLAY SWAYSOCK
dbus-run-session -- "$program" --ignored --nocapture
