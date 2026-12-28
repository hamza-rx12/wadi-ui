//! What labels promise: when they are shaped, where their lines break and where text is cut.

#![allow(missing_docs)]

#[path = "../../../tests/support/fonts.rs"]
mod fonts;
#[path = "../../../tests/support/random.rs"]
mod random;

use std::time::Duration;

use random::Random;
use wadi_ui_core::{
    Align, BoxStyle, Color, Counters, Direction, ElementId, FontError, FontFamily, Fonts, Glyph,
    Insets, Justify, Length, MAX_DEPTH, MAX_FONT_SIZE, Property, Runtime, Shape, TextAlign,
    TextShape, TextStyle, View, Viewport,
};

/// Text in each script, and mixed.
const TEXTS: [&str; 7] = [
    "New note",
    "The quick brown fox jumps over the lazy dog, twice.",
    "Extraordinarily–long–compound–words",
    "قائمة التسوق الجديدة لهذا المقال الطويل",
    "这是一段很长的文字，需要换行显示。",
    "Notes مرحبا بالعالم and 今天的笔记 with 😀👍🏽",
    "مرحبا Notes بالعالم today",
];

fn test_fonts() -> Fonts {
    let mut fonts = Fonts::without_system();
    for file in fonts::FONTS {
        fonts.add(file.to_vec()).unwrap();
    }
    fonts
}

fn view(width: u32, height: u32, scale: f64) -> View {
    View::new(
        Viewport::new(width, height, scale).unwrap(),
        &Runtime::new(),
    )
}

/// The texts of the next frame.
fn texts(view: &mut View, fonts: &mut Fonts) -> Vec<TextShape> {
    let frame = view.frame(Duration::ZERO, fonts).unwrap();
    let texts = frame
        .commands
        .iter()
        .filter_map(|command| match &command.shape {
            Shape::Text(shape) => Some(shape.clone()),
            _ => None,
        });
    texts.collect()
}

fn glyphs(shape: &TextShape) -> Vec<Glyph> {
    let runs = shape.glyphs.runs.iter();
    runs.flat_map(|run| run.glyphs.iter().copied()).collect()
}

/// The number of lines, found by the heights at which glyphs stand.
fn lines(shape: &TextShape) -> usize {
    let mut heights: Vec<_> = glyphs(shape).iter().map(|glyph| glyph.y).collect();
    heights.sort_unstable_by(f32::total_cmp);
    // Dots and accents are above or below their letter, but by less than the size of the font.
    let next_line = shape.glyphs.runs[0].size * 0.9;
    let mut start = heights[0];
    let mut lines = 1;
    for height in heights {
        if height - start > next_line {
            start = height;
            lines += 1;
        }
    }
    lines
}

/// One label in a box of a fixed width, at the left of a view that is wide enough.
fn one(text: &str, style: TextStyle, width: f32, scale: f64) -> (View, ElementId) {
    let mut view = view(900, 400, scale);
    let tree = view.tree_mut();
    let root = BoxStyle {
        align: Align::Start,
        ..BoxStyle::default()
    };
    tree.set_style(tree.root(), root).unwrap();
    let label = tree.add_label(tree.root(), text, style).unwrap();
    let style = BoxStyle {
        width: Length::Px(width),
        ..BoxStyle::default()
    };
    tree.set_style(label, style).unwrap();
    (view, label)
}

fn limited(lines: u32) -> TextStyle {
    TextStyle {
        max_lines: Some(lines),
        ..TextStyle::default()
    }
}

/// The number of the glyph for an ellipsis in the first test font.
fn ellipsis(fonts: &mut Fonts) -> u32 {
    let (mut view, _) = one("…", TextStyle::default(), 100.0, 1.0);
    glyphs(&texts(&mut view, fonts)[0])[0].id
}

#[test]
fn only_a_new_text_is_shaped() {
    let mut fonts = test_fonts();
    let mut view = view(600, 900, 1.6);
    let tree = view.tree_mut();
    let column = BoxStyle {
        direction: Direction::Column,
        ..BoxStyle::default()
    };
    tree.set_style(tree.root(), column).unwrap();
    let style = TextStyle::default();
    let labels: Vec<_> = (0..100)
        .map(|index| tree.add_label(tree.root(), TEXTS[index % 3], style.clone()))
        .map(Result::unwrap)
        .collect();
    let mut counted = Counters::default();
    let mut after = |view: &mut View, layouts, frames, shaped| {
        view.frame(Duration::ZERO, &mut fonts);
        let now = view.counters();
        let more = (
            now.layouts - counted.layouts,
            now.frames - counted.frames,
            now.shaped - counted.shaped,
        );
        counted = now;
        assert_eq!(more, (layouts, frames, shaped));
    };
    after(&mut view, 1, 1, 100);
    after(&mut view, 0, 0, 0);

    // A colour, on every label.
    for label in &labels {
        let red = TextStyle {
            color: Color::rgb(255, 0, 0),
            ..style.clone()
        };
        view.tree_mut().set_text_style(*label, red).unwrap();
    }
    after(&mut view, 0, 1, 0);

    // One text, then the same one again.
    view.tree_mut().set_text(labels[50], "Changed").unwrap();
    after(&mut view, 1, 1, 1);
    view.tree_mut().set_text(labels[50], "Changed").unwrap();
    after(&mut view, 0, 0, 0);

    // A text that comes back before the frame is shaped, but looks the same.
    view.tree_mut().set_text(labels[50], "Other").unwrap();
    view.tree_mut().set_text(labels[50], "Changed").unwrap();
    after(&mut view, 1, 0, 1);

    // More space around a label, and a wider view, change no line.
    let padding = BoxStyle {
        padding: Insets::all(3.0),
        ..BoxStyle::default()
    };
    view.tree_mut().set_style(labels[7], padding).unwrap();
    after(&mut view, 1, 1, 0);
    view.set_viewport(Viewport::new(700, 900, 1.6).unwrap());
    after(&mut view, 1, 1, 0);

    // A new font size is one label, a new scale is all of them.
    let large = TextStyle {
        size: 20.0,
        ..style
    };
    view.tree_mut().set_text_style(labels[3], large).unwrap();
    after(&mut view, 1, 1, 1);
    view.set_viewport(Viewport::new(700, 900, 2.0).unwrap());
    after(&mut view, 1, 1, 100);
}

#[test]
fn a_new_width_shapes_only_what_it_wraps() {
    let mut fonts = test_fonts();
    let (mut view, _) = one(TEXTS[0], TextStyle::default(), 300.0, 1.0);
    let tree = view.tree_mut();
    let long = tree
        .add_label(tree.root(), TEXTS[1], TextStyle::default())
        .unwrap();
    let wide = |width| BoxStyle {
        width: Length::Px(width),
        ..BoxStyle::default()
    };
    let mut shaped = 0;
    for (width, expected) in [(500.0, 2), (450.0, 0), (200.0, 1), (150.0, 1), (500.0, 1)] {
        view.tree_mut().set_style(long, wide(width)).unwrap();
        view.frame(Duration::ZERO, &mut fonts);
        let now = view.counters().shaped;
        assert_eq!(now - shaped, expected, "width {width}");
        shaped = now;
    }
}

#[test]
fn views_of_one_application_notice_new_fonts() {
    let mut fonts = Fonts::without_system();
    let mut views = [1.0, 2.0].map(|scale| one("New note", TextStyle::default(), 90.0, scale).0);
    for view in &mut views {
        // No font at all: nothing to draw, and no reason to fail.
        assert!(texts(view, &mut fonts).is_empty());
        assert!(view.frame(Duration::ZERO, &mut fonts).is_none());
    }
    let name = fonts.add(fonts::FONTS[0].to_vec()).unwrap();
    assert_eq!(name, ["Wadi Test Sans"]);
    for view in &mut views {
        assert_eq!(glyphs(&texts(view, &mut fonts)[0]).len(), 8);
    }
    assert_eq!(fonts.add(vec![1; 5000]), Err(FontError::NotAFont));
    assert_eq!(fonts.add(Vec::new()), Err(FontError::NotAFont));
    let nonsense = fonts.set_language("not a language");
    assert_eq!(nonsense, Err(FontError::UnknownLanguage));
    // Nothing changed, so nothing is drawn.
    for view in &mut views {
        assert!(view.frame(Duration::ZERO, &mut fonts).is_none());
    }
}

#[test]
fn unknown_characters_and_fonts_get_a_replacement() {
    let mut fonts = test_fonts();
    let missing = TextStyle {
        family: "No Such Font".into(),
        ..TextStyle::default()
    };
    let (mut view, label) = one("aयb", missing, 300.0, 1.0);
    let shown = glyphs(&texts(&mut view, &mut fonts)[0]);
    assert_eq!(shown.len(), 3);
    // Glyph 0 is the box that stands for what a font lacks.
    assert_eq!(shown.iter().filter(|glyph| glyph.id == 0).count(), 1);
    // A font that lacks almost everything still leaves the rest to others.
    let han = TextStyle {
        family: FontFamily::from("Wadi Test Han"),
        ..TextStyle::default()
    };
    let tree = view.tree_mut();
    tree.set_text_style(label, han).unwrap();
    tree.set_text(label, "今天 notes").unwrap();
    let shape = &texts(&mut view, &mut fonts)[0];
    assert!(shape.glyphs.runs.len() >= 2);
    assert!(glyphs(shape).iter().all(|glyph| glyph.id != 0));
}

#[test]
fn the_language_decides_how_shared_characters_look() {
    let mut fonts = test_fonts();
    let (mut view, _) = one("直骨", TextStyle::default(), 300.0, 1.0);
    let mut shapes = Vec::new();
    for language in ["zh-Hans", "ja"] {
        fonts.set_language(language).unwrap();
        shapes.push(glyphs(&texts(&mut view, &mut fonts)[0]));
        // The same language again changes nothing.
        fonts.set_language(language).unwrap();
        assert!(view.frame(Duration::ZERO, &mut fonts).is_none());
    }
    assert!(shapes[0][0].id != shapes[1][0].id && shapes[0][1].id != shapes[1][1].id);
}

#[test]
fn a_variable_font_has_different_weights() {
    let mut fonts = test_fonts();
    let mut variations = Vec::new();
    for weight in [100, 400, 700, 900] {
        let style = TextStyle {
            weight,
            ..TextStyle::default()
        };
        let (mut view, _) = one("Notes", style, 300.0, 1.0);
        let run = texts(&mut view, &mut fonts)[0].glyphs.runs[0].clone();
        assert!(!run.embolden, "the font has all weights");
        variations.push(run.variations);
    }
    variations.dedup();
    assert_eq!(variations.len(), 4);
    // The Arabic font has only one weight.
    let bold = TextStyle {
        weight: 700,
        ..TextStyle::default()
    };
    let (mut view, _) = one("مرحبا", bold, 300.0, 1.0);
    assert!(texts(&mut view, &mut fonts)[0].glyphs.runs[0].embolden);
}

#[test]
fn an_ellipsis_ends_the_text_in_its_own_direction() {
    let mut fonts = test_fonts();
    let ellipsis = ellipsis(&mut fonts);
    // The text, and whether it reads from the right.
    for (text, is_rtl) in [
        (TEXTS[1], false),
        (TEXTS[3], true),
        (TEXTS[4], false),
        // The direction of the whole text counts, not the one of the letters at the cut.
        ("Notes مرحبا بالعالم الطويل جدا هذا", false),
        ("مرحبا Notes and more notes than fit", true),
    ] {
        let (mut view, _) = one(text, limited(1), 110.0, 1.0);
        let shape = &texts(&mut view, &mut fonts)[0];
        let shown = glyphs(shape);
        // Fonts have their own ellipsis, so it is found by its place: the end of the line.
        let end = shape.glyphs.runs.iter().flat_map(|run| {
            let is_first = run.font == shape.glyphs.runs[0].font;
            let glyphs = run.glyphs.iter();
            glyphs.map(move |glyph| (glyph, is_first))
        });
        let by_place = |a: &(&Glyph, bool), b: &(&Glyph, bool)| a.0.x.total_cmp(&b.0.x);
        let last = match is_rtl {
            true => end.min_by(by_place),
            false => end.max_by(by_place),
        };
        assert_eq!(last.map(|(glyph, _)| glyph.id), Some(ellipsis), "{text}");
        assert!(shown.len() < text.chars().count(), "{text}");
        assert_eq!(lines(shape), 1, "{text}");
    }
}

#[test]
fn text_with_a_limit_stays_inside_of_its_box() {
    let count = std::env::var("WADI_UI_SEEDS").map_or(300, |seeds| seeds.parse().unwrap());
    let mut fonts = test_fonts();
    let ellipsis = ellipsis(&mut fonts);
    let mut cut = 0;
    for seed in 0..count {
        let mut random = Random(seed);
        let text = random.pick(&TEXTS);
        let style = TextStyle {
            size: random.pick(&[9.0, 14.0, 17.3]),
            weight: random.pick(&[300, 400, 800]),
            align: random.pick(&[TextAlign::Start, TextAlign::Center, TextAlign::End]),
            max_lines: Some(1 + random.below(3) as u32),
            ..TextStyle::default()
        };
        let limit = style.max_lines.unwrap() as usize;
        let scale = random.pick(&[1.0, 1.25, 1.6, 2.0]);
        let width = 40.0 + random.below(3000) as f32 / 10.0;
        let context = format!("seed {seed}: {text:?}, width {width}, scale {scale}, {style:?}");
        let (mut view, label) = one(text, style.clone(), width, scale);
        let shape = texts(&mut view, &mut fonts).remove(0);
        let shown = glyphs(&shape);
        assert!(lines(&shape) <= limit, "{context}");
        // Dots of Arabic letters are glyphs too, and can start a little before the line.
        let left = f64::from(style.size) * scale * -0.5;
        let right = f64::from(width) * scale + 0.5;
        for glyph in &shown {
            let x = f64::from(shape.left) + f64::from(glyph.x);
            assert!((left..right).contains(&x), "{context}: a glyph at {x}");
        }

        // It ends with an ellipsis exactly if the whole text needs more lines.
        let whole = TextStyle {
            max_lines: None,
            ..style
        };
        view.tree_mut().set_text_style(label, whole).unwrap();
        let next = view.frame(Duration::ZERO, &mut fonts);
        let is_cut = shown.iter().any(|glyph| glyph.id == ellipsis);
        assert_eq!(next.is_some(), is_cut, "{context}");
        cut += u32::from(is_cut);
    }
    assert!(cut > 50, "only {cut} texts were cut");
}

/// A box that is made for its text must hold it, although positions are sums of `f32` values.
#[test]
fn text_never_wraps_in_a_box_of_its_own_size() {
    let count = std::env::var("WADI_UI_SEEDS").map_or(300, |seeds| seeds.parse().unwrap());
    let mut fonts = test_fonts();
    for seed in 0..count {
        let mut random = Random(seed);
        let scale = 1.0 + random.below(1000) as f64 / 777.0;
        let mut view = view(2000, 900, scale);
        let tree = view.tree_mut();
        let mut parent = tree.root();
        for _ in 0..random.below(6) {
            let style = BoxStyle {
                direction: random.pick(&[Direction::Row, Direction::Column]),
                align: random.pick(&[Align::Start, Align::Center, Align::End]),
                justify: random.pick(&[Justify::Start, Justify::Center, Justify::End]),
                padding: Insets::all(random.below(100) as f32 / 9.0),
                gap: random.below(100) as f32 / 9.0,
                ..BoxStyle::default()
            };
            parent = tree.add(parent, style).unwrap();
        }
        for _ in 0..3 {
            let style = TextStyle {
                size: 8.0 + random.below(100) as f32 / 7.0,
                align: random.pick(&[TextAlign::Start, TextAlign::Center, TextAlign::End]),
                ..TextStyle::default()
            };
            tree.add_label(parent, random.pick(&["New note", "one two three"]), style)
                .unwrap();
        }
        for shape in texts(&mut view, &mut fonts) {
            assert_eq!(lines(&shape), 1, "seed {seed}");
        }
    }
}

#[test]
fn a_limited_label_makes_room_for_its_neighbours() {
    let mut fonts = test_fonts();
    let mut view = view(200, 40, 1.0);
    let tree = view.tree_mut();
    let root = tree.root();
    tree.add_label(root, TEXTS[1], limited(1)).unwrap();
    let button = BoxStyle {
        width: Length::Px(50.0),
        shrink: 0.0,
        background: Color::rgb(1, 2, 3),
        ..BoxStyle::default()
    };
    tree.add(root, button).unwrap();
    let commands = view.frame(Duration::ZERO, &mut fonts).unwrap().commands;
    let shapes: Vec<_> = commands.iter().map(|command| &command.shape).collect();
    let [Shape::Text(text), Shape::Box(button)] = shapes[..] else {
        panic!("{commands:?}");
    };
    assert_eq!((button.rect.left, button.rect.right), (150, 200));
    assert_eq!(lines(text), 1);
    assert!(glyphs(text).iter().all(|glyph| glyph.x < 150.0));
}

#[test]
fn extreme_labels_do_no_harm() {
    let mut fonts = test_fonts();
    let deepest = |view: &mut View| {
        let tree = view.tree_mut();
        let mut parent = tree.root();
        for _ in 2..MAX_DEPTH {
            parent = tree.add(parent, BoxStyle::default()).unwrap();
        }
        parent
    };
    let huge = TextStyle {
        size: MAX_FONT_SIZE,
        max_lines: Some(2),
        ..TextStyle::default()
    };
    let long = "long text ".repeat(3000);
    for text in [
        "",
        " ",
        "\n\n\n",
        "\u{202e}\u{200d}\u{fe0f}\0\t",
        TEXTS[5],
        &long,
    ] {
        for style in [TextStyle::default(), limited(1), huge.clone()] {
            for (width, scale) in [(1, 1.0), (30, 1.6), (90, 160.0)] {
                // Tests run on threads with 2 MiB, and shaping needs stack too.
                let mut view = view(width, 10, scale);
                let parent = deepest(&mut view);
                view.tree_mut()
                    .add_label(parent, text, style.clone())
                    .unwrap();
                view.frame(Duration::ZERO, &mut fonts);
            }
        }
    }
}

/// A popup asks for this size before it has one.
#[test]
fn the_natural_size_holds_every_text_and_no_more() {
    let mut fonts = test_fonts();
    let mut random = Random(7);
    for scale in [1.0, 1.25, 1.6, 2.0] {
        for text in TEXTS {
            let mut view = view(1, 1, scale);
            let tree = view.tree_mut();
            let style = BoxStyle {
                padding: Insets::symmetric(7.0, 3.0),
                border: 1.0,
                ..BoxStyle::default()
            };
            tree.set_style(tree.root(), style).unwrap();
            let size = random.pick(&[9.0, 13.0, 21.5]);
            let style = TextStyle {
                size,
                ..TextStyle::default()
            };
            let label = tree.add_label(tree.root(), text, style).unwrap();
            let room = |view: &mut View, fonts: &mut Fonts, max| {
                let (width, height) = view.natural_size(fonts, max);
                view.set_viewport(Viewport::new(width, height, scale).unwrap());
                // This makes sure that there is something to draw.
                let color = Color::rgb(max.map_or(1, |_| 2), width as u8, 0);
                view.tree_mut()
                    .set(label, Property::TextColor, color)
                    .unwrap();
                let lines = lines(&texts(view, fonts)[0]);
                let bounds = view.bounds(label).unwrap();
                // Everything fits, and there is less than two pixels too much.
                let rest = height as f32 - bounds.y - bounds.height - 4.0;
                assert!((-0.7..2.0).contains(&rest), "{text} at {scale}: {rest}");
                (width, height, lines)
            };
            let free = room(&mut view, &mut fonts, None);
            assert_eq!(free.2, 1, "{text} at {scale}");
            assert_eq!(room(&mut view, &mut fonts, Some(free.0)), free);
            // Asked again, it is the same, and costs nothing.
            let before = view.counters();
            assert_eq!(view.natural_size(&mut fonts, None), (free.0, free.1));
            assert_eq!(view.counters(), before);
            let narrow = room(&mut view, &mut fonts, Some(free.0 / 2));
            assert_eq!(narrow.0, free.0 / 2);
            assert!(narrow.2 > 1 && narrow.1 > free.1, "{text} at {scale}");
        }
    }
    // A size of its own counts more than the content, and nothing at all is still something.
    let mut view = view(1, 1, 1.0);
    assert_eq!(view.natural_size(&mut fonts, None), (1, 1));
    let style = BoxStyle {
        width: Length::Px(80.0),
        ..BoxStyle::default()
    };
    let root = view.tree().root();
    view.tree_mut().set_style(root, style).unwrap();
    assert_eq!(view.natural_size(&mut fonts, None), (80, 1));
}
