//! What an instruction remembers about the attribute that it reads, changes or calls.
//!
//! Finding `x.name` takes a search through the classes of `x` and one through the names in
//! its shape. The result is the same as long as the shape of `x` and the epoch of all
//! classes are the same, so each instruction keeps its last result in its [`Site`].
//!
//! # What makes an entry wrong
//!
//! An entry only says where something is, never what it is, except for the function of a
//! method. The main loop compares the shape of the object and the epoch before it uses an
//! entry. This is every event after which an entry is wrong, and what notices it:
//!
//! | Event | Noticed by |
//! | --- | --- |
//! | The object has another class | shape: each class has its own tree of shapes |
//! | The object has other attributes, or got them in another order | shape |
//! | The object lost an attribute, which moves the later ones | shape |
//! | The object already has the attribute that `x.name = value` would add | shape |
//! | The object got its own attribute with the name of a method | shape |
//! | The object keeps its attributes in a table now | shape: `IN_TABLE` is never in an entry |
//! | `x` is a class, a function or `super` | shape: they are `IN_TABLE` from the start |
//! | A class or one of its bases gets or loses an attribute | epoch |
//! | A method of a class or a base is replaced | epoch: the old value is a function |
//! | A plain value in a class is replaced by a function or a descriptor | epoch: the new value is one |
//! | A descriptor, also one for `__slots__`, is replaced | epoch: the old value is one |
//! | A value in a class turns into a descriptor, because its own class gets `__get__` or `__set__` | epoch: that class gets an attribute |
//! | A class gets or loses `__getattribute__` or `__setattr__` | epoch: as for all special methods |
//! | A plain value in a class is replaced by another one | nothing: an entry only says where the value is |
//! | The values of a class move in its table | epoch: only the loss of an attribute or a new one can move them |
//! | `__getattr__` changes | nothing: only missing attributes need it, and they have no entry |
//! | `x.__class__` or `cls.__bases__` changes | cannot happen: Kringel does not support it |
//!
//! An entry holds only what the class of `x` and the shape say. A bound method also shows the
//! attributes of its function, and all bound methods share one shape. So nothing is remembered
//! about these attributes, and neither about any other result that needs more than the class.
//!
//! Some classes forbid entries at all: a flag of the class says that the program defines
//! `__getattribute__` (nothing is remembered about reading and calling) or `__setattr__`
//! (nothing about writing). The slow way looks at these flags before it fills an entry.
//!
//! # Why an entry never refers to a freed object
//!
//! The collector does not look at entries, so an entry keeps nothing alive. The function of
//! a method is an attribute of a class. Classes live as long as the engine, and
//! [`TypeTable::values`](crate::types::TypeTable::values) gives all their attributes to the
//! collector. When a function stops being an attribute of a class, the epoch changes, and
//! the epoch never has the same value again. The main loop looks at the epoch first. So a
//! function that it takes from an entry is still an attribute of a class, and alive.

#![allow(
    unsafe_code,
    reason = "a check for what the shape says would cost most of the gain"
)]
#![allow(
    clippy::arithmetic_side_effects,
    reason = "a function has far fewer registers than an u16 can count, as loading checks"
)]

use super::items::check_set;
use super::{CacheKind, Site};
use crate::error::Raised;
use crate::heap::{Member, MemberDescriptor, TypeId};
use crate::types::shape::{ShapeId, Symbol};
use crate::value::Value;
use crate::vm::Vm;

/// After so many other shapes, an instruction without an entry searches for one again.
const SEARCH_AGAIN: u8 = 16;

impl Site {
    /// Whether the entry is right for the current epoch and the shape of the object.
    #[inline]
    fn fits(&self, epoch: u64, shape: ShapeId) -> bool {
        self.epoch.get() == epoch && self.shape.get() == shape
    }

    /// Whether the instruction found nothing to remember for the last object, so that another
    /// search is probably useless too. An instruction that reads a property of objects of several
    /// classes is an example. But the next class can be a better one, so this says `false` now
    /// and then.
    fn gives_up(&self, epoch: u64) -> bool {
        if self.epoch.get() != epoch || self.kind.get() != CacheKind::Nothing {
            return false;
        }
        // An entry without a place does not need the slot, so it counts here.
        let count = self.slot.get().wrapping_add(1) % SEARCH_AGAIN;
        self.slot.set(count);
        count != 0
    }

    /// Replaces the entry as a whole, or keeps the old one as a whole. A part of an old entry
    /// together with a new part would be wrong.
    fn remember(&self, epoch: u64, shape: ShapeId, entry: Entry) {
        let Ok(slot) = u8::try_from(entry.slot) else {
            return;
        };
        if shape == ShapeId::IN_TABLE || entry.target_shape == Some(ShapeId::IN_TABLE) {
            return;
        }
        debug_assert!(shape != ShapeId::NONE, "no object has this shape");
        debug_assert!(entry.target_shape != Some(ShapeId::NONE), "as above");
        self.epoch.set(epoch);
        self.shape.set(shape);
        self.kind.set(entry.kind);
        self.slot.set(slot);
        self.class.set(entry.class);
        self.value.set(entry.function);
        self.target_shape
            .set(entry.target_shape.unwrap_or(ShapeId::IN_TABLE));
    }
}

/// What an instruction can remember for one shape and one epoch.
#[derive(Clone, Copy)]
struct Entry {
    kind: CacheKind,
    slot: usize,
    /// Only for [`CacheKind::ClassValue`].
    class: TypeId,
    /// Only for [`CacheKind::Method`].
    function: Value,
    /// Only for the kinds that add an attribute.
    target_shape: Option<ShapeId>,
}

impl Entry {
    const NOTHING: Self = Self {
        kind: CacheKind::Nothing,
        slot: 0,
        class: TypeId::UNSET,
        function: Value::UNSET,
        target_shape: None,
    };
}

/// The fast ways. Each one returns [`Value::UNSET`] or `false` if the slow way must decide.
impl Vm {
    /// `GetAttr`
    #[inline]
    pub(super) fn cached_attribute(&self, object: Value, site: &Site) -> Value {
        let Some(object) = self.heap.cached_object(object) else {
            return Value::UNSET;
        };
        if site.fits(self.class_epoch(), object.shape()) && site.kind.get() == CacheKind::Inline {
            // SAFETY: `remember_place` only uses this kind if the slot is an inline one for
            // this shape.
            return unsafe { object.read(site.slot.get()) };
        }
        Value::UNSET
    }

    /// `SetAttr`
    #[inline]
    pub(super) fn set_cached_attribute(
        &mut self,
        object: Value,
        value: Value,
        site: &Site,
    ) -> bool {
        let epoch = self.class_epoch();
        let Some(object) = self.heap.cached_object_mut(object) else {
            return false;
        };
        if value == Value::UNSET || !site.fits(epoch, object.shape()) {
            return false;
        }
        match site.kind.get() {
            // SAFETY: `remember_place` only uses this kind if the slot is an inline one for
            // this shape, and if the shape has an attribute there.
            CacheKind::Inline => unsafe { object.write(site.slot.get(), value) },
            // SAFETY: `remember_addition` only uses this kind if the slot is an inline one for
            // this shape, and if the new shape adds exactly this slot.
            CacheKind::InlineAddition => unsafe {
                object.add(site.slot.get(), value, site.target_shape.get());
            },
            _ => return false,
        }
        true
    }

    /// `LoadMethod`. Returns the function that gets the object as its first argument.
    #[inline]
    pub(super) fn cached_method(&self, object: Value, site: &Site) -> Value {
        let Some(object) = self.heap.cached_object(object) else {
            return Value::UNSET;
        };
        if site.fits(self.class_epoch(), object.shape()) && site.kind.get() == CacheKind::Method {
            return site.value.get();
        }
        Value::UNSET
    }
}

/// The slow ways, which also fill the entries.
impl Vm {
    /// `GetAttr`
    #[inline(never)]
    pub(super) fn load_attribute(&mut self, object: Value, site: &Site) -> Result<Value, Raised> {
        check_set(object)?;
        let (epoch, shape) = (self.class_epoch(), self.heap.shape(object));
        let is_known = site.fits(epoch, shape);
        if is_known {
            let slot = usize::from(site.slot.get());
            let value = match site.kind.get() {
                CacheKind::Place => self.heap.get_cached_slot(object, shape, slot),
                CacheKind::ClassValue => self.class_value(site.class.get(), slot, site.name),
                _ => None,
            };
            if let Some(value) = value {
                return Ok(value);
            }
        }
        if !is_known && !site.gives_up(epoch) && shape != ShapeId::IN_TABLE {
            let place = self.readable_place(object, site.name)?;
            if let Some(slot) = place.and_then(|place| self.shapes.position(shape, place)) {
                self.remember_place(object, slot, site);
                if let Some(value) = self.heap.get_cached_slot(object, shape, slot) {
                    return Ok(value);
                }
            } else if place.is_some()
                && let Some((class, slot, value)) = self.find_class_value(object, site.name)
            {
                let entry = Entry {
                    kind: CacheKind::ClassValue,
                    slot,
                    class,
                    ..Entry::NOTHING
                };
                site.remember(self.class_epoch(), shape, entry);
                return Ok(value);
            } else {
                site.remember(self.class_epoch(), shape, Entry::NOTHING);
            }
        }
        self.get_attr_in_registers(object, site.name)
    }

    /// `SetAttr`. Returns the object.
    #[inline(never)]
    pub(super) fn store_attribute(
        &mut self,
        object: Value,
        value: Value,
        site: &Site,
    ) -> Result<Value, Raised> {
        check_set(object)?;
        check_set(value)?;
        let (epoch, shape) = (self.class_epoch(), self.heap.shape(object));
        let is_known = site.fits(epoch, shape);
        if is_known {
            let is_done = match site.kind.get() {
                CacheKind::Place => {
                    let slot = usize::from(site.slot.get());
                    self.heap.set_cached_slot(object, shape, slot, value)
                }
                CacheKind::Addition => {
                    let target = site.target_shape.get();
                    self.heap.push_cached_slot(object, shape, target, value)?
                }
                _ => false,
            };
            if is_done {
                return Ok(object);
            }
        }
        if is_known || shape == ShapeId::IN_TABLE || site.gives_up(epoch) {
            self.set_attr_in_registers(object, site.name, value)?;
            return Ok(object);
        }
        let place = self.writable_place(object, site.name)?;
        if let Some(slot) = place.and_then(|place| self.shapes.position(shape, place)) {
            self.remember_place(object, slot, site);
            if self.heap.set_cached_slot(object, shape, slot, value) {
                return Ok(object);
            }
        }
        self.set_attr_in_registers(object, site.name, value)?;
        match place {
            Some(place) => self.remember_addition(object, shape, place, site),
            None => site.remember(self.class_epoch(), shape, Entry::NOTHING),
        }
        Ok(object)
    }

    /// `LoadMethod`. Stores what a call needs in the register `target` and the next one.
    #[inline(never)]
    pub(super) fn load_method(
        &mut self,
        object: Value,
        site: &Site,
        target: u16,
    ) -> Result<(), Raised> {
        check_set(object)?;
        let shape = self.heap.shape(object);
        let found = self.find_method(object, site.name)?;
        // The receiver of a method that `super` finds is another object, but `super` has no
        // shape for an entry.
        if found.is_plain {
            let entry = Entry {
                kind: CacheKind::Method,
                function: found.function,
                ..Entry::NOTHING
            };
            site.remember(self.class_epoch(), shape, entry);
        }
        self.interpreter.set_local(target, found.function);
        self.interpreter.set_local(target + 1, found.receiver);
        Ok(())
    }

    /// Remembers an attribute that the shape of the object has.
    fn remember_place(&self, object: Value, slot: usize, site: &Site) {
        let kind = if self.heap.has_inline_slot(object, slot) {
            CacheKind::Inline
        } else {
            CacheKind::Place
        };
        let entry = Entry {
            kind,
            slot,
            ..Entry::NOTHING
        };
        site.remember(self.class_epoch(), self.heap.shape(object), entry);
    }

    /// Remembers that writing an attribute has added it.
    fn remember_addition(&self, object: Value, old: ShapeId, place: Symbol, site: &Site) {
        let new = self.heap.shape(object);
        let Some(slot) = self.shapes.added_position(old, new, place) else {
            return;
        };
        let kind = if self.heap.has_inline_slot(object, slot) {
            CacheKind::InlineAddition
        } else {
            CacheKind::Addition
        };
        let entry = Entry {
            kind,
            slot,
            target_shape: Some(new),
            ..Entry::NOTHING
        };
        site.remember(self.class_epoch(), old, entry);
    }

    /// Returns the name of the attribute of the object itself that `object.name` reads if the
    /// object has it, or `None` if its class decides in another way.
    fn readable_place(&mut self, object: Value, name: Symbol) -> Result<Option<Symbol>, Raised> {
        let class = self.type_of(object);
        if self.type_object(class).flags.has_custom_getattribute() {
            return Ok(None);
        }
        let attribute = self.lookup_type(class, name)?.into_option();
        Ok(match attribute {
            Some(attribute) if self.reads_first(attribute) => self.slot_place(attribute),
            _ => Some(name),
        })
    }

    /// Like [`Vm::readable_place`], for `object.name = value`.
    fn writable_place(&mut self, object: Value, name: Symbol) -> Result<Option<Symbol>, Raised> {
        let class = self.type_of(object);
        if self.type_object(class).flags.has_custom_setattr() {
            return Ok(None);
        }
        let attribute = self.lookup_type(class, name)?.into_option();
        Ok(match attribute {
            Some(attribute) if self.is_data_descriptor(attribute) => self.slot_place(attribute),
            _ => Some(name),
        })
    }

    /// Returns where the value for a descriptor of `__slots__` is.
    ///
    /// A program can put the descriptor into a class that has nothing to do with it. The name
    /// of the place belongs to one class, so the shapes of other classes do not have it.
    fn slot_place(&self, attribute: Value) -> Option<Symbol> {
        match self.heap.get::<MemberDescriptor>(attribute)?.member {
            Member::Slot { place, .. } => Some(place),
            Member::Computed(_) => None,
        }
    }
}

/// For the tests, which also check that there are entries at all.
#[cfg(test)]
impl Vm {
    /// Returns the kind of the first entry of a Python function, if it is right for `object`
    /// now, and the slot in it.
    pub fn remembered(&self, function: Value, object: Value) -> Option<(String, u8)> {
        let code = self.heap.get::<crate::heap::Function>(function)?.code;
        let site = self
            .interpreter
            .codes
            .get(usize::try_from(code.0).ok()?)?
            .sites
            .first()?;
        let is_right = site.fits(self.class_epoch(), self.heap.shape(object));
        is_right.then(|| (format!("{:?}", site.kind.get()), site.slot.get()))
    }
}
