//! Fields with many lines.

use wadi_ui_core::Bounds;

use super::*;

fn area(text: &str) -> Desk {
    Desk::with(text, 200.0, 1.0, lines())
}

fn lines() -> Field {
    Field {
        many_lines: true,
        ..Field::default()
    }
}

impl Desk {
    fn bounds(&self) -> Bounds {
        self.view.bounds(self.field).unwrap()
    }

    /// Where the cursor is: its left side, and the number of its line.
    #[track_caller]
    fn seat(&mut self) -> (i32, i32) {
        let field = self.bounds();
        let line = Desk::with("x", 200.0, 1.0, lines()).bounds().height;
        let cursor = self.cursor().expect("no cursor");
        let top = f64::from(cursor.top) - f64::from(field.y);
        (cursor.left, (top / f64::from(line)).round() as i32)
    }
}

#[test]
fn enter_begins_a_line_and_the_field_grows() {
    let mut desk = area("one");
    let one = desk.bounds().height;
    desk.press("enter");
    desk.expect("one\n|");
    let two = desk.bounds().height;
    assert!((two - 2.0 * one).abs() <= 1.0, "{one} and {two}");
    assert_eq!(desk.seat().1, 1);
    desk.write("two");
    desk.expect("one\ntwo|");
    assert_eq!(desk.bounds().height, two);
    desk.press("shift+enter");
    desk.expect("one\ntwo\n|");
    desk.press("back");
    desk.press("home");
    desk.press("back");
    desk.expect("one|two");
    assert_eq!(desk.bounds().height, one);
    // Ctrl+Enter is for shortcuts.
    desk.press("ctrl+enter");
    desk.expect("one|two");
}

#[test]
fn a_letter_only_draws_its_own_line_again() {
    let text = ["some words"; 6].join("\n");
    let mut desk = area(&text);
    let line = desk.bounds().height / 6.0;
    let mut heights = |act: &str| {
        desk.press(act);
        desk.view.arrange(desk.now, &mut desk.fonts);
        let frame = desk.view.frame(desk.now, &mut desk.fonts).unwrap();
        let areas = frame.changed.as_slice().iter();
        let height = areas.map(|area| area.bottom - area.top).max().unwrap();
        // Letters can reach over the edges of their line.
        height as f32 / line
    };
    assert!(heights("ctrl+home") < 1.5);
    assert!(heights("a") < 1.5);
    assert!(heights("back") < 1.5);
    // This moves every line.
    assert!(heights("enter") > 5.0);
}

#[test]
fn a_long_line_wraps_and_never_leaves_the_field() {
    let mut desk = area("");
    desk.view
        .set_viewport(Viewport::new(300, 900, 1.0).unwrap());
    desk.draw();
    let one = desk.bounds();
    for _ in 0..30 {
        desk.write("some words ");
        desk.draw();
        let (field, cursor) = (desk.bounds(), desk.cursor().unwrap());
        assert_eq!(field.width, one.width);
        assert!(f64::from(cursor.right) <= f64::from(field.x + field.width) + 1.0);
        assert!(f64::from(cursor.bottom) <= f64::from(field.y + field.height) + 1.0);
    }
    assert!(desk.bounds().height > 5.0 * one.height);
    // Another width breaks it at other places.
    let before = desk.bounds().height;
    let field = desk.field;
    desk.tree()
        .set(field, Property::Width, Length::Px(100.0))
        .unwrap();
    desk.draw();
    assert!(desk.bounds().height > 1.5 * before);
}

#[test]
fn up_and_down_keep_their_place_over_shorter_lines() {
    let mut desk = area("a long first line\nab\na long third line");
    desk.press("ctrl+home");
    for _ in 0..6 {
        desk.press("right");
    }
    desk.expect("a long| first line\nab\na long third line");
    let (left, _) = desk.seat();
    desk.press("down");
    desk.expect("a long first line\nab|\na long third line");
    desk.press("down");
    desk.expect("a long first line\nab\na long| third line");
    assert_eq!(desk.seat(), (left, 2));
    desk.press("up");
    desk.press("up");
    desk.expect("a long| first line\nab\na long third line");
    // Beyond the first and the last line there is only their start and their end.
    desk.press("up");
    desk.expect("|a long first line\nab\na long third line");
    desk.press("ctrl+end");
    desk.press("down");
    desk.expect("a long first line\nab\na long third line|");
    // Another movement forgets the place.
    desk.press("ctrl+home");
    desk.press("end");
    desk.press("down");
    desk.press("left");
    desk.press("down");
    desk.expect("a long first line\nab\na| long third line");
}

#[test]
fn home_and_end_stay_in_the_line() {
    let mut desk = area("one\ntwo\nthree");
    desk.press("up");
    desk.press("home");
    desk.expect("one\n|two\nthree");
    desk.press("shift+end");
    desk.expect("one\n[two]\nthree");
    desk.press("ctrl+home");
    desk.expect("|one\ntwo\nthree");
    desk.press("shift+down");
    desk.expect("[one\n]two\nthree");
    desk.press("ctrl+shift+end");
    desk.expect("[one\ntwo\nthree]");
}

#[test]
fn the_pointer_selects_over_lines() {
    let mut desk = area("one\ntwo\nthree");
    let field = desk.bounds();
    let line = f64::from(field.height) / 3.0;
    let at = |desk: &mut Desk, letters: &str, number: f64| {
        let (x, _) = desk.beside(letters);
        (x, f64::from(field.y) + line * (number + 0.5))
    };
    let (first, last) = (at(&mut desk, "o", 0.0), at(&mut desk, "th", 2.0));
    desk.point(first);
    desk.down();
    desk.expect("o|ne\ntwo\nthree");
    desk.point(last);
    desk.expect("o[ne\ntwo\nth]ree");
    // Below everything is the end.
    desk.point((last.0, 95.0));
    desk.up();
    assert_eq!(desk.selected.as_deref(), Some("ne\ntwo\nth"));
    assert_eq!(
        desk.boxes(SELECTED).len(),
        5,
        "three lines and two line breaks"
    );
    // Three clicks select what is between two line breaks.
    desk.now += ms(900);
    let middle = at(&mut desk, "t", 1.0);
    desk.point(middle);
    for _ in 0..3 {
        desk.down();
        desk.up();
    }
    assert_eq!(desk.selected.as_deref().map(str::trim_end), Some("two"));
}

/// The text library alone puts the cursor on the wrong side of these line breaks.
#[test]
fn arabic_lines_are_written_like_others() {
    let mut desk = area("");
    for letter in ["م", "ر"] {
        desk.enter(letter);
    }
    let (end, _) = desk.seat();
    desk.press("enter");
    desk.expect("مر\n|");
    let (start, line) = desk.seat();
    assert_eq!(line, 1);
    assert!(start > end, "the next line begins on the right, too");
    desk.press("enter");
    desk.enter("ح");
    assert_eq!(desk.seat().1, 2);
    desk.press("ctrl+home");
    // To the left is on, and to the right is back.
    let places = [
        "|مر\n\nح",
        "م|ر\n\nح",
        "مر|\n\nح",
        "مر\n|\nح",
        "مر\n\n|ح",
        "مر\n\nح|",
    ];
    for (number, place) in places.iter().enumerate() {
        desk.expect(place);
        assert_eq!(desk.seat().1, [0, 0, 0, 1, 2, 2][number]);
        desk.press("left");
    }
    for place in places.iter().rev() {
        desk.expect(place);
        desk.press("right");
    }
    desk.press("shift+down");
    desk.expect("[مر\n]\nح");
    assert_eq!(desk.boxes(SELECTED).len(), 2, "the word and the line break");
    desk.press("ctrl+end");
    desk.press("home");
    desk.press("back");
    desk.press("back");
    desk.expect("مر|ح");
}

#[test]
fn every_paragraph_has_its_own_direction() {
    let mut desk = area("one\nمرحبا\n\n12\ntwo\n");
    desk.view
        .set_viewport(Viewport::new(300, 200, 1.0).unwrap());
    let mut sides = Vec::new();
    desk.press("ctrl+home");
    for _ in 0..6 {
        sides.push(desk.seat().0 > 100);
        desk.press("down");
        desk.press("home");
    }
    // One without letters follows the one before it.
    assert_eq!(sides, [false, true, true, true, false, false]);
    // It also does when that one changes.
    let mut desk = area("a\n\n");
    assert!(desk.seat().0 < 100);
    desk.press("ctrl+home");
    desk.press("delete");
    desk.enter("م");
    desk.press("ctrl+end");
    assert!(desk.seat().0 > 100);
}

#[test]
fn a_letter_shapes_its_paragraph_and_nothing_else() {
    let text = vec!["some words"; 50].join("\n");
    let mut desk = area(&text);
    for (key, most) in [
        ("x", 1),
        ("enter", 2),
        ("back", 1),
        ("ctrl+home", 0),
        ("x", 1),
    ] {
        let before = desk.view.counters().shaped;
        desk.press(key);
        desk.draw();
        let shaped = desk.view.counters().shaped - before;
        assert!(shaped <= most, "{key} shaped {shaped} times");
    }
}

/// Going on with one key reaches every place once, and going back too.
#[test]
fn every_place_can_be_reached() {
    const PARTS: [[&str; 6]; 2] = [
        ["word", " ", "é", "\n", "longer words here", "😀"],
        ["مرحبا", " ", "م", "\n", "كلمات أطول هنا", "سلام"],
    ];
    for seed in 0..seeds(40) {
        let mut random = Random(seed);
        let is_rtl = random.below(2) == 1;
        let (on, back) = if is_rtl {
            ("left", "right")
        } else {
            ("right", "left")
        };
        // The first letter says the direction, also of what follows without letters.
        let mut text = if is_rtl { "م" } else { "a" }.to_owned();
        for _ in 0..random.below(12) {
            text += random.pick(&PARTS[usize::from(is_rtl)]);
        }
        let mut desk = Desk::with(&text, 70.0, 1.0, lines());
        let mut places = characters(&text);
        places.sort_unstable();
        places.dedup();
        desk.press("ctrl+home");
        for (key, places) in [
            (on, places.clone()),
            (back, places.iter().rev().copied().collect()),
        ] {
            for place in places {
                let at = desk.view.tree().selection(desk.field).unwrap().start;
                assert_eq!(at, place, "seed {seed}, {key} in {text:?}");
                desk.press(key);
            }
        }
        // Words are longer steps in the same directions.
        for (key, end) in [(back, 0), (on, text.len()), (back, 0)] {
            let mut last = desk.view.tree().selection(desk.field).unwrap().start;
            while last != end {
                desk.press(&format!("ctrl+{key}"));
                let at = desk.view.tree().selection(desk.field).unwrap().start;
                assert!(
                    at != last && (at < last) == (end == 0),
                    "seed {seed}, ctrl+{key} from {last} to {at} in {text:?}"
                );
                last = at;
            }
        }
        // So do the lines, from the first to the last. Each begins where the one before it ends.
        desk.view
            .set_viewport(Viewport::new(300, 2000, 1.0).unwrap());
        let mut bottom = 10;
        desk.press("ctrl+home");
        while desk.view.tree().selection(desk.field).unwrap().start < text.len() {
            let cursor = desk.cursor().unwrap();
            assert_eq!(cursor.top, bottom, "seed {seed} in {text:?}");
            bottom = cursor.bottom;
            desk.press("down");
        }
    }
}

#[test]
fn what_is_pasted_keeps_its_lines() {
    let mut desk = area("");
    desk.copied = "a\r\nb\rc\u{2028}d\te\u{0}f\u{7}".into();
    desk.press("ctrl+v");
    let text = desk.text.get();
    assert_eq!(text.lines().count(), 4, "{text:?}");
    assert!(
        !text.contains(['\r', '\u{0}', '\u{7}', '\u{2028}']),
        "{text:?}"
    );
    desk.draw();
    let mut one_line = Desk::new("");
    one_line.copied = "a\nb".into();
    one_line.press("ctrl+v");
    assert!(!one_line.text.get().contains('\n'));
}

#[test]
fn a_password_has_one_line() {
    let options = Field {
        is_password: true,
        ..lines()
    };
    let mut desk = Desk::with("", 200.0, 1.0, options);
    let height = desk.bounds().height;
    desk.write("a");
    desk.press("enter");
    desk.write("b");
    desk.draw();
    assert_eq!(desk.text.get(), "ab");
    assert_eq!(desk.bounds().height, height);
}

#[test]
fn what_is_around_a_field_scrolls_to_the_cursor() {
    let text: Vec<String> = (0..40).map(|line| format!("line {line}")).collect();
    let mut desk = area(&text.join("\n"));
    let (field, root) = (desk.field, desk.tree().root());
    desk.tree().set_scrollable(root, true).unwrap();
    desk.press("ctrl+home");
    desk.after(ms(1000));
    let is_seen = |desk: &mut Desk| {
        desk.after(ms(1000));
        desk.after(ms(1000));
        let cursor = desk.cursor().expect("the cursor is not drawn");
        assert!(cursor.top >= 0 && cursor.bottom <= 100, "{cursor:?}");
    };
    is_seen(&mut desk);
    for key in ["ctrl+end", "ctrl+home", "down", "down", "ctrl+end", "enter"] {
        desk.press(key);
        is_seen(&mut desk);
    }
    for _ in 0..25 {
        desk.press("up");
        is_seen(&mut desk);
    }
    // Somebody who scrolls away is left alone, until they write.
    let before = desk.view.bounds(field).unwrap().y;
    desk.point((50.0, 50.0));
    desk.input(Input::Scroll(wadi_ui_core::Scroll {
        y: 200.0,
        ..Default::default()
    }));
    desk.after(ms(1000));
    desk.after(ms(1000));
    assert_ne!(desk.view.bounds(field).unwrap().y, before);
    desk.write("x");
    is_seen(&mut desk);
}

#[test]
fn an_input_method_writes_on_the_right_line() {
    let mut desk = area("one\ntwo");
    let first = Desk::with("one", 200.0, 1.0, lines());
    let height = first.bounds().height;
    desk.compose("ni|");
    desk.draw();
    let input = desk.view.text_input().unwrap();
    assert!((input.cursor.height - height).abs() <= 1.0);
    assert!((input.cursor.y - (10.0 + height)).abs() <= 1.0, "{input:?}");
    desk.enter("你");
    desk.expect("one\ntwo你|");
}

/// After every change, everything is as if the field had only now got this text.
#[test]
fn random_changes_draw_the_same_as_a_new_field() {
    const PARTS: [&str; 12] = [
        "a",
        "word ",
        " ",
        "\n",
        "\n",
        "é",
        "你好",
        "مرحبا ",
        "🇲🇦",
        "\u{301}",
        "a longer part ",
        "\n\n",
    ];
    const KEYS: [&str; 16] = [
        "left",
        "right",
        "up",
        "down",
        "home",
        "end",
        "back",
        "delete",
        "ctrl+left",
        "ctrl+right",
        "ctrl+home",
        "ctrl+end",
        "ctrl+z",
        "ctrl+y",
        "ctrl+back",
        "enter",
    ];
    for seed in 0..seeds(40) {
        let mut random = Random(seed);
        let mut width = 60.0 + random.below(200) as f32;
        let scale = [1.0, 1.25, 2.0][random.below(3)];
        let mut desk = Desk::with("", width, scale, lines());
        for step in 0..40 {
            match random.below(9) {
                8 => {
                    width = 60.0 + random.below(200) as f32;
                    let field = desk.field;
                    let width = Length::Px(width);
                    desk.tree().set(field, Property::Width, width).unwrap();
                    desk.draw();
                }
                0..=3 => desk.enter(random.pick(&PARTS)),
                4 => {
                    let at = (random.below(300) as f64, random.below(100) as f64);
                    desk.now += ms(900);
                    desk.point(at);
                    desk.down();
                    desk.point((random.below(300) as f64, random.below(100) as f64));
                    desk.up();
                }
                _ => {
                    let key = random.pick(&KEYS);
                    let shift = random.below(4) == 0 && !key.starts_with("ctrl");
                    desk.press(&format!("{}{key}", if shift { "shift+" } else { "" }));
                }
            }
            let part = desk.view.tree().selection(desk.field).unwrap();
            let text = desk.text.get();
            for at in [part.start, part.end] {
                assert!(characters(&text).contains(&at), "seed {seed}, step {step}");
            }
            if random.below(3) == 0 {
                let mut new = Desk::with(&text, width, scale, lines());
                let field = new.field;
                new.tree().select(field, part.clone()).unwrap();
                new.draw();
                desk.after(ms(3000));
                assert_eq!(
                    desk.bounds(),
                    new.bounds(),
                    "seed {seed}, step {step}: {text:?}"
                );
                // A cursor between two lines can stand at both, so only the rest counts.
                // It also blinks, and without anything else the field has no clip either.
                let is_rest = |shape: &Shape| match shape {
                    Shape::Box(shape) => shape.background != INK,
                    Shape::Clip(_) | Shape::ClipEnd => false,
                    _ => true,
                };
                let shown = |desk: &mut Desk| {
                    let mut shapes = desk.shapes();
                    shapes.retain(is_rest);
                    let shapes = format!("{shapes:?}");
                    // Every window numbers its fonts itself.
                    let mut parts = shapes.split("font: Font(");
                    let first = parts.next().unwrap_or_default().to_owned();
                    let rest = parts.map(|part| part.split_once(',').unwrap().1);
                    rest.fold(first, |all, part| all + part)
                };
                assert_eq!(
                    shown(&mut desk),
                    shown(&mut new),
                    "seed {seed}, step {step}: {text:?}"
                );
            }
        }
    }
}
