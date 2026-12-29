//! An image has the size of its box. Loading one can never move another element.

use std::any::Any;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use crate::{BoxStyle, ElementId, Property, Role, Tree, TreeError};

/// What to do when a picture and its box have different proportions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Fit {
    /// Show the whole picture, centred.
    #[default]
    Contain,
    /// Fill the box and cut off what reaches outside, equally on both sides.
    Cover,
}

/// A picture to load. Clones share their pixels. A file is identified by its path.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Image {
    /// How the picture fills its box.
    pub fit: Fit,
    /// If set, use the picture's alpha as a mask for this one colour.
    pub tint: Option<crate::Color>,
    source: Source,
}

/// Where a backend gets a picture.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// A PNG, JPEG or SVG icon file.
    File(Arc<PathBuf>),
    /// A single-colour SVG icon.
    Svg(Arc<str>),
    /// Unmultiplied RGBA.
    Pixels(Pixels),
}

/// Pixels supplied by an application. Identity avoids comparing megabytes on the UI thread.
#[derive(Clone)]
pub struct Pixels {
    size: (u32, u32),
    bytes: Arc<Vec<u8>>,
}

impl Pixels {
    /// Width and height.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }
    /// Rows of red, green, blue and alpha, from the top.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl fmt::Debug for Pixels {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pixels")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Pixels {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.bytes, &other.bytes)
    }
}
impl Eq for Pixels {}
impl Hash for Pixels {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.bytes).hash(state);
    }
}

impl Image {
    /// An inline SVG icon with a viewBox, using paths or basic shapes with
    /// solid fills and strokes. Text, CSS, transforms and references are unsupported.
    /// At most 32 KiB of source and 1024 pixels on a side.
    pub fn svg(xml: impl Into<Arc<str>>, color: crate::Color) -> Self {
        Self {
            source: Source::Svg(xml.into()),
            fit: Fit::Contain,
            tint: Some(color),
        }
    }

    /// A PNG, JPEG or monochrome SVG icon. No file is opened until the image is visible.
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self {
            source: Source::File(Arc::new(path.into())),
            fit: Fit::Contain,
            tint: None,
        }
    }

    /// Rows of red, green, blue and alpha from the top, with no padding. Alpha is
    /// not multiplied in. The application owns the source through this handle.
    pub fn rgba(width: u32, height: u32, bytes: Vec<u8>) -> Result<Self, ImageError> {
        let count = u64::from(width) * u64::from(height);
        if count == 0 || count.checked_mul(4) != Some(bytes.len() as u64) {
            return Err(ImageError::Invalid);
        }
        let pixels = Pixels {
            size: (width, height),
            bytes: Arc::new(bytes),
        };
        Ok(Self {
            source: Source::Pixels(pixels),
            fit: Fit::Contain,
            tint: None,
        })
    }

    /// The source for a backend to read.
    pub fn source(&self) -> &Source {
        &self.source
    }

    /// Centres the picture and crops it to fill the box.
    pub fn cover(mut self) -> Self {
        self.fit = Fit::Cover;
        self
    }
}

/// State of the image at the last draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageStatus {
    /// No pixels needed.
    Hidden,
    /// The pixels are not there yet. A placeholder is shown, or the same picture as large as
    /// before if only the size changed.
    Loading,
    /// The image is shown.
    Ready,
    /// The placeholder remains.
    Failed(ImageError),
}

/// Why a picture could not be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageError {
    /// Invalid, incomplete or unsupported data.
    Invalid,
    /// Could not read the file.
    Read,
    /// The file or the requested size exceeds a safety limit.
    TooLarge,
    /// No room under the application's image limit.
    NoRoom,
    /// Loading took too long.
    Timeout,
    /// Could not start the worker.
    Worker,
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Invalid => "invalid or unsupported picture",
            Self::Read => "cannot read picture",
            Self::TooLarge => "picture too large",
            Self::NoRoom => "image cache full",
            Self::Timeout => "picture took too long to load",
            Self::Worker => "cannot start image worker",
        })
    }
}
impl std::error::Error for ImageError {}

/// An immutable picture in the painter's native storage. The core only compares identity.
#[derive(Clone, Debug)]
pub struct Raster {
    size: (u32, u32),
    pixels: Arc<dyn Any + Send + Sync>,
}

impl Raster {
    /// Shares one allocation between commands, views and the cache.
    pub fn new<T: Any + Send + Sync>(size: (u32, u32), pixels: T) -> Self {
        let pixels = Arc::new(pixels);
        Self { size, pixels }
    }

    /// Width and height in physical pixels.
    pub(crate) fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Returns the pixels if this painter understands their format.
    pub fn pixels<T: Any + Send + Sync>(&self) -> Option<Arc<T>> {
        self.pixels.clone().downcast().ok()
    }

    /// Whether somebody else has the same pixels, such as a window that still shows them.
    pub fn is_shared(&self) -> bool {
        Arc::strong_count(&self.pixels) > 1
    }
}

impl PartialEq for Raster {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.pixels, &other.pixels)
    }
}

/// Shared by all the elements waiting for one picture at one size.
pub type ImageLoad = Arc<OnceLock<Result<Raster, ImageError>>>;

#[derive(Debug)]
pub(crate) struct Picture {
    pub(crate) image: Image,
    /// Whoever holds this keeps the pixels in the cache.
    pub(crate) load: Option<ImageLoad>,
    pub(crate) status: ImageStatus,
    /// What was shown last. It stays until the pixels for a new size are there.
    pub(crate) shown: Option<Raster>,
    /// The number of the last frame that it was a part of.
    pub(crate) seen: u64,
}

impl Picture {
    /// Lets go of the pixels.
    pub(crate) fn release(&mut self) {
        self.status = ImageStatus::Hidden;
        self.load = None;
        self.shown = None;
    }
}

impl Tree {
    /// Adds a picture. Give its box a size, just as for an empty box. The picture
    /// stays inside its border, round corners and [outline](Self::set_outline).
    pub fn add_image(
        &mut self,
        parent: ElementId,
        image: Image,
        style: BoxStyle,
    ) -> Result<ElementId, TreeError> {
        let id = self.add(parent, style)?;
        self.element_mut(id)?.role = Role::Image;
        self.extras_mut(id)?.picture = Some(Box::new(Picture {
            image,
            load: None,
            status: ImageStatus::Hidden,
            shown: None,
            seen: 0,
        }));
        Ok(id)
    }

    /// Whether the picture requested at the last draw has loaded. An invisible
    /// picture needs no pixels. A failure leaves the placeholder visible.
    pub fn image_status(&self, id: ElementId) -> Result<ImageStatus, TreeError> {
        self.element(id)?;
        let picture = self
            .extras(id)
            .and_then(|e| e.picture.as_ref())
            .ok_or(TreeError::NotAnImage)?;
        Ok(picture.status)
    }

    pub(crate) fn set_image(&mut self, id: ElementId, image: Image) -> Result<(), TreeError> {
        self.element(id)?;
        let picture = self
            .extras_mut(id)?
            .picture
            .as_mut()
            .ok_or(TreeError::NotAnImage)?;
        if picture.image != image {
            // With another colour it needs the same pixels.
            if picture.image.key() != image.key() {
                picture.release();
            }
            picture.image = image;
            self.mark(id, Property::Image.definition().affects);
        }
        Ok(())
    }
}

/// A cache key that never keeps the application's original pixels alive.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ImageKey(Fit, Key);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    File(Arc<PathBuf>),
    /// A single-colour SVG icon.
    Svg(Arc<str>),
    Pixels(Identity),
}

#[derive(Clone, Debug)]
struct Identity(std::sync::Weak<Vec<u8>>);

impl PartialEq for Identity {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}
impl Eq for Identity {}
impl Hash for Identity {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.as_ptr().hash(state)
    }
}

impl Image {
    /// Same for clones, or for two requests for the same file.
    pub fn key(&self) -> ImageKey {
        ImageKey(
            self.fit,
            match &self.source {
                Source::Pixels(p) => Key::Pixels(Identity(Arc::downgrade(&p.bytes))),
                Source::Svg(xml) => Key::Svg(xml.clone()),
                Source::File(path) => Key::File(path.clone()),
            },
        )
    }
}
