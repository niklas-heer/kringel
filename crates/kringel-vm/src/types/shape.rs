//! Shapes: which attribute of an instance is at which position.
//!
//! A shape is a list of attribute names. Instances of one class that got the same
//! attributes in the same order share a shape, so an instruction can remember the
//! position for a shape instead of searching for the name.
//!
//! Every class has an empty root shape of its own. Each other shape adds one name to
//! its parent, so the shapes of a class form a tree. A shape therefore belongs to one
//! class only, and it lives as long as the engine.
//!
//! Programs can use an object like a dictionary, with ever new names. They would fill
//! the memory with shapes, so such an object gets a table of its own instead.

use std::sync::Arc;

use crate::error::Raised;
use crate::heap::{Attributes, Interrupt, TypeId};
use crate::memory::Memory;
use crate::value::Value;

/// A name that the engine has numbered. Equal names have equal numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Symbol(pub u32);

/// Identifies a shape, or a type whose objects have no attributes of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShapeId(pub u32);

impl ShapeId {
    /// The attributes are in a table. Such an object can change without getting another
    /// shape, so a cache must never remember anything for this one.
    pub const IN_TABLE: Self = Self(u32::MAX);

    /// Smaller numbers stand for types.
    const FIRST: u32 = 256;

    /// No shape has this number, because no value is unset.
    #[allow(clippy::as_conversions, reason = "u16 widens cleanly to u32 in const")]
    pub const NONE: Self = Self(TypeId::UNSET.0 as u32);

    /// Returns the shape of all objects that have exactly this type and no attributes.
    ///
    /// Classes, modules, functions and `super` keep attributes outside [`Header::shape`] and always
    /// receive [`ShapeId::IN_TABLE`] so attribute caches never match them by shape alone.
    #[allow(clippy::as_conversions, reason = "u16 widens cleanly to u32 in const")]
    pub const fn of_type(id: TypeId) -> Self {
        if matches!(
            id,
            TypeId::TYPE | TypeId::FUNCTION | TypeId::SUPER | TypeId::MODULE
        ) {
            return Self::IN_TABLE;
        }
        let number = id.0 as u32;
        if number < Self::FIRST {
            Self(number)
        } else {
            Self::IN_TABLE
        }
    }
}

const _: () = assert!(TypeId::BUILT_IN_COUNT <= 256, "see `ShapeId::of_type`");

/// An instance with more attributes gets a table.
const MAX_ATTRIBUTES: u32 = 128;

/// A class with more shapes gives new kinds of instances a table.
///
/// The tests reach this limit, which takes ten minutes under Miri with the real number.
const MAX_SHAPES_PER_CLASS: u32 = if cfg!(miri) { 200 } else { 1024 };

struct Shape {
    /// [`ShapeId::NONE`] for a root.
    parent: ShapeId,
    /// The attribute that this shape adds. Meaningless for a root.
    name: Symbol,
    /// The number of attributes, including this one.
    len: u32,
    /// The shapes that add one name to this one are a list. This is its start.
    first_child: ShapeId,
    next_sibling: ShapeId,
    /// For a root, the number of all shapes below it.
    descendants: u32,
}

/// All shapes of one engine.
pub struct Shapes {
    nodes: Vec<Shape>,
    memory: Memory,
}

impl Shapes {
    pub const fn new() -> Self {
        Self {
            nodes: Vec::new(),
            memory: Memory::new(usize::MAX),
        }
    }

    pub(super) fn prepare(&mut self, account: &Arc<Interrupt>, roots: usize) -> Result<(), Raised> {
        self.memory.attach(account)?;
        self.memory.reserve(&mut self.nodes, roots)
    }

    pub(super) fn reserve_root(&mut self) -> Result<(), Raised> {
        self.memory.reserve(&mut self.nodes, 1)
    }

    #[cfg(test)]
    pub fn add_root(&mut self) -> ShapeId {
        self.reserve_root().unwrap();
        self.push_root()
    }

    /// Creates the shape of new instances of one class.
    ///
    /// Unsafe code relies on this: each class needs a root of its own. Then two objects with
    /// the same shape have the same class, so they also have the same layout in memory, and
    /// `heap/cached.rs` reads their attributes without looking at the type. An object whose
    /// class changes therefore needs a shape from the tree of its new class.
    pub(super) fn push_root(&mut self) -> ShapeId {
        self.push(Shape {
            parent: ShapeId::NONE,
            name: Symbol(0),
            len: 0,
            first_child: ShapeId::NONE,
            next_sibling: ShapeId::NONE,
            descendants: 0,
        })
        // The instances still work then, only slower.
        .unwrap_or(ShapeId::IN_TABLE)
    }

    fn push(&mut self, shape: Shape) -> Option<ShapeId> {
        let number = u32::try_from(self.nodes.len())
            .ok()?
            .checked_add(ShapeId::FIRST)?;
        let id = ShapeId(number);
        if id == ShapeId::IN_TABLE {
            return None;
        }
        debug_assert!(self.nodes.len() < self.nodes.capacity());
        self.nodes.push(shape);
        Some(id)
    }

    fn index(id: ShapeId) -> Option<usize> {
        usize::try_from(id.0.checked_sub(ShapeId::FIRST)?).ok()
    }

    fn get(&self, id: ShapeId) -> Option<&Shape> {
        self.nodes.get(Self::index(id)?)
    }

    fn get_mut(&mut self, id: ShapeId) -> Option<&mut Shape> {
        self.nodes.get_mut(Self::index(id)?)
    }

    /// The shape itself, then its parent, and so on up to the root.
    fn ancestors(&self, id: ShapeId) -> impl Iterator<Item = (ShapeId, &Shape)> {
        let with_id = |id| self.get(id).map(|shape| (id, shape));
        std::iter::successors(with_id(id), move |(_, shape)| with_id(shape.parent))
    }

    /// Returns the position of a name. This takes one step for each attribute.
    #[inline]
    pub fn position(&self, mut id: ShapeId, name: Symbol) -> Option<usize> {
        while let Some(shape) = self.get(id) {
            if shape.len == 0 {
                return None;
            }
            if shape.name == name {
                return usize::try_from(shape.len.saturating_sub(1)).ok();
            }
            id = shape.parent;
        }
        None
    }

    #[cfg(test)]
    pub fn with_name(&mut self, id: ShapeId, name: Symbol) -> Option<ShapeId> {
        self.try_with_name(id, name).unwrap()
    }

    /// Returns the shape that has one more name at the end. The shape must not have
    /// this name yet.
    ///
    /// The new shape is in the same tree, so it belongs to the same class. Unsafe code relies on
    /// that, see [`Shapes::push_root`], and on `len` being the number of attributes.
    ///
    /// Returns `None` if the instance should get a table instead.
    fn try_with_name(&mut self, id: ShapeId, name: Symbol) -> Result<Option<ShapeId>, Raised> {
        let Some(parent) = self.get(id) else {
            return Ok(None);
        };
        let (len, first_child) = (parent.len, parent.first_child);
        let mut child = first_child;
        while let Some(shape) = self.get(child) {
            if shape.name == name {
                return Ok(Some(child));
            }
            child = shape.next_sibling;
        }
        if len >= MAX_ATTRIBUTES {
            return Ok(None);
        }
        let (root, info) = self.ancestors(id).last().ok_or_else(Raised::unset)?;
        if info.descendants >= MAX_SHAPES_PER_CLASS {
            return Ok(None);
        }
        self.memory.reserve(&mut self.nodes, 1)?;
        let Some(child) = self.push(Shape {
            parent: id,
            name,
            len: len.saturating_add(1),
            first_child: ShapeId::NONE,
            next_sibling: first_child,
            descendants: 0,
        }) else {
            return Ok(None);
        };
        let root = self.get_mut(root).ok_or_else(Raised::unset)?;
        root.descendants = root.descendants.saturating_add(1);
        self.get_mut(id).ok_or_else(Raised::unset)?.first_child = child;
        Ok(Some(child))
    }

    /// Returns the position of a name that is the only difference between a shape and the
    /// `new` one.
    pub fn added_position(&self, old: ShapeId, new: ShapeId, name: Symbol) -> Option<usize> {
        let shape = self.get(new)?;
        let is_child = shape.parent == old && shape.name == name && shape.len > 0;
        let position = usize::try_from(shape.len.checked_sub(1)?).ok()?;
        is_child.then_some(position)
    }

    /// Returns the shape without the name at one position. The later names move down.
    ///
    /// Returns `None` if the instance should get a table instead.
    fn without_position(
        &mut self,
        id: ShapeId,
        position: usize,
    ) -> Result<Option<ShapeId>, Raised> {
        let Some((mut current, _)) = self.ancestors(id).last() else {
            return Ok(None);
        };
        let mut names = self.names(id);
        if position >= names.len() {
            return Ok(None);
        }
        names.remove(position);
        for name in names {
            let Some(next) = self.try_with_name(current, name)? else {
                return Ok(None);
            };
            current = next;
        }
        Ok(Some(current))
    }

    /// Returns all names in the order of their positions.
    pub fn names(&self, id: ShapeId) -> Vec<Symbol> {
        let mut names: Vec<Symbol> = self
            .ancestors(id)
            .filter(|(_, shape)| shape.len > 0)
            .map(|(_, shape)| shape.name)
            .collect();
        names.reverse();
        names
    }
}

/// Access by name. An instruction with a cache uses positions instead.
impl Attributes {
    #[inline]
    pub fn get(&self, shape: ShapeId, shapes: &Shapes, name: Symbol) -> Option<Value> {
        if shape == ShapeId::IN_TABLE {
            return self.get_in_table(name);
        }
        let position = shapes.position(shape, name)?;
        Some(self.slot(position))
    }

    /// Changes an attribute or adds it at the end, updating `shape` and returning how many
    /// owned bytes were added.
    ///
    /// Pass any non-zero return value to [`Heap::grew`](crate::heap::Heap::grew).
    ///
    /// # Errors
    ///
    /// Raises `MemoryError` and changes nothing if there is not enough memory.
    pub fn set(
        &mut self,
        shape: &mut ShapeId,
        shapes: &mut Shapes,
        name: Symbol,
        value: Value,
    ) -> Result<usize, Raised> {
        if *shape != ShapeId::IN_TABLE {
            if let Some(position) = shapes.position(*shape, name) {
                self.set_slot(position, value);
                return Ok(0);
            }
            if let Some(next_shape) = shapes.try_with_name(*shape, name)? {
                let growth = self.push_in(shapes.memory.storage(), value)?;
                *shape = next_shape;
                return Ok(growth);
            }
        }
        if self.has_table() {
            *shape = ShapeId::IN_TABLE;
            return self.set_in_table(shapes.memory.storage(), name, value);
        }
        let growth = self.move_to_table(
            shapes.memory.storage(),
            shapes.names(*shape).into_iter(),
            Some((name, value)),
        )?;
        *shape = ShapeId::IN_TABLE;
        Ok(growth)
    }

    /// Removes an attribute and returns its value together with any owned-byte growth
    /// (which can happen if falling back to a table).
    ///
    /// # Errors
    ///
    /// Raises `MemoryError` and changes nothing if there is not enough memory.
    pub fn remove(
        &mut self,
        shape: &mut ShapeId,
        shapes: &mut Shapes,
        name: Symbol,
    ) -> Result<(Option<Value>, usize), Raised> {
        if *shape != ShapeId::IN_TABLE {
            let Some(position) = shapes.position(*shape, name) else {
                return Ok((None, 0));
            };
            if let Some(next_shape) = shapes.without_position(*shape, position)? {
                let value = self.slot(position);
                self.remove_slot(position);
                *shape = next_shape;
                return Ok((Some(value), 0));
            }
        }
        let growth = self.use_table(shape, shapes)?;
        Ok((self.remove_in_table(name), growth))
    }

    /// Returns all names in the order in which they were added.
    pub fn names(&self, shape: ShapeId, shapes: &Shapes) -> Vec<Symbol> {
        if shape == ShapeId::IN_TABLE {
            self.names_in_table()
        } else {
            shapes.names(shape)
        }
    }

    fn use_table(&mut self, shape: &mut ShapeId, shapes: &Shapes) -> Result<usize, Raised> {
        if self.has_table() {
            *shape = ShapeId::IN_TABLE;
            return Ok(0);
        }
        let growth = self.move_to_table(
            shapes.memory.storage(),
            shapes.names(*shape).into_iter(),
            None,
        )?;
        *shape = ShapeId::IN_TABLE;
        Ok(growth)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::Trace;

    const A: Symbol = Symbol(0);
    const B: Symbol = Symbol(1);
    const C: Symbol = Symbol(2);

    fn int(number: u32) -> Value {
        Value::small_int(number.into()).unwrap()
    }

    /// Standalone attributes with a caller-owned shape, as used outside an instance.
    struct Standalone {
        shape: ShapeId,
        attributes: Attributes,
    }

    impl Standalone {
        const fn new(shape: ShapeId) -> Self {
            Self {
                shape,
                attributes: Attributes::new(),
            }
        }

        fn get(&self, shapes: &Shapes, name: Symbol) -> Option<Value> {
            self.attributes.get(self.shape, shapes, name)
        }

        fn set(
            &mut self,
            shapes: &mut Shapes,
            name: Symbol,
            value: Value,
        ) -> Result<usize, Raised> {
            self.attributes.set(&mut self.shape, shapes, name, value)
        }

        fn remove(&mut self, shapes: &mut Shapes, name: Symbol) -> Result<Option<Value>, Raised> {
            self.attributes
                .remove(&mut self.shape, shapes, name)
                .map(|(removed, _)| removed)
        }

        fn names(&self, shapes: &Shapes) -> Vec<Symbol> {
            self.attributes.names(self.shape, shapes)
        }
    }

    /// Sets each name to its own number.
    fn set_all(
        holder: &mut Standalone,
        shapes: &mut Shapes,
        names: impl IntoIterator<Item = Symbol>,
    ) {
        for name in names {
            holder.set(shapes, name, int(name.0)).unwrap();
        }
    }

    fn assert_has(holder: &Standalone, shapes: &Shapes, names: &[Symbol]) {
        assert_eq!(holder.names(shapes), names);
        for &name in names {
            assert_eq!(holder.get(shapes, name), Some(int(name.0)));
        }
        let mut traced = Vec::new();
        holder.attributes.trace(&mut |value| {
            if value != Value::UNSET {
                traced.push(value);
            }
        });
        for &name in names {
            assert!(traced.contains(&int(name.0)), "{name:?} is not traced");
        }
    }

    #[test]
    fn class_budget_keeps_slots_until_the_replacement_table_fits() {
        let limit = 1 << 20;
        let account = Arc::new(Interrupt::with_memory_limit(limit));
        let mut shapes = Shapes::new();
        shapes.prepare(&account, 256).unwrap();
        let mut holder = Standalone::new(shapes.push_root());
        let base = account.retained();
        set_all(&mut holder, &mut shapes, (0..MAX_ATTRIBUTES).map(Symbol));
        let inline = holder.shape;
        let slots = holder.attributes.owned_bytes();
        assert_eq!(account.retained(), base + slots);
        let held = limit - account.retained();
        account.charge_memory(held).unwrap();
        let extra = Symbol(MAX_ATTRIBUTES);
        assert_eq!(
            holder.set(&mut shapes, extra, Value::TRUE),
            Err(Raised::Stopped)
        );
        assert!(account.take_memory_denial());
        assert_eq!(holder.shape, inline);
        assert_eq!(holder.get(&shapes, extra), None);
        assert_eq!(holder.get(&shapes, Symbol(15)), Some(int(15)));
        account.release_memory(held);
        for id in MAX_ATTRIBUTES..512 {
            holder.set(&mut shapes, Symbol(id), int(id)).unwrap();
            assert_eq!(holder.shape, ShapeId::IN_TABLE);
            assert_eq!(account.retained(), base + holder.attributes.owned_bytes());
        }
    }

    #[test]
    fn class_budget_covers_slot_capacity_and_rolls_back_a_failed_overflow() {
        let limit = 1 << 20;
        let account = Arc::new(Interrupt::with_memory_limit(limit));
        let mut shapes = Shapes::new();
        shapes.prepare(&account, 16).unwrap();
        let mut holder = Standalone::new(shapes.push_root());
        set_all(&mut holder, &mut shapes, (0..4).map(Symbol));
        let inline = holder.shape;
        let base = account.retained();
        let pressure = limit - base;
        account.charge_memory(pressure).unwrap();
        assert_eq!(
            holder.set(&mut shapes, Symbol(4), int(4)),
            Err(Raised::Stopped)
        );
        assert!(account.take_memory_denial());
        assert_eq!(holder.shape, inline);
        assert_eq!(holder.get(&shapes, Symbol(4)), None);
        account.release_memory(pressure);
        holder.set(&mut shapes, Symbol(4), int(4)).unwrap();
        let first = holder.attributes.owned_bytes();
        assert!(first > size_of::<Value>());
        assert_eq!(account.retained(), base + first);
        holder.remove(&mut shapes, Symbol(4)).unwrap();
        assert_eq!(account.retained(), base + first);
        holder.set(&mut shapes, Symbol(4), int(4)).unwrap();
        holder.set(&mut shapes, Symbol(5), int(5)).unwrap();
        assert_eq!(account.retained(), base + holder.attributes.owned_bytes());
    }

    #[test]
    fn class_budget_denies_shape_growth_without_changing_slots_or_links() {
        let bytes = size_of::<Shape>();
        let account = Arc::new(Interrupt::with_memory_limit(12 * bytes));
        let mut shapes = Shapes::new();
        shapes.prepare(&account, 4).unwrap();
        let root = shapes.push_root();
        let mut holder = Standalone::new(root);
        set_all(&mut holder, &mut shapes, [A, B, C]);
        let original = holder.shape;
        assert_eq!(account.retained(), 4 * bytes);
        // Growing from four to eight requires both buffers until the copy completes.
        account.charge_memory(1).unwrap();
        assert_eq!(holder.remove(&mut shapes, A), Err(Raised::Stopped));
        assert!(account.take_memory_denial());
        assert_eq!(holder.shape, original);
        assert_has(&holder, &shapes, &[A, B, C]);
        assert_eq!(shapes.get(root).unwrap().descendants, 3);
        assert_eq!(
            holder.set(&mut shapes, Symbol(4), Value::NONE),
            Err(Raised::Stopped)
        );
        assert!(account.take_memory_denial());
        assert_eq!(holder.shape, original);
        assert_eq!(shapes.get(original).unwrap().first_child, ShapeId::NONE);
        let mut other = Standalone::new(root);
        set_all(&mut other, &mut shapes, [A, B, C]);
        assert_eq!(other.shape, original);
        account.release_memory(1);
        assert_eq!(holder.remove(&mut shapes, A), Ok(Some(int(0))));
        assert_has(&holder, &shapes, &[B, C]);
        assert_eq!(account.retained(), 8 * bytes);
        drop(shapes);
        assert_eq!(account.retained(), 0);
    }

    #[test]
    fn instances_share_shapes_until_they_differ() {
        let mut shapes = Shapes::new();
        let root = shapes.add_root();
        let mut first = Standalone::new(root);
        let mut second = Standalone::new(root);
        for name in [A, B] {
            set_all(&mut first, &mut shapes, [name]);
            assert_ne!(first.shape, second.shape);
            set_all(&mut second, &mut shapes, [name]);
            assert_eq!(first.shape, second.shape);
        }
        let shared = first.shape;
        first.set(&mut shapes, A, Value::NONE).unwrap();
        assert_eq!(first.shape, shared);
        assert_eq!(first.get(&shapes, A), Some(Value::NONE));
        assert_eq!(second.get(&shapes, A), Some(int(0)));

        set_all(&mut first, &mut shapes, [C]);
        set_all(&mut second, &mut shapes, [Symbol(3)]);
        assert_ne!(first.shape, second.shape);
        assert_eq!(first.names(&shapes), [A, B, C]);
        assert_eq!(first.get(&shapes, Symbol(3)), None);
        assert_has(&second, &shapes, &[A, B, Symbol(3)]);

        // The order matters, because `vars(x)` shows it.
        let mut other_order = Standalone::new(root);
        set_all(&mut other_order, &mut shapes, [B, A]);
        assert_ne!(other_order.shape, shared);
        assert_eq!(shapes.position(other_order.shape, A), Some(1));
        assert_eq!(shapes.position(shared, A), Some(0));
    }

    #[test]
    fn classes_share_no_shapes() {
        let mut shapes = Shapes::new();
        let roots = [shapes.add_root(), shapes.add_root()];
        assert_ne!(roots[0], roots[1]);
        assert!(roots.iter().all(|root| root.0 >= 256));
        let [first, second] = roots.map(|root| shapes.with_name(root, A).unwrap());
        assert_ne!(first, second);
        assert_eq!(shapes.with_name(roots[0], A), Some(first));
        // A root has no names, although it needs some number there.
        assert_eq!(shapes.position(roots[0], A), None);
    }

    #[test]
    fn a_fifth_attribute_needs_more_memory() {
        let mut shapes = Shapes::new();
        let mut holder = Standalone::new(shapes.add_root());
        let names: Vec<Symbol> = (0..9).map(Symbol).collect();
        for count in 1..=names.len() {
            set_all(&mut holder, &mut shapes, [names[count - 1]]);
            assert_has(&holder, &shapes, &names[..count]);
            assert_eq!(holder.attributes.owned_bytes() > 0, count > 4);
            for (index, name) in names.iter().enumerate() {
                let expected = if index < count {
                    int(name.0)
                } else {
                    Value::UNSET
                };
                assert_eq!(holder.attributes.slot(index), expected);
            }
        }
        for position in [0, 3, 4, 8] {
            assert!(holder.attributes.set_slot(position, Value::TRUE));
            assert_eq!(holder.attributes.slot(position), Value::TRUE);
        }
        // These positions are not in use.
        for position in [9, 100, usize::MAX] {
            assert!(!holder.attributes.set_slot(position, Value::TRUE));
            assert_eq!(holder.attributes.slot(position), Value::UNSET);
        }
    }

    #[test]
    fn deleted_attributes_come_back_at_the_end() {
        for count in [1, 3, 4, 5, 7] {
            for deleted in 0..count {
                let mut shapes = Shapes::new();
                let root = shapes.add_root();
                let mut holder = Standalone::new(root);
                let mut names: Vec<Symbol> = (0..count).map(Symbol).collect();
                set_all(&mut holder, &mut shapes, names.clone());

                let name = Symbol(deleted);
                let removed = holder.remove(&mut shapes, name);
                assert_eq!(removed, Ok(Some(int(deleted))));
                assert_eq!(holder.remove(&mut shapes, name), Ok(None));
                assert_eq!(holder.get(&shapes, name), None);
                names.retain(|&other| other != name);
                assert_has(&holder, &shapes, &names);
                // Nothing stays behind that would keep an object alive.
                assert_eq!(holder.attributes.slot(names.len()), Value::UNSET);

                // Another instance that never had the attribute has the same shape.
                let mut other = Standalone::new(root);
                set_all(&mut other, &mut shapes, names.clone());
                assert_eq!(other.shape, holder.shape);

                set_all(&mut holder, &mut shapes, [name]);
                names.push(name);
                assert_has(&holder, &shapes, &names);
            }
        }
    }

    #[test]
    fn the_129th_attribute_moves_all_to_a_table() {
        let mut shapes = Shapes::new();
        let mut holder = Standalone::new(shapes.add_root());
        let mut names: Vec<Symbol> = (0..128).map(Symbol).collect();
        set_all(&mut holder, &mut shapes, names.clone());
        assert_ne!(holder.shape, ShapeId::IN_TABLE);
        assert_has(&holder, &shapes, &names);

        names.push(Symbol(128));
        set_all(&mut holder, &mut shapes, [Symbol(128)]);
        assert_eq!(holder.shape, ShapeId::IN_TABLE);
        assert_has(&holder, &shapes, &names);
        for position in [0, 5, 128] {
            assert_eq!(holder.attributes.slot(position), Value::UNSET);
        }

        holder.set(&mut shapes, A, Value::NONE).unwrap();
        assert_eq!(holder.get(&shapes, A), Some(Value::NONE));
        for name in [A, Symbol(77), Symbol(128)] {
            assert!(holder.remove(&mut shapes, name).unwrap().is_some());
            assert_eq!(holder.remove(&mut shapes, name), Ok(None));
            assert_eq!(holder.get(&shapes, name), None);
            names.retain(|&other| other != name);
        }
        set_all(&mut holder, &mut shapes, [A]);
        names.push(A);
        assert_has(&holder, &shapes, &names);
    }

    /// Without a limit, objects with many different names would fill the memory.
    #[test]
    fn a_class_has_a_limited_number_of_shapes() {
        let mut shapes = Shapes::new();
        let root = shapes.add_root();
        let mut last = Standalone::new(root);
        for number in 0..MAX_SHAPES_PER_CLASS + 100 {
            last = Standalone::new(root);
            set_all(&mut last, &mut shapes, [Symbol(number)]);
            assert_has(&last, &shapes, &[Symbol(number)]);
        }
        assert_eq!(last.shape, ShapeId::IN_TABLE);
        let limit = usize::try_from(MAX_SHAPES_PER_CLASS).unwrap();
        assert_eq!(shapes.nodes.len(), limit + 1);

        // Known shapes still work, and so do other classes.
        let mut known = Standalone::new(root);
        set_all(&mut known, &mut shapes, [A]);
        assert_ne!(known.shape, ShapeId::IN_TABLE);
        let mut other = Standalone::new(shapes.add_root());
        set_all(&mut other, &mut shapes, [A, B]);
        assert_ne!(other.shape, ShapeId::IN_TABLE);

        assert_eq!(shapes.with_name(known.shape, B), None);
    }

    #[test]
    fn deleting_works_when_there_are_no_more_shapes() {
        let mut shapes = Shapes::new();
        let root = shapes.add_root();
        let mut holder = Standalone::new(root);
        set_all(&mut holder, &mut shapes, [A, B, C]);
        for number in 100..100 + MAX_SHAPES_PER_CLASS {
            set_all(&mut Standalone::new(root), &mut shapes, [Symbol(number)]);
        }
        let removed = holder.remove(&mut shapes, A);
        assert_eq!(removed, Ok(Some(int(0))));
        assert_eq!(holder.shape, ShapeId::IN_TABLE);
        assert_has(&holder, &shapes, &[B, C]);
    }

    #[test]
    fn unknown_shapes_are_harmless() {
        let mut shapes = Shapes::new();
        let root = shapes.add_root();
        for id in [
            ShapeId(0),
            ShapeId(255),
            ShapeId(root.0 + 1),
            ShapeId::IN_TABLE,
        ] {
            assert_eq!(shapes.position(id, A), None);
            assert_eq!(shapes.with_name(id, A), None);
            assert_eq!(shapes.names(id), []);
        }
        // An instance can start with a table if there are no ids for shapes left.
        let mut holder = Standalone::new(ShapeId::IN_TABLE);
        assert_eq!(holder.get(&shapes, A), None);
        assert_eq!(holder.remove(&mut shapes, A), Ok(None));
        set_all(&mut holder, &mut shapes, [B, A]);
        assert_has(&holder, &shapes, &[B, A]);
    }

    #[test]
    fn only_built_in_types_are_shapes() {
        assert_eq!(
            ShapeId::of_type(TypeId::LIST),
            ShapeId(u32::from(TypeId::LIST.0))
        );
        assert_eq!(ShapeId::of_type(TypeId::TYPE), ShapeId::IN_TABLE);
        assert_eq!(ShapeId::of_type(TypeId::FUNCTION), ShapeId::IN_TABLE);
        assert_eq!(ShapeId::of_type(TypeId::SUPER), ShapeId::IN_TABLE);
        assert_eq!(ShapeId::of_type(TypeId::MODULE), ShapeId::IN_TABLE);
        assert_eq!(ShapeId::of_type(TypeId(255)), ShapeId(255));
        assert_eq!(ShapeId::of_type(TypeId(256)), ShapeId::IN_TABLE);
    }
}
