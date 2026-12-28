//! Storage whose handles never point to a different, newer item.

/// A handle to an element. It stays valid until the element is removed.
///
/// After that it never refers to anything else, however many elements are added later. Use it
/// only with the tree that returned it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ElementId {
    index: u32,
    generation: u32,
}

impl ElementId {
    /// No element. A slot with this number never exists.
    pub(crate) const NONE: Self = Self {
        index: u32::MAX,
        generation: u32::MAX,
    };

    pub(crate) fn index(self) -> usize {
        self.index as usize
    }
}

#[derive(Debug)]
struct Slot<T> {
    /// Counts the items that lived here. A handle with an older number is stale.
    generation: u32,
    item: Option<T>,
}

#[derive(Debug)]
pub(crate) struct Arena<T> {
    slots: Vec<Slot<T>>,
    free: Vec<u32>,
    len: usize,
}

impl<T> Arena<T> {
    pub(crate) fn new() -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            len: 0,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Returns `None` when every possible handle is in use.
    pub(crate) fn insert(&mut self, item: T) -> Option<ElementId> {
        let index = match self.free.pop() {
            Some(index) => index,
            None => {
                let index = u32::try_from(self.slots.len()).ok()?;
                if index == ElementId::NONE.index {
                    return None;
                }
                self.slots.push(Slot {
                    generation: 0,
                    item: None,
                });
                index
            }
        };
        let slot = &mut self.slots[index as usize];
        slot.item = Some(item);
        self.len += 1;
        Some(ElementId {
            index,
            generation: slot.generation,
        })
    }

    pub(crate) fn remove(&mut self, id: ElementId) -> Option<T> {
        let slot = self.slots.get_mut(id.index())?;
        if slot.generation != id.generation {
            return None;
        }
        let item = slot.item.take()?;
        self.len -= 1;
        // A slot that ran out of numbers is given up. Starting again at zero would let a very
        // old handle point to a new item.
        if let Some(next) = slot.generation.checked_add(1) {
            slot.generation = next;
            self.free.push(id.index);
        }
        Some(item)
    }

    pub(crate) fn get(&self, id: ElementId) -> Option<&T> {
        let slot = self.slots.get(id.index())?;
        slot.item
            .as_ref()
            .filter(|_| slot.generation == id.generation)
    }

    pub(crate) fn get_mut(&mut self, id: ElementId) -> Option<&mut T> {
        let slot = self.slots.get_mut(id.index())?;
        slot.item
            .as_mut()
            .filter(|_| slot.generation == id.generation)
    }

    /// For handles that the tree itself stores. Those always point to a living item.
    pub(crate) fn at(&self, index: usize) -> &T {
        let item = self.slots[index].item.as_ref();
        item.expect("the tree links only to living elements")
    }

    /// See [`Arena::at`].
    pub(crate) fn at_mut(&mut self, index: usize) -> &mut T {
        let item = self.slots[index].item.as_mut();
        item.expect("the tree links only to living elements")
    }

    pub(crate) fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.slots.iter_mut().filter_map(|slot| slot.item.as_mut())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reused_slot_gets_a_new_handle() {
        let mut arena = Arena::new();
        let old = arena.insert("old").unwrap();
        assert_eq!(arena.remove(old), Some("old"));
        let new = arena.insert("new").unwrap();
        assert_eq!(old.index, new.index);
        assert_eq!(arena.get(old), None);
        assert_eq!(arena.get_mut(old), None);
        assert_eq!(arena.remove(old), None);
        assert_eq!(arena.get(new), Some(&"new"));
        assert_eq!(arena.len(), 1);
    }

    #[test]
    fn a_slot_without_numbers_left_is_never_used_again() {
        let mut arena = Arena::new();
        let first = arena.insert(1).unwrap();
        arena.slots[0].generation = u32::MAX;
        let last = ElementId {
            generation: u32::MAX,
            ..first
        };
        assert_eq!(arena.remove(last), Some(1));
        let next = arena.insert(2).unwrap();
        assert_ne!(next.index, first.index);
        assert_eq!((arena.get(first), arena.get(last)), (None, None));
    }
}
