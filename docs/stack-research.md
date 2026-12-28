# wadi-ui: stack research

This covers technology and measurements. Which project owns what is in [architecture.md](architecture.md).

28 December 2026. Three kinds of statement are kept apart here:

- **Measured**: I ran it on this machine. See "How it was measured" at the end.
- **Reported**: someone else's claim, with a link.
- **Judgement**: my reasoning, not backed by a number.

## Recommendation

A retained UI library in Rust, assembled from focused crates rather than built on a full toolkit.

| Layer | Choice | Basis |
|---|---|---|
| Default drawing | `vello_cpu` into shared memory | Measured |
| Drawing moving pictures | `vello_gpu` on Vulkan, created on demand and destroyed afterwards | Measured |
| Text | `parley` | Measured |
| Layout | `taffy` | Measured |
| UI model | Own retained tree with damage per element | Judgement |
| Event loop | One blocking loop, `calloop` | Judgement |
| Wayland | A separate backend crate on `wayland-client` and `smithay-client-toolkit`. Panels are an add-on outside wadi-ui | Extension point prototyped, the rest judgement |
| D-Bus (in wadi-shell) | `zbus` | Measured footprint only |
| Lua (in wadi-shell) | Lua 5.5 through `mlua` | Measured |

## Drawing

### Power (measured)

Median of 5 interleaved rounds. "Over idle" is the whole processor package, including the test compositor.

| Scene | Power over idle | Client CPU |
|---|---|---|
| Bar, 1 update/s, CPU | -0.01 W | 1.0 ms/s |
| Bar, 1 update/s, GPU | -0.04 W | 1.0 ms/s |
| Bar, 60 fps, CPU | -0.19 W | 44 ms/s |
| Bar, 60 fps, GPU | -0.17 W | 24 ms/s |
| Picker, 60 fps, CPU, 1 thread | +3.08 W | 758 ms/s |
| Picker, 60 fps, CPU, 4 workers | +3.87 W | 1024 ms/s |
| Picker, 60 fps, GPU | +0.49 W | 29 ms/s |

Bar results are below what the sensor can resolve (idle alone varied by 0.19 W), so CPU and GPU are a tie there.
For the picker, the CPU needs 6 to 8 times more extra power. The CPU bar draws real text; the GPU bar draws only 60 boxes.

### CPU renderers (measured)

2880x800 picker with 15 slanted 1200x760 images, bilinear. Median per frame.

| Renderer | Normal build | Built for AVX2 |
|---|---|---|
| `vello_cpu`, 1 thread | 10.9 ms | 11.3 ms |
| `vello_cpu`, 4 workers | 3.2 ms | 3.1 ms |
| Own loop, 1 thread | 30.4 ms | 7.9 ms |
| Own loop, 4 threads | 7.7 ms | 2.4 ms |
| `tiny-skia`, 1 thread | 77.5 ms | 49.7 ms |

`vello_cpu` is already fast without special build flags. For a bar, all three take at most 0.06 ms, so speed does not decide it there.
CPU drawing reached 60 fps on the picker, so it is a working fallback when there is no GPU.

### GPU routes (measured, AMD driver only)

Private process memory in MiB. The first column is the first use in a process.

| Route | Picker open | After closing | CPU per frame |
|---|---|---|---|
| Raw GLES | 16.7 | 4.3, grew to 11.3 over 20 cycles | 0.05 ms at 60 fps |
| `wgpu`, Vulkan | 24.6 | 11.7, flat over 2 cycles | 0.06 ms |
| `wgpu`, GL | 27.4 | 15.9, then 17.9 | 0.19 ms |
| `vello_gpu`, Vulkan | 21 to 32 | 12.7 to 13.6, flat over 2 cycles | 0.59 ms |
| `vello_gpu`, GL | 58.4 | 24.1, then 24.9 | 0.70 ms |

Raw Vulkan device only, nothing drawn: 3.1 to 3.9 after closing, flat over 3 cycles.

- **GPU memory comes back only when the context is destroyed.** In the GLES test, freeing the images left 146 MiB allocated; destroying the context brought it to 0. `vello_gpu` was measured later, see [ui-model.md](ui-model.md).
- **Opening `vello_gpu` takes about 60 ms** before image uploads, and took about 170 ms the very first time.
- **Installed NVIDIA drivers slow this down.** Creating a Vulkan instance took 190 to 320 ms with every driver visible, and 2 to 15 ms with only the Radeon one. The library should pick the compositor's GPU instead of loading every driver.

### Why the Vello pair

`vello_cpu` 0.5 and `vello_gpu` 0.5 are released together and use the same `vello_common` and glyph crates. The drawing calls are almost the same, so widgets are written once. Images are the main difference: pixels for the CPU, textures for the GPU.

Raw GLES is about 5 MiB smaller while open, but we would write and maintain a second renderer with its own text, clipping and shadows.

**Main risk:** Vello is before 1.0 and its API still changes between releases. Keep it behind a small drawing interface of our own and pin versions.

## Existing toolkits (measured)

The same minimal bar with three labels and a clock that updates every second. "Wakeups" are context switches per second.

| Bar | PSS MiB | Private MiB | GPU MiB | Threads | Wakeups/s |
|---|---|---|---|---|---|
| **Prototype: `vello_cpu` + `parley`** | **6.0** | **5.5** | **0** | **1** | **1.0** |
| Slint, software | 11.4 | 10.4 | 0 | 3 | 7.0 |
| GTK4, cairo | 18.6 | 15.8 | 0 | 5 | 2.0 |
| Prototype: GLES, boxes only | 21.5 | 16.1 | 23.8 | 10 | 3.3 |
| GTK4, default | 29.3 | 25.3 | 3.3 | 10 | 2.8 |
| iced, wgpu | 31.1 | 26.9 | 44.5 | 38 | 10.8 |
| Slint, femtovg | 35.6 | 29.5 | 35.8 | 13 | 12.5 |
| GPUI, wgpu | 39.2 | 35.2 | 49.7 | 41 | 10.5 |
| Quickshell | 57.5 | 33.7 | 46.1 | 19 | 18.8 |

The prototype has no widget tree, layout, input, Lua or D-Bus, so the finished library will use more. The toolkits already include most of that.

For scale, the full Omarchy shell running on this machine (Quickshell) uses 275 MiB PSS.

| Toolkit | Why not |
|---|---|
| Slint | Closest on memory. No panel support of its own, so it was tested as a normal window. Its own markup language and licence terms |
| GTK4 | Mature and has accessibility. Limited control over drawing; styling through CSS |
| Quickshell / Qt | Fastest way to a finished shell. Highest memory here, and QML instead of Lua |
| iced | Panel support is a separate crate, and it did not compile until I patched a dependency |
| GPUI | Has panel support. Needed unstable compiler features on Rust 1.97.1, and pulls in about 630 crates |

Reported: [Noctalia v5](https://raw.githubusercontent.com/noctalia-dev/noctalia/main/ARCHITECTURE.md) replaced its Qt stack with its own C++ code on Wayland and OpenGL ES, with its own layout, one poll loop and Luau. [One user](https://reddthat.com/comment/28961869) saw about 54 MiB. It is evidence that this kind of design works for a complete shell.

## Text (measured)

| | `parley` | `cosmic-text` |
|---|---|---|
| Startup | 31.8 ms | 10.0 ms |
| Short label | 5.8 us | 8.2 us |
| Arabic + CJK + emoji label | 22.9 us | 61.5 us |
| Memory after both labels | about 8 MiB | about 5 MiB |

`parley` is slower to start and larger with mixed scripts. I still prefer it because it uses the same font types as Vello, so there is one glyph path. Startup happens once per session. Shaped labels should be cached.

## Layout (measured)

`taffy`: 0.11 ms for 100 elements, 1.5 ms for 2000, and 0.02 ms when one label changes among 100. That is fast enough that writing our own would not pay off. It covers flexbox and grid.

## Lua (measured)

| | Lua 5.5 | LuaJIT 2.1 | Luau |
|---|---|---|---|
| Load a config of 1219 values | 0.86 ms | 0.99 ms | 1.01 ms |
| Clock callback | 1.0 us | 0.8 us | 1.4 us |
| Filter 500 apps | 0.12 ms | 0.12 ms | 0.13 ms |
| Lua heap | 122 KiB | 122 KiB | 624 KiB |

[A study](https://arxiv.org/html/2601.16670v2) reports LuaJIT using about 7 times less energy, but on heavy computation. Shell callbacks are too short for that to show. Lua 5.5 is also what Wadi uses, so users learn one language. Luau becomes interesting if wadi-shell ever runs untrusted plugins, because it is designed for sandboxing.

## D-Bus (measured)

`zbus` added 1.1 MiB and one thread for the session and system buses together. It belongs in wadi-shell.

## Consequences for the design

- **Lua describes, Rust draws.** Animations are declared once and run in Rust, so no Lua runs per frame.
- **The painter is chosen per surface.** The CPU draws, unless pictures keep moving over a large area. Later measurements in [ui-model.md](ui-model.md) showed that size alone is no reason to use the GPU.
- **Nothing runs when idle.** Frames are requested only while something changes.
- **One process fails together.** Losing the GPU must fall back to the CPU, and something outside must restart the shell. A graphics driver crash still takes it down.

## Running wadi-shell on any window manager

Reported support for the panel protocol (`wlr-layer-shell`): [KWin, COSMIC, Hyprland, niri, Sway, labwc, Wayfire and Muffin](https://github.com/narrowstacks/deep-field/issues/286). [GNOME's Mutter does not have it](https://gitlab.gnome.org/GNOME/mutter/-/work_items/973), so the shell cannot run on GNOME. Ordinary wadi-ui windows do not need that protocol.

Blur (`ext-background-effect-v1`) is reported for [KWin 6.7 and COSMIC](https://github.com/ghostty-org/ghostty/discussions/13378) and [niri](https://github.com/zed-industries/zed/pull/59842). I found nothing on Hyprland. Every such protocol must be optional, and themes must look right without blur.

## Not covered

- Only one machine with AMD graphics. No NVIDIA or Intel, and no real display: power excludes the screen.
- 60 Hz only. The panel here can do 120 Hz.
- `vello_gpu` was measured later, for power and GPU memory. See [ui-model.md](ui-model.md).
- Not benchmarked: Skia, Blend2D, Cairo directly, egui, Xilem, hyprtoolkit, Clay. Blend2D is [reported](https://linebender.org/blog/tmil-19/) as the fastest CPU renderer, with `vello_cpu` often second; it is C++.
- `calloop`, `smithay-client-toolkit` and the tree design are judgement, not measurements.
- Memory per extra bar or monitor was not measured.

## How it was measured

AMD Ryzen AI 9 HX 370, Radeon 890M, Mesa 26.3.1, Rust 1.97.1, power profile "quiet". Clients ran in a private headless Sway at 2880x1800, never on the desktop. Bars were 2880x51 physical pixels, except Slint, whose window came out about 80 pixels high. The bar and GPU tests loaded only the Mesa drivers unless stated. Memory comes from `smaps_rollup`, GPU memory from `fdinfo`, and power from the graphics driver's package sensor. Screenshots confirmed what most clients drew.
