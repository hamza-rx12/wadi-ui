#!/usr/bin/env bash
# Fails when a crate crosses a boundary of docs/architecture.md:
#
# 1. The core depends on a crate that is not on its list, on a window system or on a painter.
# 2. Any crate depends on Lua or the shell, or on D-Bus for anything but screen readers.
# 3. A crate for the GPU is there without the feature `gpu`, or one for screen readers without `accessibility`.
# 4. A type of another library shows in the public API of a crate.
set -euo pipefail
cd "$(dirname "$0")/.."

# Everything the core may use directly. A new entry is a decision about the core.
core_may_use='wadi-ui-core|taffy|parley|fontique|skrifa|icu_segmenter'
# These must not come in through others either.
window_systems='wayland-|smithay|calloop|xkbcommon|winit|x11|xcb|raw-window-handle'
painters='vello|wgpu|glow|ash'
application='mlua|luajit|lua-src|rlua|dbus|wadi-shell|wadi-layer-shell'
# `accesskit_unix` brings them along.
readers='accesskit|atspi|zbus|zvariant'
failed=0

# Every dependency of a crate: normal, build and dev, for all features and platforms.
dependencies() {
    cargo tree --locked --package "$1" --edges all --target all --all-features \
        --prefix none --format '{p}' | cut -d ' ' -f 1 | sort -u
}

refuse() { # crate, dependencies, forbidden names, reason
    local found
    if found=$(grep -E "^($3)" <<<"$2"); then
        echo "$1 $4:" $found
        failed=1
    fi
}

crates=$(find crates -mindepth 2 -maxdepth 2 -name Cargo.toml -printf '%h\n' | xargs -n 1 basename | sort)
for crate in $crates; do
    list=$(dependencies "$crate")
    refuse "$crate" "$list" "$application" 'depends on something that belongs to applications'
    if [[ $crate != wadi-ui ]]; then
        refuse "$crate" "$list" "$readers" 'depends on something for screen readers'
    elif others=$(cargo tree --locked --package wadi-ui --edges normal,build --all-features --target all \
        --invert zbus --depth 1 --prefix none --format '{p}' | cut -d ' ' -f 1 | sort -u |
        grep -vE '^(accesskit_unix|atspi.*|zbus.*)$'); then
        echo "$crate uses D-Bus for something else:" $others
        failed=1
    fi
    if [[ $crate == wadi-ui-core ]]; then
        direct=$(cargo tree --locked --package "$crate" --edges normal,build --target all \
            --all-features --depth 1 --prefix none --format '{p}' | cut -d ' ' -f 1 | sort -u)
        if others=$(grep -vxE "$core_may_use" <<<"$direct"); then
            echo "$crate depends on something that is not on its list:" $others
            failed=1
        fi
        refuse "$crate" "$list" "$window_systems" 'depends on a window system'
        refuse "$crate" "$list" "$painters" 'depends on a painter'
    fi
done

# What applications without the features `gpu` and `accessibility` compile.
list=$(cargo tree --locked --package wadi-ui --edges normal,build --prefix none --format '{p}' |
    cut -d ' ' -f 1 | sort -u)
refuse wadi-ui "$list" 'vello_gpu|wgpu|ash|naga' 'needs a crate for the GPU without the feature'
refuse wadi-ui "$list" "$readers" 'needs a crate for screen readers without the feature'

if ((failed)); then
    exit 1
fi

# Only rustdoc knows every type in the public API. Its JSON output is not stable yet, which
# is what RUSTC_BOOTSTRAP is for. Nothing that we ship is built this way.
for crate in $crates; do
    RUSTC_BOOTSTRAP=1 cargo rustdoc --quiet --locked --package "$crate" --lib --all-features \
        --target-dir target/boundaries -- -Z unstable-options --output-format json
    python3 scripts/public-api.py "target/boundaries/doc/${crate//-/_}.json" || failed=1
done

if ((failed)); then
    exit 1
fi
echo "boundaries hold for" $crates
