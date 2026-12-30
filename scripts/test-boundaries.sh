#!/usr/bin/env bash
# Shows that check-boundaries.sh fails when it should. Every case runs in a copy of its own,
# with empty crates that only have the name of a forbidden one.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

copy() { # case
    mkdir "$work/$1"
    cp -r Cargo.toml Cargo.lock rust-toolchain.toml crates tests scripts vendor "$work/$1/"
}

depend() { # case, crate, name of the new dependency, section
    local stub=$work/$1/stubs/$3
    mkdir -p "$stub/src"
    printf '[package]\nname = "%s"\nversion = "0.0.0"\nedition = "2024"\n' "$3" \
        >"$stub/Cargo.toml"
    echo 'pub struct Leak;' >"$stub/src/lib.rs"
    sed -i "/^\[$4\]/a $3 = { path = \"../../stubs/$3\" }" "$work/$1/crates/$2/Cargo.toml"
}

expect() { # case, what the script has to say
    local output code=0
    cd "$work/$1"
    # Brings the lock file up to date, so that it is not the reason to fail.
    cargo metadata --offline --format-version 1 >metadata.json
    output=$(scripts/check-boundaries.sh 2>&1) || code=$?
    if ((code == 0)) || ! grep -qF "$2" <<<"$output"; then
        printf 'FAILED %s: exit %s\n%s\n' "$1" "$code" "$output"
        return 1
    fi
    echo "ok $1"
}

copy painter-in-core
depend painter-in-core wadi-ui-core tiny-skia dependencies
copy window-system-in-core-tests
printf '\n[dev-dependencies]\n' >>"$work/window-system-in-core-tests/crates/wadi-ui-core/Cargo.toml"
depend window-system-in-core-tests wadi-ui-core wayland-client dev-dependencies
copy lua
depend lua wadi-ui mlua dependencies
copy gpu-without-feature
sed -i 's/^wgpu = { workspace = true, optional = true }/wgpu.workspace = true/; s/, "dep:wgpu"//' \
    "$work/gpu-without-feature/crates/wadi-ui-render/Cargo.toml"
copy reader-without-feature
sed -i 's/^accesskit_unix = { workspace = true, optional = true }/accesskit_unix.workspace = true/; s/, "dep:accesskit_unix"//' \
    "$work/reader-without-feature/crates/wadi-ui/Cargo.toml"
copy other-use-of-the-bus
depend other-use-of-the-bus wadi-ui notifier dependencies
printf '\n[dependencies]\nzbus = "5"\n' >>"$work/other-use-of-the-bus/stubs/notifier/Cargo.toml"
copy type-in-api
depend type-in-api wadi-ui-render hidden dependencies
echo 'pub fn leak() -> hidden::Leak { hidden::Leak }' \
    >>"$work/type-in-api/crates/wadi-ui-render/src/lib.rs"

pids=()
expect painter-in-core 'not on its list: tiny-skia' & pids+=($!)
expect window-system-in-core-tests 'depends on a window system: wayland-client' & pids+=($!)
expect lua 'belongs to applications: mlua' & pids+=($!)
expect gpu-without-feature 'for the GPU without the feature: ' & pids+=($!)
expect reader-without-feature 'for screen readers without the feature: ' & pids+=($!)
expect other-use-of-the-bus 'uses D-Bus for something else: notifier' & pids+=($!)
expect type-in-api 'wadi_ui_render shows hidden::Leak in its public API' & pids+=($!)
failed=0
for pid in "${pids[@]}"; do
    wait "$pid" || failed=1
done
exit "$failed"
