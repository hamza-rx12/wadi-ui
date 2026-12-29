//! SVG, drawn by `resvg`. It does everything that a file asks for and cannot be stopped, and a small
//! file can ask for a lot. So this finds out before what a file asks for.
//!
//! Real icons are far from these limits, see `docs/roadmap.md`.

use std::collections::HashMap;

use ImageError::{Invalid, TooLarge};
use resvg::tiny_skia::{Pixmap, Rect, Transform};
use resvg::usvg::roxmltree::{Document, Node, NodeId, ParsingOptions};
use resvg::usvg::{self, Group, ImageHrefResolver, Options, Tree};
use wadi_ui_core::{Fit, ImageError, Raster};

use super::Size;
use super::decode::{Result, allow};

/// The longest text of a file, and how long it may get when each reference is replaced by a copy.
pub(super) const MAX_TEXT: usize = 1024 * 1024;
const MAX_COPIES: usize = 4 * MAX_TEXT;
/// How many elements may be inside of each other, also through references. Each needs some stack.
const MAX_DEPTH: usize = 64;
/// How many pixels may be painted, one over the other. This takes seconds.
const MAX_WORK: f64 = 1e9;
/// The largest number in a shape. An arc is cut into more pieces the larger it is, and with 1e38 this
/// never ends. The largest one in real icons is below 10,000.
const MAX_NUMBER: f64 = 1e6;
const SVG: &str = "http://www.w3.org/2000/svg";
const XLINK: &str = "http://www.w3.org/1999/xlink";
/// Filters whose time does not depend on their settings. Icons use only these.
const FILTERS: [&str; 14] = [
    "feBlend",
    "feColorMatrix",
    "feComponentTransfer",
    "feComposite",
    "feDropShadow",
    "feFlood",
    "feFuncA",
    "feFuncB",
    "feFuncG",
    "feFuncR",
    "feGaussianBlur",
    "feMerge",
    "feMergeNode",
    "feOffset",
];

pub(super) fn draw(xml: &str, target: Size, fit: Fit) -> Result<Raster> {
    if xml.len() > MAX_TEXT {
        return Err(TooLarge);
    }
    // Older programs write entities. The parser limits how far these expand.
    let options = ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let document = Document::parse_with_options(xml, options).map_err(|_| Invalid)?;
    check(&document)?;
    // An icon cannot open other files.
    let options = Options {
        image_href_resolver: ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = Tree::from_xmltree(&document, &options).map_err(|_| Invalid)?;

    let (width, height) = (target.0 as f32, target.1 as f32);
    let size = tree.size();
    let (x, y) = (width / size.width(), height / size.height());
    let scale = match fit {
        Fit::Contain => x.min(y),
        Fit::Cover => x.max(y),
    };
    let mut work = Work {
        scale: f64::from(scale) * f64::from(scale),
        canvas: f64::from(width) * f64::from(height),
        left: MAX_WORK,
    };
    let layers = work.layers(tree.root())?;
    allow(target, 4 * (1 + layers))?;

    let mut pixels = Pixmap::new(target.0, target.1).ok_or(TooLarge)?;
    let place = Transform::from_scale(scale, scale).post_translate(
        (width - size.width() * scale) / 2.0,
        (height - size.height() * scale) / 2.0,
    );
    resvg::render(&tree, place, &mut pixels.as_mut());
    wadi_ui_render::raster(target, pixels.take())
}

/// Whether `usvg` can read it in a short time.
fn check(document: &Document) -> Result<()> {
    let mut references = References::new(document)?;
    references.expand(document.root_element(), 0).map(|_| ())
}

/// What a file becomes when each reference is replaced by a copy.
struct References<'a, 'input> {
    /// Some files use a name twice, for a shape and for its gradient.
    ids: HashMap<&'a str, Vec<Node<'a, 'input>>>,
    /// Text and depth of an element. `None` while it is being looked at.
    known: HashMap<NodeId, Option<(usize, usize)>>,
}

impl<'a, 'input> References<'a, 'input> {
    fn new(document: &'a Document<'input>) -> Result<Self> {
        let mut ids: HashMap<_, Vec<_>> = HashMap::new();
        for node in document.descendants().filter(Node::is_element) {
            let name = node.tag_name().name();
            // The first two are copied for each corner, or need any amount of memory.
            let is_costly = ["marker", "pattern"].contains(&name)
                || name.starts_with("fe") && !FILTERS.contains(&name);
            if is_costly {
                return Err(Invalid);
            }
            let is_read = |namespace| match namespace {
                None => true,
                Some(name) => [SVG, XLINK].contains(&name),
            };
            let attributes = node.attributes().filter(|a| is_read(a.namespace()));
            for attribute in attributes {
                let value = attribute.value();
                let is_huge = match attribute.name() {
                    "id" | "class" | "href" => false,
                    name if name.starts_with("data-") => false,
                    // Its commands are letters, with or without a space before the number.
                    "d" => value
                        .split(|c: char| c.is_alphabetic() && !matches!(c, 'e' | 'E'))
                        .any(has_huge_number),
                    _ => has_huge_number(value),
                };
                if is_huge {
                    return Err(TooLarge);
                }
            }
            if let Some(id) = node.attribute("id") {
                ids.entry(id).or_default().push(node);
            }
        }
        // A rule of a style sheet can be for any element. Colours are never a problem.
        let sheets = document.descendants().filter(|n| n.has_tag_name("style"));
        let sheets: Vec<_> = sheets.filter_map(|sheet| sheet.text()).collect();
        if sheets.iter().any(|sheet| has_huge_number(sheet)) {
            return Err(TooLarge);
        }
        let names = sheets.into_iter().flat_map(links);
        for node in names.filter_map(|id| ids.get(id)).flatten() {
            if is_for_links(node) && !is_gradient(node) {
                return Err(Invalid);
            }
        }
        let known = HashMap::new();
        Ok(Self { ids, known })
    }

    /// Returns the length of the text and the depth.
    fn expand(&mut self, node: Node<'a, 'input>, depth: usize) -> Result<(usize, usize)> {
        if let Some(known) = self.known.get(&node.id()) {
            // An element inside of itself has no end.
            let (text, below) = known.ok_or(Invalid)?;
            return match depth + below > MAX_DEPTH {
                true => Err(TooLarge),
                false => Ok((text, below)),
            };
        }
        if depth > MAX_DEPTH {
            return Err(TooLarge);
        }
        self.known.insert(node.id(), None);
        let (mut text, mut below) = (0, 0);
        let mut linked = Vec::new();
        for attribute in node.attributes() {
            // Each element needs memory, also without any text.
            text += 64 + attribute.value().len();
            let whole = attribute.value().strip_prefix('#');
            let whole = whole.filter(|_| attribute.name() == "href");
            let named = whole.and_then(|id| self.ids.get(id));
            linked.extend(named.into_iter().flatten().copied());
            for id in links(attribute.value()) {
                let named = self.ids.get(id).into_iter().flatten();
                linked.extend(named.filter(|node| is_for_links(node)).copied());
                if linked.len() > MAX_COPIES / 64 {
                    return Err(TooLarge);
                }
            }
        }
        for inside in node.children().filter(Node::is_element).chain(linked) {
            let (more, deeper) = self.expand(inside, depth + 1)?;
            text += 64 + more;
            below = below.max(deeper + 1);
            if text > MAX_COPIES {
                return Err(TooLarge);
            }
        }
        self.known.insert(node.id(), Some((text, below)));
        Ok((text, below))
    }
}

/// Whether `url(#name)` can mean it. Nothing else is looked at.
fn is_for_links(node: &Node) -> bool {
    ["clipPath", "filter", "mask"].contains(&node.tag_name().name()) || is_gradient(node)
}

fn is_gradient(node: &Node) -> bool {
    node.tag_name().name().ends_with("Gradient")
}

/// Numbers can follow each other without a space, such as `1-2.5.5`. Names can contain numbers.
fn has_huge_number(text: &str) -> bool {
    let is_part = |c: char| c.is_ascii_alphanumeric() || "+-.#_%".contains(c);
    text.split(|c| !is_part(c)).any(|word| {
        let mut rest = word;
        while let Some(length) = number(rest) {
            // Nothing that looks like a number and is none gets this far.
            if rest[..length].parse().unwrap_or(f64::MAX).abs() > MAX_NUMBER {
                return true;
            }
            rest = &rest[length..];
        }
        false
    })
}

/// The length of the number at the start.
fn number(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let digits = |from: usize| {
        let after = bytes.get(from..).unwrap_or_default();
        after.iter().take_while(|b| b.is_ascii_digit()).count()
    };
    let sign = |at: usize| usize::from(matches!(bytes.get(at), Some(b'+' | b'-')));
    let start = sign(0);
    let whole = digits(start);
    let mut end = start + whole;
    if bytes.get(end) == Some(&b'.') {
        let part = digits(end + 1);
        if whole + part == 0 {
            return None;
        }
        end += 1 + part;
    } else if whole == 0 {
        return None;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let power = end + 1 + sign(end + 1);
        if digits(power) > 0 {
            end = power + digits(power);
        }
    }
    Some(end)
}

/// The names in every `url(#name)`.
fn links(text: &str) -> impl Iterator<Item = &str> {
    let parts = text.split("url(").skip(1);
    parts.filter_map(|part| {
        let name = part.split(')').next()?.trim();
        name.trim_matches(['"', '\'']).strip_prefix('#')
    })
}

/// How much painting is left until a file asks for too much.
struct Work {
    /// Physical pixels for each unit of the area.
    scale: f64,
    canvas: f64,
    left: f64,
}

impl Work {
    fn paint(&mut self, area: Rect, times: usize) -> Result<()> {
        let area = f64::from(area.width()) * f64::from(area.height()) * self.scale;
        // Something invisible takes time too.
        self.left -= (1000.0 + area.min(self.canvas)) * times as f64;
        match self.left < 0.0 {
            true => Err(TooLarge),
            false => Ok(()),
        }
    }

    fn path(&mut self, path: &usvg::Path) -> Result<()> {
        let area = path.abs_stroke_bounding_box();
        self.paint(area, 1)?;
        // Each piece of an outline is looked at in each row of pixels that it can be in, which takes
        // as long as about 20 pixels. A line has an outline on both sides, and corners.
        let height = (f64::from(area.height()) * self.scale.sqrt()).min(self.canvas.sqrt());
        let fill = path.fill().map_or(0.0, |_| 20.0);
        let line = path.stroke().map_or(0.0, |_| 60.0);
        self.left -= path.data().len() as f64 * height * (fill + line);
        // Each dash becomes a shape.
        let dashes = path.stroke().and_then(|stroke| stroke.dasharray());
        if let Some(dashes) = dashes {
            let (mut length, mut last) = (0.0, None);
            for point in path.data().points() {
                let from = last.replace(*point).unwrap_or(*point);
                length += f64::from(from.distance(*point));
            }
            let round: f32 = dashes.iter().sum();
            let count = length / f64::from(round) * dashes.len() as f64;
            self.left -= 20_000.0 * count;
        }
        // Also if it is not a number.
        match self.left >= 0.0 {
            true => Ok(()),
            false => Err(TooLarge),
        }
    }

    /// Returns how many pictures of the whole size are needed at the same time.
    fn layers(&mut self, group: &Group) -> Result<usize> {
        let mut most = 0;
        for node in group.children() {
            match node {
                usvg::Node::Group(group) => most = most.max(self.layers(group)?),
                usvg::Node::Path(path) => self.path(path)?,
                other => self.paint(other.abs_stroke_bounding_box(), 1)?,
            }
        }
        if !group.should_isolate() {
            return Ok(most);
        }
        let filters = group.filters().iter();
        let own = 1 + filters.map(|f| f.primitives().len()).sum::<usize>();
        self.paint(group.abs_layer_bounding_box().to_rect(), own)?;
        let mut clip = group.clip_path();
        while let Some(path) = clip {
            most = most.max(1 + self.layers(path.root())?);
            clip = path.clip_path();
        }
        let mut mask = group.mask();
        while let Some(picture) = mask {
            most = most.max(1 + self.layers(picture.root())?);
            mask = picture.mask();
        }
        Ok(own + most)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behind it are other limits, but they come too late.
    #[test]
    fn a_file_is_refused_before_anything_is_made_of_it() {
        let result = |inside: &str| {
            let xml = format!(r#"<svg xmlns="{SVG}">{inside}</svg>"#);
            check(&Document::parse(&xml).unwrap())
        };
        let nested = |depth: usize| "<g>".repeat(depth) + &"</g>".repeat(depth);
        // Each uses the one before, and is itself inside of nothing.
        let chain = |length: usize| -> String {
            let link = |n| format!(r##"<g id="a{}"><use href="#a{n}"/></g>"##, n + 1);
            (0..length).map(link).collect()
        };
        let copies = |levels: usize| -> String {
            let inside = |n| format!(r##"<use href="#a{n}"/>"##).repeat(10);
            let level = |n| format!(r#"<g id="a{}">{}</g>"#, n + 1, inside(n));
            (0..levels).map(level).collect()
        };
        for good in [
            nested(MAX_DEPTH),
            chain(MAX_DEPTH / 2),
            copies(3),
            "<style>.a{font-size:12px}</style>".into(),
            r#"<path id="p99999999" class="a99999999" data-x="99999999" d="M0 0a8 8 0 018 8"/>"#
                .into(),
        ] {
            assert_eq!(result(&good), Ok(()), "{good}");
        }
        for bad in [
            nested(MAX_DEPTH + 1),
            chain(MAX_DEPTH),
            copies(7),
            "<style>rect{font-size:1e38px}</style>".into(),
            r#"<path d="M0 0a1e38 8 0 0 0 5 5"/>"#.into(),
            r#"<rect rx="1e38"/>"#.into(),
        ] {
            assert_eq!(result(&bad), Err(TooLarge), "{bad}");
        }
    }

    #[test]
    fn huge_numbers_are_found_and_names_are_not_numbers() {
        for text in [
            "1e7",
            "0 -1e38",
            "1-2e9",
            ".5.5e38",
            "scale(9999999)",
            "+1E+7",
            "1e999",
            "2000000px",
        ] {
            assert!(has_huge_number(text), "{text}");
        }
        for text in [
            "1e6",
            "-9471.8",
            "0.00000000001",
            "1e-38",
            "#1e3000",
            "url(#path12345678)",
            "fill:#9e9999;stroke-width:2",
            ".st12345678{opacity:.5}",
            "1em",
            "12e",
            "",
            "-",
            ".",
        ] {
            assert!(!has_huge_number(text), "{text}");
        }
    }
}
