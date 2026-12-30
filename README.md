# wadi-ui

A library for user interfaces in Rust, for Linux with Wayland. A notes app and a desktop shell are equal users
of it.

![A notes app with text in Arabic, English and Chinese](docs/notes.png)

```rust,no_run
use wadi_ui::{App, Look, Theme, WindowOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let app = App::new();
    let count = app.signal(0);
    let window = app.open(&WindowOptions::new("Clicks", (300, 200)))?;
    window.build(&Theme::light_or_dark(&app, Look::light(), Look::dark()), |ui| {
        ui.column().padding(20).gap(8).children(|ui| {
            ui.label(count.map(|n| format!("{n} clicks"))).font_size(20);
            ui.button("More").on_click(count.updater(|n| *n += 1));
        });
    })?;
    Ok(app.run()?)
}
```

- **It sleeps.** When nothing changes, the program does not wake up at all. The tests check this.
- **It draws only what changed,** with exactly the pixels of a complete drawing.
- **It knows every script:** Arabic, Chinese, emoji, input methods, and accents that are typed before their letter.
- **It has** buttons, switches, sliders, fields, menus, dialogs, tooltips, long lists, pictures, motion, the clipboard,
  dragging, and screen readers.

It is written for Wayland only. There is no X11, Windows or macOS.

## Start

[A first app](docs/guide.md) builds a list of tasks in five steps. To see more, try the examples:

```sh
cargo run --release --example notes
cargo run --release --example list
```

You need Rust 1.101 and the development files of `libxkbcommon`.

## State

Version 0.1 is not released yet. The [roadmap](docs/roadmap.md) says what works, what is
known to be missing, and what has to happen before a release.

| Read | For |
| --- | --- |
| [guide.md](docs/guide.md) | A first app |
| [ui-model.md](docs/ui-model.md) | How it updates and draws |
| [architecture.md](docs/architecture.md) | What belongs here, and what does not |
| [performance.md](docs/performance.md) | Measurements |
| [AGENTS.md](AGENTS.md) | Working on wadi-ui |

## Licence

You may use wadi-ui under the [MIT licence](LICENSE-MIT) or the [Apache licence 2.0](LICENSE-APACHE), whichever you
prefer. The fonts in `tests/fonts` are only for tests, and have [their own licence](tests/fonts/OFL.txt).

Whatever you contribute on purpose, as the Apache licence defines it, comes under both licences too, without further
conditions.
