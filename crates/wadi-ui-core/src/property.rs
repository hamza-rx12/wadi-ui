//! The table of all properties, and what each one affects.

use std::fmt;

use crate::motion::{Animate, Parts};
use crate::style::{Align, BoxStyle, Color, Direction, Insets, Justify, Length, Offset, Shadow};
use crate::text::{FontFamily, TextAlign, TextStyle};
use crate::{ElementId, Tree, TreeError};

/// How much has to be done again after a change. A later one needs layout to start further out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Affects {
    /// Only what the element does with input. What should look different follows its states.
    Input,
    /// Only how the element looks.
    Paint,
    /// The line of a field. Its size stays, so nothing around it moves.
    Line,
    /// The glyphs of a label, and so its content.
    Text,
    /// Where the content of the element is, and so the size that it needs.
    Content,
    /// The size of the element itself, and so the content of its parent.
    Size,
}

/// One property of an element, and the type of its value.
///
/// For [`Tree::bind`] and [`Tree::set`]. Those in [`TextStyle`] and [`Property::Text`] belong
/// to labels only.
pub struct Property<T: 'static>(&'static Definition<T>);

pub(crate) struct Definition<T> {
    pub(crate) name: &'static str,
    pub(crate) affects: Affects,
    field: Field<T>,
}

enum Field<T> {
    Box(fn(&mut BoxStyle) -> &mut T, Differs<T>),
    Text(fn(&mut TextStyle) -> &mut T, Differs<T>),
    Content(fn(&T) -> &str),
    Set(fn(&mut Tree, ElementId, T) -> Result<(), TreeError>),
}

type Differs<T> = fn(&T, &T) -> bool;

/// Makes a [`Property`] of every line, and a comparison of every group. A field that is in a
/// style but not in its group does not compile.
macro_rules! table {
    ($($style:ident, $kind:ident {
        $($name:ident, $field:ident: $type:ty, $affects:ident;)*
    })*) => {
        $(
            $(
                #[allow(non_upper_case_globals)] // They read like the variants of an enum.
                impl Property<$type> {
                    #[doc = concat!("[`", stringify!($style), "::", stringify!($field), "`]")]
                    pub const $name: Self = Self(&Definition {
                        name: stringify!($name),
                        affects: Affects::$affects,
                        field: Field::$kind(|style| &mut style.$field, |old, new| old != new),
                    });
                }
            )*

            impl $style {
                /// The most that changing `self` to `new` affects, or `None` if they are equal.
                pub(crate) fn change(&self, new: &Self) -> Option<Affects> {
                    let Self { $($field),* } = self;
                    let mut most = None;
                    $(
                        if *$field != new.$field {
                            most = most.max(Some(Affects::$affects));
                        }
                    )*
                    most
                }
            }
        )*
    };
}

table! {
    BoxStyle, Box {
        Width, width: Length, Size;
        Height, height: Length, Size;
        Grow, grow: f32, Size;
        Shrink, shrink: f32, Size;
        Direction, direction: Direction, Content;
        Align, align: Align, Content;
        Justify, justify: Justify, Content;
        Padding, padding: Insets, Size;
        Gap, gap: f32, Content;
        Border, border: f32, Size;
        BorderColor, border_color: Color, Paint;
        Radius, radius: f32, Paint;
        Background, background: Color, Paint;
        Shadow, shadow: Shadow, Paint;
        Opacity, opacity: f32, Paint;
        Offset, offset: Offset, Paint;
        Scale, scale: f32, Paint;
        Rotation, rotation: f32, Paint;
        Clip, clip: bool, Size;
    }
    TextStyle, Text {
        FontFamily, family: FontFamily, Text;
        FontSize, size: f32, Text;
        FontWeight, weight: u16, Text;
        TextColor, color: Color, Paint;
        TextAlign, align: TextAlign, Text;
        MaxLines, max_lines: Option<u32>, Text;
    }
}

#[allow(non_upper_case_globals)]
impl Property<String> {
    /// What a label says.
    pub const Text: Self = Self(&Definition {
        name: "Text",
        affects: Affects::Text,
        field: Field::Content(|text| text),
    });

    /// What a screen reader calls an element, see [`Tree::set_name`].
    pub const Name: Self = Self(&Definition {
        name: "Name",
        affects: Affects::Input,
        field: Field::Set(|tree, element, name| tree.set_name(element, Some(&name))),
    });
}

#[allow(non_upper_case_globals)]
impl Property<crate::Setting> {
    /// What an element is set to, for people who do not see it.
    pub const Setting: Self = Self(&Definition {
        name: "Setting",
        affects: Affects::Input,
        field: Field::Set(|tree, element, setting| tree.set_setting(element, Some(setting))),
    });
}

#[allow(non_upper_case_globals)]
impl Property<bool> {
    /// Whether an element is disabled, see [`Tree::set_disabled`].
    pub const Disabled: Self = Self(&Definition {
        name: "Disabled",
        affects: Affects::Input,
        field: Field::Set(Tree::set_disabled),
    });
}

#[allow(non_upper_case_globals)]
impl Property<Option<f32>> {
    /// Where an element is scrolled to, see [`Tree::scroll_to`]. `None` leaves it where it is, and so
    /// does the same value again.
    pub const ScrollPosition: Self = Self(&Definition {
        name: "ScrollPosition",
        affects: Affects::Paint,
        field: Field::Set(|tree, element, position| match position {
            Some(position) => tree.scroll_to(element, position),
            None => tree.scroller_mut(element).map(drop),
        }),
    });
}

#[allow(non_upper_case_globals)]
impl Property<crate::Image> {
    /// The picture, including how it fits the box.
    pub const Image: Self = Self(&Definition {
        name: "Image",
        affects: Affects::Paint,
        field: Field::Set(Tree::set_image),
    });
}

#[allow(non_upper_case_globals)]
impl Property<crate::Field> {
    /// What somebody can write into a field, and how it looks.
    pub const Field: Self = Self(&Definition {
        name: "Field",
        affects: Affects::Line,
        field: Field::Set(Tree::set_field),
    });
}

#[allow(non_upper_case_globals)]
impl Property<Option<crate::FocusRing>> {
    /// How the ring around the focus looks in the whole window, see [`Tree::set_focus_ring`].
    pub const FocusRing: Self = Self(&Definition {
        name: "FocusRing",
        affects: Affects::Paint,
        field: Field::Set(|tree, element, ring| {
            tree.element(element)?;
            tree.set_focus_ring(ring);
            Ok(())
        }),
    });
}

impl<T> PartialEq for Property<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0.name == other.0.name
    }
}

impl<T> Property<T> {
    pub(crate) fn definition(self) -> &'static Definition<T> {
        self.0
    }
}

/// The two styles of an element. Only labels have one for text.
#[derive(Clone, Debug)]
pub(crate) struct Styles {
    pub(crate) own: BoxStyle,
    pub(crate) text: Option<TextStyle>,
}

/// A property that can move, whatever the type of its value is.
pub(crate) trait Movable: Sync {
    fn name(&self) -> &'static str;

    fn affects(&self) -> Affects;

    /// The numbers of the value. `None` if there is nothing between it and others.
    fn parts(&self, styles: &mut Styles) -> Option<Parts>;

    fn set_parts(&self, styles: &mut Styles, parts: Parts);

    fn copy(&self, from: &mut Styles, to: &mut Styles);
}

impl<T> Definition<T> {
    pub(crate) fn has_value(&self, styles: &mut Styles) -> bool {
        self.value(styles).is_some()
    }

    fn value<'a>(&self, styles: &'a mut Styles) -> Option<&'a mut T> {
        match self.field {
            Field::Box(field, _) => Some(field(&mut styles.own)),
            Field::Text(field, _) => styles.text.as_mut().map(field),
            Field::Content(_) | Field::Set(_) => None,
        }
    }
}

impl<T: Animate> Movable for Definition<T> {
    fn name(&self) -> &'static str {
        self.name
    }

    fn affects(&self) -> Affects {
        self.affects
    }

    fn parts(&self, styles: &mut Styles) -> Option<Parts> {
        self.value(styles)?.parts()
    }

    fn set_parts(&self, styles: &mut Styles, parts: Parts) {
        if let Some(value) = self.value(styles) {
            *value = T::from_parts(parts);
        }
    }

    fn copy(&self, from: &mut Styles, to: &mut Styles) {
        if let (Some(from), Some(to)) = (self.value(from), self.value(to)) {
            *to = *from;
        }
    }
}

impl fmt::Debug for dyn Movable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl<T> Clone for Property<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Property<T> {}

impl<T> fmt::Debug for Property<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Property({})", self.0.name)
    }
}

impl Tree {
    /// Changes one property. An equal value changes nothing.
    pub fn set<T>(
        &mut self,
        element: ElementId,
        property: Property<T>,
        value: T,
    ) -> Result<(), TreeError> {
        match property.0.field {
            Field::Box(field, _) if self.element(element)?.has_tracks() => {
                let mut style = *self.style(element)?;
                *field(&mut style) = value;
                self.set_style(element, style)
            }
            // Bindings do this all the time, so it touches nothing but the one value.
            Field::Box(field, differs) => {
                let style = &mut self.element_mut(element)?.style;
                let old = std::mem::replace(field(style), value);
                if let Err(error) = style.check() {
                    *field(style) = old;
                    return Err(error);
                }
                if differs(&old, field(style)) {
                    self.mark(element, property.0.affects);
                }
                Ok(())
            }
            Field::Text(field, _) if self.element(element)?.has_tracks() => {
                let mut style = self.text_style(element)?.clone();
                *field(&mut style) = value;
                self.set_text_style(element, style)
            }
            Field::Text(field, differs) => {
                let style = &mut self.label_mut(element)?.style;
                let old = std::mem::replace(field(style), value);
                if let Err(error) = style.check() {
                    *field(style) = old;
                    return Err(error);
                }
                if differs(&old, field(style)) {
                    self.mark(element, property.0.affects);
                }
                Ok(())
            }
            Field::Content(text) => self.set_text(element, text(&value)),
            Field::Set(set) => set(self, element, value),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_affects_what_the_table_says() {
        let old = BoxStyle::default();
        let look = BoxStyle {
            background: Color::rgb(1, 2, 3),
            border_color: Color::rgb(1, 2, 3),
            radius: 4.0,
            ..old
        };
        assert_eq!(old.change(&old), None);
        assert_eq!(old.change(&look), Some(Affects::Paint));
        // The larger one counts, whatever the order.
        let both = BoxStyle {
            border: 1.0,
            ..look
        };
        assert_eq!(old.change(&both), Some(Affects::Size));

        let old = TextStyle::default();
        let look = TextStyle {
            color: Color::rgb(1, 2, 3),
            ..old.clone()
        };
        assert_eq!(old.change(&look), Some(Affects::Paint));
        let both = TextStyle { size: 9.0, ..look };
        assert_eq!(old.change(&both), Some(Affects::Text));
    }

    #[test]
    fn one_property_changes_and_the_others_stay() {
        let mut tree = Tree::new(&crate::Runtime::new());
        let label = tree
            .add_label(tree.root(), "old", TextStyle::default())
            .unwrap();
        tree.set(label, Property::Gap, 3.0).unwrap();
        tree.set(label, Property::Background, Color::rgb(1, 2, 3))
            .unwrap();
        tree.set(label, Property::FontSize, 20.0).unwrap();
        tree.set(label, Property::MaxLines, Some(2)).unwrap();
        tree.set(label, Property::Text, "new".into()).unwrap();
        let style = BoxStyle {
            gap: 3.0,
            background: Color::rgb(1, 2, 3),
            ..BoxStyle::default()
        };
        let text_style = TextStyle {
            size: 20.0,
            max_lines: Some(2),
            ..TextStyle::default()
        };
        assert_eq!(tree.style(label), Ok(&style));
        assert_eq!(tree.text_style(label), Ok(&text_style));
        assert_eq!(tree.text(label), Ok("new"));

        let invalid = Err(TreeError::InvalidStyle { property: "gap" });
        assert_eq!(tree.set(label, Property::Gap, f32::NAN), invalid);
        assert_eq!(tree.style(label), Ok(&style));
        let no_label = Err(TreeError::NotALabel);
        assert_eq!(tree.set(tree.root(), Property::FontSize, 9.0), no_label);
    }
}
