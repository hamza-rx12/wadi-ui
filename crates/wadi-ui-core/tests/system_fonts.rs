//! The rules that find fonts of the system are only in memory while somebody looks for a font.
//!
//! This counts how often the whole process reads files, so there is only one test in this file.

#![allow(missing_docs)]

use std::time::Duration;

use wadi_ui_core::{
    BoxStyle, ElementId, Fonts, Glyph, Runtime, Shape, TextShape, TextStyle, View, Viewport,
};

const ARABIC: &str = "قائمة التسوق";
const HINDI: &str = "खरीदारी की सूची";

struct Page {
    view: View,
    label: ElementId,
    fonts: Fonts,
}

impl Page {
    fn new() -> Self {
        let mut view = View::new(Viewport::new(300, 100, 1.0).unwrap(), &Runtime::new());
        let tree = view.tree_mut();
        let column = tree.add(tree.root(), BoxStyle::default()).unwrap();
        let label = tree.add_label(column, "", TextStyle::default()).unwrap();
        let mut fonts = Fonts::with_system();
        // Nothing remembers a script together with a language that it is not written in, except for our copy.
        fonts.set_language("de").unwrap();
        Self { view, label, fonts }
    }

    /// Shows a text, and says how often a file was read for that.
    fn show(&mut self, text: &str) -> (TextShape, u64) {
        let before = reads();
        self.view.tree_mut().set_text(self.label, text).unwrap();
        let frame = self.view.frame(Duration::ZERO, &mut self.fonts).unwrap();
        let shapes = frame.commands.iter();
        let mut texts = shapes.filter_map(|command| match &command.shape {
            Shape::Text(shape) => Some(shape.clone()),
            _ => None,
        });
        (texts.next().unwrap(), reads() - before)
    }
}

/// Which letters are where, and how long the file of their font is. Each `Fonts` has numbers of its own for fonts.
fn glyphs(shape: &TextShape) -> Vec<(usize, u32, Box<[Glyph]>)> {
    let runs = shape.glyphs.runs.iter();
    runs.map(|run| {
        (
            run.font.data().as_ref().as_ref().len(),
            run.font.index(),
            run.glyphs.clone(),
        )
    })
    .collect()
}

fn reads() -> u64 {
    let text = std::fs::read_to_string("/proc/self/io").unwrap();
    let line = text.lines().find_map(|line| line.strip_prefix("syscr: "));
    line.unwrap().parse().unwrap()
}

#[test]
fn what_finds_fonts_goes_and_comes_back_only_for_a_new_font() {
    let mut page = Page::new();
    let all = page.show("Notes").1;
    if all < MANY {
        println!("not tested: there is no fontconfig here, or it has no rules");
        return;
    }
    let mut first = Vec::new();
    for text in [ARABIC, HINDI] {
        let (shape, count) = page.show(text);
        assert!(count >= MANY, "{text} is new, but only {count} reads");
        first.push(shape);
    }
    for (text, first) in [ARABIC, HINDI].into_iter().zip(&first) {
        for text in ["More notes", text] {
            let (shape, count) = page.show(text);
            assert!(count < MANY, "{text} is known, but {count} reads");
            if text != "More notes" {
                assert_eq!(glyphs(&shape), glyphs(first));
            }
        }
        // Whoever has not looked for anything else before finds the same.
        assert_eq!(glyphs(&Page::new().show(text).0), glyphs(first));
    }
}

/// More than any text needs, and less than there are files with rules.
const MANY: u64 = 15;
