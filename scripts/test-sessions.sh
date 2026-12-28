#!/usr/bin/env bash
# Opens windows on real compositors: Sway, and River with Wadi. Each runs hidden, in a session of
# its own with its own settings, and never touches the desktop of the user.
#
# Needs sway, river, wadi, grim, jq, python3, wtype and xkbcli. Usage: test-sessions.sh [sway] [wadi]
set -euo pipefail
cd "$(dirname "$0")/.."

cargo test --release --locked --test session --no-run
binary=$(cargo test --release --locked --test session --no-run --message-format=json 2>/dev/null |
    jq -r 'select(.executable != null and .target.name == "session") | .executable')
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

private() { # name
    export XDG_RUNTIME_DIR=$work/$1/runtime XDG_CONFIG_HOME=$work/$1/config HOME=$work/$1
    mkdir -p "$XDG_CONFIG_HOME"
    mkdir -m 700 "$XDG_RUNTIME_DIR"
    unset WAYLAND_DISPLAY DISPLAY SWAYSOCK HYPRLAND_INSTANCE_SIGNATURE DBUS_SESSION_BUS_ADDRESS
    export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WADI_UI_PRIVATE_SESSION=$1
}

check() { # process id of the compositor
    local code=0 _
    for _ in $(seq 100); do
        WAYLAND_DISPLAY=$(find "$XDG_RUNTIME_DIR" -name 'wayland-*' ! -name '*.lock' -printf %f)
        [[ -n $WAYLAND_DISPLAY ]] && break
        sleep 0.1
    done
    export WAYLAND_DISPLAY WADI_UI_COMPOSITOR_PID=$1
    sleep 1 # Until the window manager has set up everything.
    timeout 120 "$binary" --ignored --nocapture || code=$?
    kill "$1" 2>/dev/null || true
    wait "$1" 2>/dev/null || true
    return "$code"
}

in_sway() (
    private sway
    cat >"$work/sway/settings" <<'END'
output HEADLESS-1 mode 1280x720@60Hz bg #203040 solid_color
for_window [app_id="wadi-ui.test"] floating enable, border none
END
    sway -c "$work/sway/settings" 2>"$work/sway/log" &
    SWAYSOCK=$XDG_RUNTIME_DIR/sway-ipc.$(id -u).$!.sock
    export SWAYSOCK
    check $!
)

in_wadi() (
    private wadi
    cp -r /usr/share/wadi/setups/floating "$work/wadi/setup"
    river -no-xwayland -c "exec wadi --config $work/wadi/setup/init.lua" 2>"$work/wadi/log" &
    check $!
)

(($#)) || set -- sway wadi
declare -A running
for name in "$@"; do
    mkdir "$work/$name"
    "in_$name" >"$work/$name/output" 2>&1 &
    running[$name]=$!
done
failed=0
for name in "$@"; do
    if wait "${running[$name]}"; then
        printf 'ok %s\n' "$name"
        cat "$work/$name/output"
    else
        printf 'FAILED %s\n' "$name"
        cat "$work/$name/output"
        printf -- '--- log of the compositor\n'
        tail -20 "$work/$name/log"
        failed=1
    fi
done
exit "$failed"
