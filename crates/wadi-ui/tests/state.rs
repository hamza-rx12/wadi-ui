//! State that windows of one application share, and closures that use the application.

#![allow(missing_docs)]

#[path = "../../../tests/support/fonts.rs"]
mod fonts;

use wadi_ui::{App, BoxStyle, Color, Headless, Property, TextStyle, Viewport};

const RED: Color = Color::rgb(255, 0, 0);
const BLUE: Color = Color::rgb(0, 0, 255);

fn window(app: &App) -> Headless {
    Headless::new(app, Viewport::new(20, 10, 1.0).unwrap())
}

#[test]
fn a_changed_value_changes_the_picture_of_every_window_that_uses_it() {
    let app = App::without_system_fonts();
    let color = app.signal(RED);
    let mut windows = [window(&app), window(&app)];
    for ui in &mut windows {
        let tree = ui.tree_mut();
        tree.bind(tree.root(), Property::Background, color.map(|color| *color))
            .unwrap();
        assert_eq!(ui.draw(), Ok(true));
        assert_eq!(ui.picture().pixel(5, 5), Some([255, 0, 0, 255]));
        assert_eq!(ui.draw(), Ok(false));
    }
    color.set(BLUE);
    for ui in &mut windows {
        let before = ui.counters();
        assert_eq!(ui.draw(), Ok(true));
        assert_eq!(ui.picture().pixel(5, 5), Some([0, 0, 255, 255]));
        let after = ui.counters();
        assert_eq!(after.bindings, before.bindings + 1);
        assert_eq!(after.layouts, before.layouts);
        color.set(BLUE);
        assert_eq!(ui.draw(), Ok(false));
        assert_eq!(ui.counters(), after);
    }
    // One window less, and the other goes on.
    let [first, mut second] = windows;
    drop(first);
    color.set(RED);
    assert_eq!(second.draw(), Ok(true));
}

#[test]
fn a_binding_can_use_its_application() {
    let app = App::without_system_fonts();
    let mut ui = window(&app);
    let loaded = app.signal(0);
    let tree = ui.tree_mut();
    let label = tree
        .add_label(tree.root(), "", TextStyle::default())
        .unwrap();
    let text = {
        let (app, loaded) = (app.clone(), loaded.clone());
        move || {
            // This would panic if the application were borrowed while closures run.
            let index = loaded.get();
            let names = app.add_font(fonts::FONTS[index].to_vec()).unwrap();
            format!("{index} {}", app.signal(names.len()).get())
        }
    };
    tree.bind(label, Property::Text, text).unwrap();
    assert_eq!(ui.draw(), Ok(true));
    loaded.set(1);
    assert_eq!(ui.draw(), Ok(true));
    assert_eq!(ui.tree().text(label), Ok("1 1"));
}

#[test]
fn applications_do_not_share_state() {
    let (first, second) = (App::without_system_fonts(), App::without_system_fonts());
    let (a, b) = (first.signal(1.0), second.signal(1.0));
    let (mut one, mut two) = (window(&first), window(&second));
    for (ui, gap) in [(&mut one, &a), (&mut two, &b)] {
        let tree = ui.tree_mut();
        let element = tree.add(tree.root(), BoxStyle::default()).unwrap();
        tree.bind(element, Property::Gap, gap.map(|gap| *gap))
            .unwrap();
        ui.draw().unwrap();
    }
    a.set(2.0);
    one.draw().unwrap();
    two.draw().unwrap();
    assert_eq!((one.counters().bindings, two.counters().bindings), (2, 1));
}
