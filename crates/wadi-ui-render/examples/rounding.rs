//! An experiment: where should lengths become whole pixels?
//!
//! A row of touching boxes, each 13 logical pixels wide, over a bright background. Three ways
//! to place them are drawn at four scales:
//!
//! - `exact` rounds nothing. Edges fall inside of pixels, which then mix two colours.
//! - `size` rounds the position and the width of each box. They do not add up any more.
//! - `edges` rounds both edges and takes the width from them. The library does this.
//!
//! ```sh
//! cargo run --example rounding
//! ```

use vello_cpu::color::AlphaColor;
use vello_cpu::kurbo::Rect;
use vello_cpu::{Pixmap, RenderContext, Resources};

const BOXES: usize = 30;
const WIDTH: f64 = 13.0;
const BACKGROUND: [u8; 3] = [255, 0, 255];
const COLORS: [[u8; 3]; 2] = [[0, 0, 0], [255, 255, 255]];

type Place = fn(f64, f64) -> (f64, f64);

fn main() {
    let ways: [(&str, Place); 3] = [
        ("exact", |left, right| (left, right)),
        ("size", |left, right| {
            (left.round(), left.round() + (right - left).round())
        }),
        ("edges", |left, right| (left.round(), right.round())),
    ];
    println!("scale  way    blurred  background  box widths");
    for scale in [1.0, 1.25, 1.6, 2.0] {
        for (name, place) in ways {
            let (blurred, background, widths) = draw(scale, place);
            println!("{scale:<5}  {name:<5}  {blurred:>7}  {background:>10}  {widths:?}");
        }
    }
}

/// Counts the mixed pixels, the pixels of background, and the widths that can be seen.
fn draw(scale: f64, place: Place) -> (usize, usize, Vec<usize>) {
    let width = (BOXES as f64 * WIDTH * scale) as u16;
    let mut context = RenderContext::new(width, 1);
    let mut fill = |[r, g, b]: [u8; 3], left, right| {
        context.set_paint(AlphaColor::from_rgba8(r, g, b, 255));
        context.fill_rect(&Rect::new(left, 0.0, right, 1.0));
    };
    fill(BACKGROUND, 0.0, width.into());
    for index in 0..BOXES {
        let left = index as f64 * WIDTH * scale;
        let (left, right) = place(left, left + WIDTH * scale);
        fill(COLORS[index % 2], left, right);
    }
    let mut picture = Pixmap::new(width, 1);
    context.flush();
    context.render(&mut picture, &mut Resources::new());

    let row: Vec<[u8; 3]> = picture.data().iter().map(|p| [p.r, p.g, p.b]).collect();
    let background = row.iter().filter(|pixel| **pixel == BACKGROUND).count();
    let boxes = row.iter().filter(|pixel| COLORS.contains(pixel)).count();
    let mut widths: Vec<usize> = row
        .chunk_by(|a, b| a == b)
        .filter(|run| COLORS.contains(&run[0]))
        .map(<[_]>::len)
        .collect();
    widths.sort_unstable();
    widths.dedup();
    (row.len() - boxes - background, background, widths)
}
