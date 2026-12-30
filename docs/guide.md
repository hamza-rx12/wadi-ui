# A first app

This builds a list of tasks in five steps. Each step is a whole program, so you can stop at any of them and try it.
You need to know a little Rust, and nothing about wadi-ui.

## 1. A window

You need a desktop with Wayland, Rust 1.101 or newer, and the development files of `libxkbcommon`. They are called
`libxkbcommon` on Arch, `libxkbcommon-dev` on Debian and Ubuntu, and `libxkbcommon-devel` on Fedora.

```sh
cargo new tasks
cd tasks
```

Add this to `Cargo.toml`. The path is where you have wadi-ui, which is not on crates.io yet.

```toml
[dependencies]
wadi-ui = { path = "../wadi-ui/crates/wadi-ui" }

# Optional: saves about 0.7 MB in memory, with our own copy of the crate that finds fonts.
[patch.crates-io]
fontique = { path = "../wadi-ui/vendor/fontique" }
```

And this is `src/main.rs`:

```rust,no_run
use std::error::Error;

use wadi_ui::{App, Look, Theme, WindowOptions};

fn main() -> Result<(), Box<dyn Error>> {
    let app = App::new();
    let theme = Theme::light_or_dark(&app, Look::light(), Look::dark());
    let window = app.open(&WindowOptions::new("Tasks", (320, 400)))?;
    window.build(&theme, |ui| {
        ui.column().padding(20).children(|ui| {
            ui.label("Hello").font_size(20);
        });
    })?;
    Ok(app.run()?)
}
```

`cargo run` shows a window with a word in it. Three things are in every app:

- **`App`** owns what all windows share, such as the fonts.
- **`Theme`** says what things look like. This one is light or dark, as the desktop prefers.
- **`build`** makes what is in the window. `ui.column()` is a box whose children are below each other, and `ui.row()`
  one whose children are side by side.

## 2. Something that changes

A `Signal` holds a value. Whatever shows the value follows it.

```rust,no_run
use std::error::Error;

use wadi_ui::{App, Look, Theme, WindowOptions};

fn main() -> Result<(), Box<dyn Error>> {
    let app = App::new();
    let theme = Theme::light_or_dark(&app, Look::light(), Look::dark());
    let window = app.open(&WindowOptions::new("Tasks", (320, 400)))?;
    let count = app.signal(0);
    window.build(&theme, |ui| {
        ui.column().padding(20).gap(12).children(|ui| {
            ui.label(count.map(|count| format!("{count} tasks")));
            ui.button("Add")
                .on_click(count.updater(|count| *count += 1));
        });
    })?;
    Ok(app.run()?)
}
```

`build` runs only once. After a click, only the text of that one label changes, and only its place is drawn again. So
there is no function that draws the whole window, and you never have to ask for a new picture.

## 3. A list

Each task gets a number, so that the list knows which row belongs to which task, also after another one is gone.

```rust,no_run
use std::error::Error;

use wadi_ui::{Align, App, KeyCode, Look, Signal, Theme, Ui, WindowOptions, clone};

#[derive(Clone, PartialEq)]
struct Task {
    id: usize,
    name: String,
}

/// The state of the app. A clone is the same state.
#[derive(Clone)]
struct Tasks {
    all: Signal<Vec<Task>>,
    /// What somebody is writing.
    name: Signal<String>,
    next: Signal<usize>,
}

impl Tasks {
    fn new(app: &App) -> Self {
        Self {
            all: app.signal(Vec::new()),
            name: app.signal(String::new()),
            next: app.signal(0),
        }
    }

    fn add(&self) {
        let name = self.name.get();
        if name.is_empty() {
            return;
        }
        let id = self.next.get();
        self.next.set(id + 1);
        self.all.update(|all| all.push(Task { id, name }));
        self.name.set(String::new());
    }

    fn remove(&self, id: usize) {
        self.all.update(|all| all.retain(|task| task.id != id));
    }
}

fn build(ui: &mut Ui<'_>, tasks: &Tasks) {
    ui.column().grow(1).padding(20).gap(12).children(|ui| {
        ui.label(tasks.all.map(|all| format!("{} tasks", all.len())));
        ui.row().gap(8).align(Align::Center).children(|ui| {
            ui.field("New task", &tasks.name, "What to do?")
                .grow(1)
                .on_key(KeyCode::Enter, clone!(tasks => move || tasks.add()))
                .focus();
            ui.button("Add")
                .on_click(clone!(tasks => move || tasks.add()));
        });
        let tasks = tasks.clone();
        ui.list(
            &tasks.all.clone(),
            |task| task.id,
            move |row, task| {
                let id = task.get().id;
                row.align(Align::Center).gap(8).children(|ui| {
                    ui.label(task.map(|task| task.name.clone())).grow(1);
                    ui.button("Done")
                        .on_click(clone!(tasks => move || tasks.remove(id)));
                });
            },
        );
    });
}

fn main() -> Result<(), Box<dyn Error>> {
    let app = App::new();
    let theme = Theme::light_or_dark(&app, Look::light(), Look::dark());
    let window = app.open(&WindowOptions::new("Tasks", (320, 400)))?;
    let tasks = Tasks::new(&app);
    window.build(&theme, |ui| build(ui, &tasks))?;
    Ok(app.run()?)
}
```

- **`field`** shows a signal and writes into it. So `add` can read what somebody wrote, and empty the field.
- **`list`** needs the items, what makes each one different, and how to build a row. It keeps the rows of all tasks
  that are still there.
- **`clone!`** gives a function its own handle of the state. Without it, you write `let tasks = tasks.clone();`
  before each one.
- `grow(1)` takes the room that is left, and `focus()` puts the cursor there from the start.

## 4. How it looks and moves

The rows get a background, and they come and go softly. In `build`, `list(ui, tasks);` replaces everything from
`let tasks = tasks.clone();` to the end of `ui.list(…)`. Then add this function and what it uses:

```rust,ignore
use std::time::Duration;

use wadi_ui::{Curve, Derived, Element, Motion, Property, States};
```

```rust,ignore
const QUICK: Motion = Motion::over(Duration::from_millis(180), Curve::EaseOut);

fn list(ui: &mut Ui<'_>, tasks: &Tasks) {
    let tasks = tasks.clone();
    let items = tasks.all.clone();
    let row = move |row: Element<'_>, task: &Derived<Task>| {
        let id = task.get().id;
        row.align(Align::Center)
            .gap(8)
            .padding((12, 6))
            .radius(8)
            .background(|look: &Look, states: States| match states.hovered {
                true => look.track,
                false => look.surface,
            })
            .come_and_go(Property::Opacity, 0.0, QUICK)
            .animate_place(QUICK)
            .children(|ui| {
                ui.label(task.map(|task| task.name.clone())).grow(1);
                ui.button("Done")
                    .on_click(clone!(tasks => move || tasks.remove(id)));
            });
    };
    ui.list(&items, |task| task.id, row).name("Tasks").gap(4);
}
```

- A function of the look, such as `|look: &Look| look.track`, is a colour that follows light and dark. With
  `States` it also follows what somebody does with the element.
- `come_and_go` says how a row is before it is there and after it is gone, and `animate_place` lets the others glide
  to where they belong. Afterwards nothing runs, and the app sleeps.
- If there can be thousands of rows, use `ui.long_list` instead. It builds only what can be seen, and scrolls.

## 5. A test

`Headless` is a window without a window. This goes to the end of `src/main.rs`, and `cargo test` runs it:

```rust,ignore
#[cfg(test)]
mod tests {
    use super::*;
    use wadi_ui::{Headless, Input, Key, Viewport};

    #[test]
    fn enter_adds_a_task() -> Result<(), Box<dyn std::error::Error>> {
        let app = App::new();
        let tasks = Tasks::new(&app);
        let mut page = Headless::new(&app, Viewport::new(320, 400, 1.0)?);
        page.build(&Theme::default(), |ui| build(ui, &tasks))?;
        page.input(Input::Active(true));
        for code in [
            KeyCode::Character('T'),
            KeyCode::Character('o'),
            KeyCode::Enter,
        ] {
            page.input(Input::KeyDown(Key { code, latin: None }));
        }
        page.draw()?;
        assert_eq!(tasks.all.with(|all| all[0].name.clone()), "To");
        let outline = page.describe();
        assert!(
            outline.elements.iter().all(|one| !one.lacks_name()),
            "{outline}"
        );
        Ok(())
    }
}
```

`describe` says what a screen reader would. If something lacks a name, such as a button with only a picture, the
test prints where.

## Before others use it

- **Screen readers.** Turn on the feature: `wadi-ui = { path = "…", features = ["accessibility"] }`. Then run
  `cargo update -p blocking --precise 1.6.2`, or a thread of another crate wakes up twice a second.
- **A small program.** Copy the lines that begin with `[profile.release` from the `Cargo.toml` of wadi-ui. Cargo does
  not take them from a library.
- **An `app_id`.** Set `WindowOptions::app_id` to the name of your `.desktop` file, so that the desktop knows the icon.

## Where to go on

- `examples/tasks.rs` is the finished program of this guide, `examples/counter.rs` is the smallest app, `examples/list.rs` has a list with 100,000 rows, and `examples/notes.rs`
  has nearly everything: menus, dialogs, pictures, dragging, and shortcuts.
- [How it updates and draws](ui-model.md) explains what happens after a change.
- `cargo doc --open` in the folder of wadi-ui describes every function.
