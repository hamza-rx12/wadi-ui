//! Which parts of a picture have to be drawn again.

use crate::PixelRect;

/// Drawing one more area costs as much as this many pixels more in an area that is drawn
/// anyway. See `docs/performance.md`.
const EACH: u64 = 2000;

/// More areas than this become fewer and larger ones.
const MOST: usize = 16;

/// A short list of areas in a picture.
///
/// Two areas become one if that is cheaper to draw. So the list can hold a few pixels more than
/// what was added, but never less.
///
/// A [`Frame`](crate::Frame) says what changed since the one before. A program that draws into
/// several buffers in turns keeps one list for each: it adds the changes of every frame to all of
/// them, and clears a list after drawing it into its buffer.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Areas(Vec<PixelRect>);

impl Areas {
    /// A list without any area.
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// The whole of a picture. A new buffer needs this.
    pub fn whole(width: u32, height: u32) -> Self {
        let mut all = Self::new();
        all.add(PixelRect::sized(width, height));
        all
    }

    /// Whether nothing has to be drawn.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Removes every area, and keeps the memory.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// The areas. They can overlap.
    pub fn as_slice(&self) -> &[PixelRect] {
        &self.0
    }

    /// Adds everything from another list.
    pub fn add_all(&mut self, other: &Self) {
        for area in &other.0 {
            self.add(*area);
        }
    }

    /// Adds one area.
    pub fn add(&mut self, area: PixelRect) {
        let mut new = area;
        if new.is_empty() {
            return;
        }
        let mut at = 0;
        while let Some(known) = self.0.get(at) {
            let both = known.union(new);
            if both == *known {
                return;
            }
            if both.pixels() <= known.pixels() + new.pixels() + EACH {
                // It is larger now, so it may fit together with one that it did not before.
                new = both;
                self.0.swap_remove(at);
                at = 0;
            } else {
                at += 1;
            }
        }
        if self.0.len() < MOST {
            self.0.push(new);
            return;
        }
        let growth = |known: &PixelRect| known.union(new).pixels() - known.pixels();
        let nearest = (0..self.0.len()).min_by_key(|at| growth(&self.0[*at]));
        if let Some(nearest) = nearest {
            let known = self.0.swap_remove(nearest);
            self.add(known.union(new));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, width: i32, height: i32) -> PixelRect {
        PixelRect {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    fn list(areas: &[PixelRect]) -> Vec<PixelRect> {
        let mut all = Areas::new();
        for area in areas {
            all.add(*area);
        }
        all.as_slice().to_vec()
    }

    #[test]
    fn near_areas_become_one_and_distant_ones_stay() {
        let (label, next) = (rect(10, 10, 100, 30), rect(10, 45, 100, 30));
        assert_eq!(list(&[label, next]), [rect(10, 10, 100, 65)]);
        let far = rect(10, 900, 100, 30);
        assert_eq!(list(&[label, far]), [label, far]);
        assert_eq!(list(&[label, rect(20, 20, 5, 5), label]), [label]);
        assert_eq!(list(&[label, rect(5, 5, 0, 9)]), [label]);
    }

    #[test]
    fn a_larger_area_can_take_in_earlier_ones() {
        let (left, right) = (rect(0, 0, 100, 100), rect(300, 0, 100, 100));
        assert_eq!(list(&[left, right]).len(), 2);
        let between = rect(100, 0, 200, 100);
        assert_eq!(list(&[left, right, between]), [rect(0, 0, 400, 100)]);
    }

    #[test]
    fn the_list_stays_short_and_covers_everything() {
        let spots: Vec<_> = (0..200)
            .map(|spot| rect(spot % 14 * 700, spot / 14 * 700, 20, 20))
            .collect();
        let areas = list(&spots);
        assert!(areas.len() <= MOST, "{}", areas.len());
        for spot in spots {
            assert!(areas.iter().any(|area| area.union(spot) == *area));
        }
    }
}
