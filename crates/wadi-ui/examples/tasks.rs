//! The program that `docs/guide.md` builds.
//!
//! ```sh
//! cargo run --example tasks
//! ```

use std::error::Error;
use std::time::Duration;

use wadi_ui::{
    Align, App, Curve, Derived, Element, KeyCode, Look, Motion, Property, Signal, States, Theme,
    Ui, WindowOptions, clone,
};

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
        list(ui, tasks);
    });
}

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

fn main() -> Result<(), Box<dyn Error>> {
    let app = App::new();
    let theme = Theme::light_or_dark(&app, Look::light(), Look::dark());
    let window = app.open(&WindowOptions::new("Tasks", (320, 400)))?;
    let tasks = Tasks::new(&app);
    window.build(&theme, |ui| build(ui, &tasks))?;
    Ok(app.run()?)
}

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

    /// The guide shows this file, so both have to stay the same.
    #[test]
    fn the_guide_shows_this_program() {
        let [guide, program] = [
            include_str!("../../../docs/guide.md"),
            include_str!("tasks.rs"),
        ];
        let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        let program = words(program);
        let steps = guide.split("```rust,ignore\n").skip(1);
        let blocks: Vec<_> = steps.filter_map(|step| step.split("```").next()).collect();
        assert_eq!(blocks.len(), 3);
        // The first one is only a list of names.
        for block in &blocks[1..] {
            let block = block.trim_end().trim_end_matches('}');
            assert!(program.contains(&words(block)), "{block}");
        }
    }
}
