#!/bin/bash
# private headless Sway: never touches the user's display. usage: session.sh SCALE cmd...
export XDG_RUNTIME_DIR=$(mktemp -d); chmod 700 $XDG_RUNTIME_DIR
unset WAYLAND_DISPLAY DISPLAY HYPRLAND_INSTANCE_SIGNATURE SWAYSOCK DBUS_SESSION_BUS_ADDRESS
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=gles2 WLR_RENDER_DRM_DEVICE=/dev/dri/renderD128
s=$1; shift
printf 'output HEADLESS-1 mode 2880x1800@60Hz scale %s\noutput HEADLESS-1 bg #203040 solid_color\n' "$s" > $XDG_RUNTIME_DIR/c
sway -c $XDG_RUNTIME_DIR/c >$XDG_RUNTIME_DIR/log 2>&1 & sw=$!
for i in $(seq 50); do export WAYLAND_DISPLAY=$(ls $XDG_RUNTIME_DIR | grep -m1 -E '^wayland-[0-9]+$'); [ -n "$WAYLAND_DISPLAY" ] && break; sleep .1; done
"$@"; r=$?
kill $sw; wait $sw 2>/dev/null; rm -rf "$XDG_RUNTIME_DIR"; exit $r
