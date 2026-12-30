# Boundaries between wadi-ui and wadi-shell

28 December 2026. Agreed, for Linux and Wayland only. How the library updates and draws is in [ui-model.md](ui-model.md). Numbers and sources are in [stack-research.md](stack-research.md).

- **wadi-ui** is a general-purpose UI library in Rust. A notes app and a desktop shell are equal users of it.
- **wadi-shell** is one application built on it, with no special access.

## How to decide where something belongs

1. Would a notes app or a settings window plausibly need it? Then it can go in wadi-ui.
2. Does it name a bar, launcher, workspace, compositor or Lua? Then it goes in wadi-shell.
3. Is it generic, but only some apps need it? Then it is optional in wadi-ui, and apps that skip it pay nothing.
4. wadi-ui provides mechanisms. The application sets policy.

## Who owns what

| Area | wadi-ui | wadi-shell |
|---|---|---|
| Drawing | CPU and GPU painters, clipping, shadows, transforms | Which surfaces should prefer the GPU |
| Layout | Flexbox, grid, scrolling, long lists | Where bars and widgets sit on screen |
| Text | Shaping, font fallback, editing, input methods | Search ranking in the launcher |
| Elements | Box, text, image, button, switch, text field, slider, list, menu | Clock, tray, workspace list, wallpaper picker |
| Animation | Timing, springs, interruption | Which things animate, and how |
| Images | Decoding at a target size, memory cache with a limit | Wallpaper folders, thumbnails on disk, icon themes |
| Style | Style values and a neutral default look | Themes, and reading them from Lua |
| Windows | Windows, dialogs, popups, clipboard, drag and drop, title bars | Panels, lock screen, desktop surfaces |
| Events | Input, focus, timers, messages from other threads | D-Bus, battery, network, audio, notifications |
| Accessibility | Roles and names on every element, link to the system | Meaningful names for its components |
| Scripting | Nothing | The Lua runtime, API and config reload |
| Compositors | Nothing | Workspaces, window lists, Wadi / Hyprland / Sway specifics |

## Crates

```
wadi-ui repository
  wadi-ui           what applications use: App, windows, elements, the headless backend
  wadi-ui-core      tree, layout, text, input, focus, animation, damage. No window system
  wadi-ui-render    CPU painter; GPU painter behind the `gpu` feature
  wadi-ui-wayland   the Wayland backend

wadi-shell repository
  wadi-layer-shell  panels as an add-on. Depends on wadi-ui-wayland, not on the shell
  wadi-shell        Lua, components, themes, D-Bus, compositor adapters
```

Dependencies point one way, from the shell repository to the library.

| Dependency | Belongs to |
|---|---|
| `taffy`, `parley` with its `fontique`, `skrifa` and `icu_segmenter` | `wadi-ui-core` |
| `vello_cpu` with its `glifo` and `skrifa`; `vello_gpu` and `wgpu` when `gpu` is on | `wadi-ui-render` |
| `wayland-client`, `wayland-protocols`, `smithay-client-toolkit`, `xkbcommon` | `wadi-ui-wayland` |
| `rustix`, for waiting on files and timers | `wadi-ui`, and `wadi-ui-wayland` for the pipes of the clipboard |
| `accesskit` and `accesskit_unix`, when `accessibility` is on | `wadi-ui` |
| `wayland-protocols-wlr` | `wadi-layer-shell` |
| `mlua`, `zbus` | `wadi-shell` |

Vello, `smithay-client-toolkit` and `rustix` stay out of the public API, so replacing one does not break applications. `calloop` was planned here too, but one call of `poll` was enough, see [roadmap.md](roadmap.md).

`smithay-client-toolkit` always compiles the panel protocols, even for apps that never use them. That is acceptable as a hidden detail. Our own API must not expose them.

## Backends

The core never talks to a window system. It receives input, size, scale and the current time. It returns what to draw, which areas changed, and when it next needs to wake up.

- **Wayland** is the first real backend.
- **Headless** exists from the first day. It draws into memory, runs the tests, and proves the core does not depend on Wayland.
- **Others** are not planned.

Backends differ, so optional abilities such as blur are asked for and may be refused.

## How panels work without wadi-ui knowing about them

`wadi-ui-wayland` has one extension point: other code may give a surface its role. The library still handles its size, scale, input, drawing and popups.

```rust
pub trait SurfaceRole {
    fn attach(&mut self, connection: &Connection, surface: &WlSurface) -> Result<(), Box<dyn Error>>;
    fn dispatch(&mut self) -> Result<Vec<RoleEvent>, Box<dyn Error>>; // new size, or closed
    fn adopt_popup(&mut self, popup: &XdgPopup) -> Result<(), Box<dyn Error>>; // for menus
}
```

These are the only types of another library in the public API. `XdgPopup` is from `wayland-protocols`, and a role needs it to tell the compositor whose menu it is. A role that has no popups leaves this function out, and menus then do not open. An application opens such a surface with `App::open_with_role` and gets a `Window`.

`wadi-layer-shell` implements it for panels. A lock screen could use the same route, but that is untested.

**Tested** with a small prototype in headless Sway:

| | Plain app | Shell-like app |
|---|---|---|
| Showed | Window with a popup | Panel, popup from the panel, and a normal window |
| Panel crate among its dependencies | No | Yes |
| Panel protocol names in the binary | 0 | 4 |
| Wakeups in 4 idle seconds | 0 | 0 |
| Threads | 1 | 1 |

The prototype talks to `wayland-client` directly and draws flat colours. It does not cover GPU drawing on a panel, or a monitor being unplugged.

## Sharing resources without breaking the boundary

An application creates one `App`. It owns the state, fonts, glyphs, image cache, GPU device, Wayland connection and event loop, and every window opened from it shares them. wadi-shell gets its sharing by being an app with many windows, not through a special mode.

There are no global variables, so tests can run several `App`s side by side.

Where an application and the shell want different behaviour, it is a setting:

- **GPU:** never, when needed (released after a delay), or always, for each window. The shell uses "when needed". It is behind the feature `gpu`.
- **Image cache:** a memory limit chosen by the application.

## Lua

wadi-ui does not know that Lua exists. It only needs to be friendly to runtime-built interfaces, which visual editors and plugins need too: elements can be created, changed and removed at any time through handles.

wadi-shell maps Lua names to those handles and Lua functions to Rust callbacks. Animations are declared once and run in Rust. A Lua error disables its component, not the shell.

## Outside events

An application can send messages to the UI thread from any thread, set timers, and on Unix watch a file descriptor. That is enough for D-Bus, and wadi-ui imposes no async runtime.

There are two exceptions, because every ordinary app needs them and desktops offer them only on D-Bus:

- **What the desktop prefers:** light or dark, more contrast, less motion. A small reader of our own asks for these settings and hears when they change, behind the feature `desktop`, without a crate or a thread. An application that does not ask has no connection to D-Bus. The first setting was agreed on 30 December 2026. The other two came with U14.
- **Screen readers,** behind the feature `accessibility`. The same small reader asks whether somebody listens. Only then does `accesskit_unix` start, with `zbus` and a thread.

## What being general-purpose adds

- **Title bars.** GNOME [does not draw them for apps](https://discourse.gnome.org/t/proper-way-to-render-window-decorations-on-wayland-for-non-gtk-apps/6734), so wadi-ui must. Since U13, `Theme::frame` does, and only where the compositor does not.
- **Text editing, input methods, clipboard, drag and drop.** All exist since U13b.
  `parley` has a plain text editor, but only its shaped lines are used, see
  [roadmap.md](roadmap.md#decisions-in-u11).
- **Accessibility.** Every element has had a role from the start, because adding this later means changing every widget. The core describes a window without knowing for whom. The link to the system came with U14 and is optional, see [ui-model.md](ui-model.md#screen-readers-and-other-help).
- **Ordinary windows on GNOME work.** Only the shell is ruled out there, because GNOME lacks the panel protocol.

## Keeping the boundary real

1. An example desktop app lives in the wadi-ui repository and must keep working.
2. Automatic checks: the core builds without Wayland, and no wadi-ui crate depends on `mlua`, the shell, or `wadi-layer-shell`.
3. wadi-shell uses only the public API. If something is missing, it is added as a general feature or stays in the shell.
4. Nothing enters wadi-ui until the example app or the shell really needs it. "General-purpose" does not mean building for imaginary users.
