#!/usr/bin/env bash
# Opens windows on real compositors: Sway, River with Wadi, and the compositor of Wadi itself, which
# shows its screen in a window of a second Sway. Each runs hidden, in a session of its own with its
# own settings, and never touches the desktop of the user.
#
# Needs sway, river, wadi, grim, jq, python3 and xkbcli.
# Usage: test-sessions.sh [sway] [river] [wadi]
set -euo pipefail
cd "$(dirname "$0")/.."

cargo test --profile checks --locked --package wadi-ui --all-features --test session --no-run
binary=$(cargo test --profile checks --locked --package wadi-ui --all-features --test session --no-run \
    --message-format=json 2>/dev/null |
    jq -r 'select(.executable != null and .target.name == "session") | .executable')
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

private() { # name
    export XDG_RUNTIME_DIR=$work/$1/runtime XDG_CONFIG_HOME=$work/$1/config HOME=$work/$1
    mkdir -p "$XDG_CONFIG_HOME"
    mkdir -m 700 "$XDG_RUNTIME_DIR"
    unset WAYLAND_DISPLAY DISPLAY SWAYSOCK HYPRLAND_INSTANCE_SIGNATURE DBUS_SESSION_BUS_ADDRESS
    export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_HEADLESS_OUTPUTS=2 WADI_UI_PRIVATE_SESSION=$1
}

find_display() {
    local _
    for _ in $(seq 100); do
        WAYLAND_DISPLAY=$(find "$XDG_RUNTIME_DIR" -name 'wayland-*' ! -name '*.lock' -printf %f)
        [[ -n $WAYLAND_DISPLAY ]] && break
        sleep 0.1
    done
    export WAYLAND_DISPLAY
}

check() { # process id of the compositor
    local code=0
    export WADI_UI_COMPOSITOR_PID=$1
    sleep 1 # Until the window manager has set up everything.
    # The last one ends the compositor.
    timeout 120 "$binary" --ignored --nocapture --test-threads 1 || code=$?
    kill "$1" 2>/dev/null || true
    wait "$1" 2>/dev/null || true
    return "$code"
}

in_sway() (
    private sway
    cat >"$work/sway/settings" <<'END'
output * mode 1280x720@60Hz bg #203040 solid_color
output HEADLESS-1 position 0 0
output HEADLESS-2 position 1280 0
for_window [app_id="wadi-ui.test"] floating enable, border none
END
    sway -c "$work/sway/settings" 2>"$work/sway/log" &
    SWAYSOCK=$XDG_RUNTIME_DIR/sway-ipc.$(id -u).$!.sock
    export SWAYSOCK
    local compositor=$!
    find_display
    check "$compositor"
)

in_river() (
    private river
    cp -r /usr/share/wadi/setups/floating "$work/river/setup"
    river -no-xwayland -c "exec wadi --config $work/river/setup/init.lua" 2>"$work/river/log" &
    local compositor=$!
    find_display
    check "$compositor"
)

# The monitor, the pointer and the keyboard are those of the Sway around it.
in_wadi() (
    private wadi
    export WLR_RENDERER=pixman WLR_HEADLESS_OUTPUTS=1 LIBGL_ALWAYS_SOFTWARE=1
    cat >"$work/wadi/settings" <<'END'
output * mode 1280x720@60Hz bg #203040 solid_color
default_border none
END
    cp -r /usr/share/wadi/setups/floating "$work/wadi/setup"
    sway -c "$work/wadi/settings" 2>"$work/wadi/outer.log" &
    local outer=$!
    find_display
    export WADI_UI_SCREEN=$WAYLAND_DISPLAY
    /usr/lib/wadi/wadi-nested --config "$work/wadi/setup/init.lua" \
        >"$work/wadi/display" 2>"$work/wadi/log" &
    local compositor=$! _
    for _ in $(seq 100); do
        WAYLAND_DISPLAY=$(sed -n 's/^WAYLAND_DISPLAY=//p' "$work/wadi/display")
        [[ -n $WAYLAND_DISPLAY ]] && break
        sleep 0.1
    done
    local code=0
    check "$compositor" || code=$?
    kill "$outer" 2>/dev/null || true
    wait "$outer" 2>/dev/null || true
    return "$code"
)

(($#)) || set -- sway river wadi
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
