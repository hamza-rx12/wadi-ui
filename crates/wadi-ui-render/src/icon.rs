//! Single-colour SVG icons. No references, CSS, text or other documents.

use ImageError::{Invalid, TooLarge};
use roxmltree::{Document, Node, ParsingOptions};
use svgtypes::{PathParser, PathSegment, SimplePathSegment, SimplifyingPathParser, ViewBox};
use vello_cpu::kurbo::{Affine, BezPath, Cap, Circle, Join, Line, RoundedRect, Shape, Stroke};
use vello_cpu::peniko::Fill;
use vello_cpu::{Pixmap, RenderContext, Resources};
use wadi_ui_core::{Color, Fit, ImageError, Raster};

/// Rasterizes a static SVG icon as a mask at its final size. For the image worker.
pub fn icon(xml: &str, (w, h): (u32, u32), fit: Fit) -> Result<Raster, ImageError> {
    if xml.len() > 32768 || !(1..=1024).contains(&w) || !(1..=1024).contains(&h) {
        return Err(TooLarge);
    }
    let options = ParsingOptions {
        nodes_limit: 512,
        ..Default::default()
    };
    let doc = Document::parse_with_options(xml, options).map_err(|_| Invalid)?;
    let root = doc.root_element();
    if !root.has_tag_name("svg") {
        return Err(Invalid);
    }
    let b: ViewBox = root
        .attribute("viewBox")
        .ok_or(Invalid)?
        .parse()
        .map_err(|_| Invalid)?;
    if [b.x, b.y, b.w, b.h].iter().any(|x| x.abs() > 65536.) || b.w.min(b.h) < 0.01 {
        return Err(TooLarge);
    }
    let (sx, sy) = (f64::from(w) / b.w, f64::from(h) / b.h);
    let scale = match fit {
        Fit::Contain => sx.min(sy),
        Fit::Cover => sx.max(sy),
    };
    let transform = Affine::translate((
        (f64::from(w) - b.w * scale) / 2.,
        (f64::from(h) - b.h * scale) / 2.,
    )) * Affine::scale(scale)
        * Affine::translate((-b.x, -b.y));
    let mut ctx = RenderContext::new(w as u16, h as u16);
    ctx.set_paint(crate::paint(Color::rgb(0, 0, 0)));
    let mut count = 0;
    for node in root.descendants().filter(Node::is_element) {
        if [
            "transform",
            "style",
            "filter",
            "mask",
            "clip-path",
            "opacity",
            "fill-opacity",
            "stroke-opacity",
        ]
        .iter()
        .any(|a| node.has_attribute(*a))
        {
            return Err(Invalid);
        }
        let path = match node.tag_name().name() {
            "svg" if node == root => continue,
            "title" | "desc" | "g" => continue,
            "path" => path(node.attribute("d").ok_or(Invalid)?)?,
            "polygon" | "polyline" => {
                let end = if node.has_tag_name("polygon") {
                    "Z"
                } else {
                    ""
                };
                path(&format!(
                    "M{}{end}",
                    node.attribute("points").ok_or(Invalid)?
                ))?
            }
            "line" => Line::new(
                (number(node, "x1", 0.)?, number(node, "y1", 0.)?),
                (number(node, "x2", 0.)?, number(node, "y2", 0.)?),
            )
            .to_path(0.1),
            "rect" => {
                let (x, y) = (number(node, "x", 0.)?, number(node, "y", 0.)?);
                let (width, height) = (number(node, "width", 0.)?, number(node, "height", 0.)?);
                if width <= 0. || height <= 0. {
                    return Err(Invalid);
                }
                let radius = number(node, "rx", 0.)?;
                if radius < 0. || radius * scale > 4096. {
                    return Err(Invalid);
                }
                RoundedRect::new(x, y, x + width, y + height, radius).to_path(0.1 / scale)
            }
            "circle" => {
                let centre = (number(node, "cx", 0.)?, number(node, "cy", 0.)?);
                let r = number(node, "r", 0.)?;
                if r <= 0. || r * scale > 4096. {
                    return Err(Invalid);
                }
                Circle::new(centre, r).to_path(0.1 / scale)
            }
            _ => return Err(Invalid),
        };
        count += path.elements().len();
        let path = transform * path;
        let bounds = path.control_box();
        if count > 2048
            || !path.is_finite()
            || [bounds.x0, bounds.y0, bounds.x1, bounds.y1]
                .into_iter()
                .any(|x| x.abs() > 4096.)
        {
            return Err(TooLarge);
        }
        let attr = |name: &str| node.ancestors().find_map(|n| n.attribute(name));
        if attr("fill") != Some("none") {
            ctx.set_fill_rule(if attr("fill-rule") == Some("evenodd") {
                Fill::EvenOdd
            } else {
                Fill::NonZero
            });
            ctx.fill_path(&path);
        }
        if attr("stroke").unwrap_or("none") != "none" {
            let width = attr("stroke-width")
                .unwrap_or("1")
                .parse::<f64>()
                .map_err(|_| Invalid)?
                * scale;
            if !(0.0..=1024.).contains(&width) {
                return Err(Invalid);
            }
            let cap = match attr("stroke-linecap") {
                Some("round") => Cap::Round,
                Some("square") => Cap::Square,
                _ => Cap::Butt,
            };
            let join = match attr("stroke-linejoin") {
                Some("round") => Join::Round,
                Some("bevel") => Join::Bevel,
                _ => Join::Miter,
            };
            if width > 0. {
                ctx.set_stroke(Stroke::new(width).with_caps(cap).with_join(join));
                ctx.stroke_path(&path);
            }
        }
    }
    if count == 0 {
        return Err(Invalid);
    }
    let mut pixels = Pixmap::new(w as u16, h as u16);
    ctx.flush();
    ctx.render(&mut pixels, &mut Resources::new());
    Ok(Raster::new((w, h), pixels))
}

fn number(node: Node<'_, '_>, name: &str, default: f64) -> Result<f64, ImageError> {
    let Some(value) = node.attribute(name) else {
        return Ok(default);
    };
    let value = value.parse::<f64>().map_err(|_| Invalid)?;
    if value.abs() <= 65536. {
        Ok(value)
    } else {
        Err(Invalid)
    }
}

fn path(data: &str) -> Result<BezPath, ImageError> {
    // An arc expands to a number of curves depending on both its radii and
    // the distance to its endpoint. Bound those before expansion.
    if data.contains(['a', 'A']) {
        for segment in PathParser::from(data) {
            use PathSegment::*;
            let (x, y) = match segment.map_err(|_| Invalid)? {
                MoveTo { x, y, .. }
                | LineTo { x, y, .. }
                | CurveTo { x, y, .. }
                | Quadratic { x, y, .. }
                | SmoothCurveTo { x, y, .. }
                | SmoothQuadratic { x, y, .. } => (x, y),
                HorizontalLineTo { x, .. } => (x, 0.),
                VerticalLineTo { y, .. } => (0., y),
                EllipticalArc { rx, ry, x, y, .. } => {
                    if rx.abs().max(ry.abs()) > 65536. {
                        return Err(TooLarge);
                    }
                    (x, y)
                }
                ClosePath { .. } => continue,
            };
            if [x, y]
                .into_iter()
                .any(|n| n != 0. && !(1e-9..=65536.).contains(&n.abs()))
            {
                return Err(TooLarge);
            }
        }
    }
    let mut path = BezPath::new();
    for segment in SimplifyingPathParser::from(data) {
        use SimplePathSegment::*;
        match segment.map_err(|_| Invalid)? {
            MoveTo { x, y } => path.move_to((x, y)),
            LineTo { x, y } => path.line_to((x, y)),
            CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => path.curve_to((x1, y1), (x2, y2), (x, y)),
            Quadratic { x1, y1, x, y } => path.quad_to((x1, y1), (x, y)),
            ClosePath => path.close_path(),
        }
        if path.elements().len() > 2048 {
            return Err(TooLarge);
        }
    }
    if path.elements().is_empty() {
        return Err(Invalid);
    }
    Ok(path)
}
