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
//! | `x` is a function, `super`, or a class with a custom metaclass | shape: `IN_TABLE` is never matched by shape, and `type`-keyed entries require exact `type` |
//! | `x` is a plain class (`type(x) is type`) | `type`-keyed entry (`TypeClassValue`, `TypeMethod`, `TypeUnboundMethod`) |
//! | A class or one of its bases gets or loses an attribute | epoch |
//! | A method, staticmethod, classmethod, or property of a class or a base is replaced | epoch: the old value is one |
//! | A `property`, `classmethod`, or `staticmethod` is re-initialized in place (`__init__`) | epoch: `descriptor.rs` bumps it |
//! | A plain value in a class is replaced by a function or a descriptor | epoch: the new value is one |
//! | A descriptor, also one for `__slots__`, is replaced | epoch: the old value is one |
//! | A value in a class turns into a descriptor, because its own class gets `__get__` or `__set__` | epoch: that class gets an attribute |
//! | A class gets or loses `__getattribute__`, `__getattr__`, or `__setattr__` | epoch: as for all special methods |
//! | A plain value in a class is replaced by another one | nothing: `ClassValue` and `TypeClassValue` only say where the value is |
//! | The values of a class move in its table | epoch: only the loss of an attribute or a new one can move them |
//! | `x.__class__` or `cls.__bases__` changes | cannot happen: Kringel does not support it |
//!
//! An entry holds only what the class of `x` and the shape (or exact `type`) say. A bound method
//! also shows the attributes of its function, and all bound methods share one shape. So nothing is
//! remembered about these attributes, and neither about any other result that needs more than the
//! class.
//!
//! Some classes forbid entries at all: a flag of the class says that the program defines
//! `__getattribute__` (nothing is remembered about reading and calling), `__getattr__` (no
//! `@property` getter entry, so `AttributeError` still reaches `__getattr__`), or `__setattr__`
//! (nothing about writing). The slow way looks at these flags before it fills an entry.
//!
//! # Why an entry never refers to a freed object
//!
//! The collector does not look at entries, so an entry keeps nothing alive. Every value kept in
//! [`Site::value`] is either an exact `type` object (permanent root in `TypeTable::values`), an
//! attribute of a class, or the function inside a `property`, `classmethod`, or `staticmethod`
//! stored on a class. Classes live as long as the engine, and
//! [`TypeTable::values`](crate::types::TypeTable::values) gives all their attributes to the
//! collector. When such an attribute is removed or replaced, or its descriptor is re-initialized,
//! the epoch changes and never repeats. The main loop checks the epoch first, so any value taken
//! from an entry is still alive.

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
use crate::heap::{Function, Member, MemberDescriptor, Property, Type, TypeId};
use crate::types::attribute::MethodCache;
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

    /// Replaces the entry with one keyed on an exact `type` object instead of a shape.
    /// Stores [`ShapeId::NONE`] in `shape` so [`Site::fits`] never matches any object by shape.
    fn remember_type(&self, epoch: u64, class_value: Value, entry: Entry) {
        let Ok(slot) = u8::try_from(entry.slot) else {
            return;
        };
        debug_assert!(class_value != Value::UNSET);
        self.epoch.set(epoch);
        self.shape.set(ShapeId::NONE);
        self.kind.set(entry.kind);
        self.slot.set(slot);
        self.class.set(entry.class);
        self.value.set(class_value);
        self.target_shape.set(ShapeId::IN_TABLE);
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

    /// Fast lookup for non-inline `GetAttr` entries (`TypeClassValue`, `ClassValue`, `Place`).
    /// The caller has already verified `site.epoch.get() == self.class_epoch()`.
    #[inline]
    pub(super) fn cached_other_attribute(
        &self,
        object: Value,
        site: &Site,
        kind: CacheKind,
    ) -> Value {
        let slot = usize::from(site.slot.get());
        match kind {
            CacheKind::TypeClassValue if site.value.get() == object => self
                .class_value(site.class.get(), slot, site.name)
                .unwrap_or(Value::UNSET),
            CacheKind::ClassValue if self.heap.shape(object) == site.shape.get() => self
                .class_value(site.class.get(), slot, site.name)
                .unwrap_or(Value::UNSET),
            CacheKind::Place => {
                let shape = site.shape.get();
                if self.heap.shape(object) == shape {
                    self.heap
                        .get_cached_slot(object, shape, slot)
                        .unwrap_or(Value::UNSET)
                } else {
                    Value::UNSET
                }
            }
            _ => Value::UNSET,
        }
    }

    /// Returns the cached `@property` getter or setter function if `site` holds
    /// [`CacheKind::Property`] for `object` at the current epoch, or [`Value::UNSET`].
    #[inline]
    pub(super) fn cached_property(&self, object: Value, site: &Site) -> Value {
        if site.epoch.get() == self.class_epoch()
            && site.kind.get() == CacheKind::Property
            && self.heap.shape(object) == site.shape.get()
        {
            return site.value.get();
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

    /// Fast lookup for non-`Method` `LoadMethod` entries: exact `type` callables, instance
    /// static/class methods, own slot callables (also for Step 4 modules), and plain class
    /// callables such as nested constructors.
    #[inline]
    pub(super) fn cached_other_method(&self, object: Value, site: &Site) -> Option<(Value, Value)> {
        if site.epoch.get() != self.class_epoch() {
            return None;
        }
        let kind = site.kind.get();
        match kind {
            CacheKind::TypeMethod | CacheKind::TypeUnboundMethod => {
                let class = self.heap.get_exact::<Type>(object)?;
                if class.id != site.class.get() {
                    return None;
                }
                let receiver = if kind == CacheKind::TypeMethod {
                    object
                } else {
                    Value::UNSET
                };
                Some((site.value.get(), receiver))
            }
            CacheKind::TypeClassValue => (site.value.get() == object)
                .then(|| {
                    self.class_value(site.class.get(), usize::from(site.slot.get()), site.name)
                })
                .flatten()
                .map(|function| (function, Value::UNSET)),
            CacheKind::Inline => {
                let cached = self.heap.cached_object(object)?;
                if cached.shape() != site.shape.get() {
                    return None;
                }
                // SAFETY: `remember_place` only uses `Inline` if the slot is inline for
                // this shape.
                let function = unsafe { cached.read(site.slot.get()) };
                (function != Value::UNSET).then_some((function, Value::UNSET))
            }
            CacheKind::UnboundMethod
            | CacheKind::ClassMethod
            | CacheKind::ClassValue
            | CacheKind::Place => {
                let shape = site.shape.get();
                if self.heap.shape(object) != shape {
                    return None;
                }
                match kind {
                    CacheKind::UnboundMethod => Some((site.value.get(), Value::UNSET)),
                    CacheKind::ClassMethod => {
                        Some((site.value.get(), self.type_value(site.class.get())))
                    }
                    CacheKind::ClassValue => self
                        .class_value(site.class.get(), usize::from(site.slot.get()), site.name)
                        .map(|function| (function, Value::UNSET)),
                    CacheKind::Place => self
                        .heap
                        .get_cached_slot(object, shape, usize::from(site.slot.get()))
                        .map(|function| (function, Value::UNSET)),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// The slow ways, which also fill the entries.
impl Vm {
    /// `GetAttr`. Returns [`Value::UNSET`] if it remembered [`CacheKind::Property`], so the main
    /// loop can push the getter's frame directly.
    #[cold]
    #[inline(never)]
    pub(super) fn load_attribute(&mut self, object: Value, site: &Site) -> Result<Value, Raised> {
        check_set(object)?;
        let (epoch, shape) = (self.class_epoch(), self.heap.shape(object));
        let is_known = site.fits(epoch, shape);
        if !is_known && !site.gives_up(epoch) {
            if shape != ShapeId::IN_TABLE {
                match self.classify_read(object, site.name)? {
                    Readable::Place(place) => {
                        if let Some(slot) = self.shapes.position(shape, place) {
                            self.remember_place(object, slot, site);
                            if let Some(value) = self.heap.get_cached_slot(object, shape, slot) {
                                return Ok(value);
                            }
                        } else if let Some((class, slot, value)) =
                            self.find_class_value(object, site.name)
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
                    Readable::PropertyGetter(getter) => {
                        let entry = Entry {
                            kind: CacheKind::Property,
                            function: getter,
                            ..Entry::NOTHING
                        };
                        site.remember(self.class_epoch(), shape, entry);
                        return Ok(Value::UNSET);
                    }
                    Readable::Other => site.remember(self.class_epoch(), shape, Entry::NOTHING),
                }
            } else if let Some((class, slot, value)) =
                self.find_type_class_value(object, site.name)?
            {
                let entry = Entry {
                    kind: CacheKind::TypeClassValue,
                    slot,
                    class,
                    ..Entry::NOTHING
                };
                site.remember_type(self.class_epoch(), object, entry);
                return Ok(value);
            }
        }
        self.get_attr_in_registers(object, site.name)
    }

    /// `SetAttr`. Returns the object, or [`Value::UNSET`] if it remembered
    /// [`CacheKind::Property`] so the main loop can push the setter's frame directly.
    #[cold]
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
        match self.classify_write(object, site.name)? {
            Writable::Place(place) => {
                if let Some(slot) = self.shapes.position(shape, place) {
                    self.remember_place(object, slot, site);
                    if self.heap.set_cached_slot(object, shape, slot, value) {
                        return Ok(object);
                    }
                }
                self.set_attr_in_registers(object, site.name, value)?;
                self.remember_addition(object, shape, place, site);
            }
            Writable::PropertySetter(setter) => {
                let entry = Entry {
                    kind: CacheKind::Property,
                    function: setter,
                    ..Entry::NOTHING
                };
                site.remember(self.class_epoch(), shape, entry);
                return Ok(Value::UNSET);
            }
            Writable::Other => {
                self.set_attr_in_registers(object, site.name, value)?;
                site.remember(self.class_epoch(), shape, Entry::NOTHING);
            }
        }
        Ok(object)
    }

    /// `LoadMethod`. Stores what a call needs in the register `target` and the next one.
    #[cold]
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
        let epoch = self.class_epoch();
        match found.cache {
            MethodCache::None => {}
            MethodCache::OwnSlot(slot) => self.remember_place(object, slot, site),
            MethodCache::Method
            | MethodCache::UnboundMethod
            | MethodCache::ClassMethod(_)
            | MethodCache::ClassValue(_, _) => {
                let entry = match found.cache {
                    MethodCache::Method => Entry {
                        kind: CacheKind::Method,
                        function: found.function,
                        ..Entry::NOTHING
                    },
                    MethodCache::UnboundMethod => Entry {
                        kind: CacheKind::UnboundMethod,
                        function: found.function,
                        ..Entry::NOTHING
                    },
                    MethodCache::ClassMethod(class) => Entry {
                        kind: CacheKind::ClassMethod,
                        class,
                        function: found.function,
                        ..Entry::NOTHING
                    },
                    MethodCache::ClassValue(class, slot) => Entry {
                        kind: CacheKind::ClassValue,
                        slot,
                        class,
                        ..Entry::NOTHING
                    },
                    _ => Entry::NOTHING,
                };
                site.remember(epoch, shape, entry);
            }
            MethodCache::TypeMethod(class) => site.remember_type(
                epoch,
                found.function,
                Entry {
                    kind: CacheKind::TypeMethod,
                    class,
                    ..Entry::NOTHING
                },
            ),
            MethodCache::TypeUnboundMethod(class) => site.remember_type(
                epoch,
                found.function,
                Entry {
                    kind: CacheKind::TypeUnboundMethod,
                    class,
                    ..Entry::NOTHING
                },
            ),
            MethodCache::TypeClassValue(class, slot) => site.remember_type(
                epoch,
                object,
                Entry {
                    kind: CacheKind::TypeClassValue,
                    slot,
                    class,
                    ..Entry::NOTHING
                },
            ),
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

    /// Classifies how `object.name` is read: an own attribute or `__slots__` place, an exact
    /// `property` with an exact Python function getter (when the class has no `__getattr__`), or
    /// something else.
    fn classify_read(&mut self, object: Value, name: Symbol) -> Result<Readable, Raised> {
        let class = self.type_of(object);
        let flags = self.type_object(class).flags;
        if flags.has_custom_getattribute() {
            return Ok(Readable::Other);
        }
        let attribute = self.lookup_type(class, name)?.into_option();
        Ok(match attribute {
            Some(attribute) if self.reads_first(attribute) => {
                if let Some(place) = self.slot_place(attribute) {
                    Readable::Place(place)
                } else if !flags.has_getattr()
                    && let Some(property) = self.heap.get_exact::<Property>(attribute)
                    && self.heap.get_exact::<Function>(property.getter).is_some()
                {
                    Readable::PropertyGetter(property.getter)
                } else {
                    Readable::Other
                }
            }
            _ => Readable::Place(name),
        })
    }

    /// Like [`Vm::classify_read`], for `object.name = value`.
    fn classify_write(&mut self, object: Value, name: Symbol) -> Result<Writable, Raised> {
        let class = self.type_of(object);
        if self.type_object(class).flags.has_custom_setattr() {
            return Ok(Writable::Other);
        }
        let attribute = self.lookup_type(class, name)?.into_option();
        Ok(match attribute {
            Some(attribute) if self.is_data_descriptor(attribute) => {
                if let Some(place) = self.slot_place(attribute) {
                    Writable::Place(place)
                } else if let Some(property) = self.heap.get_exact::<Property>(attribute)
                    && self.heap.get_exact::<Function>(property.setter).is_some()
                {
                    Writable::PropertySetter(property.setter)
                } else {
                    Writable::Other
                }
            }
            _ => Writable::Place(name),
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

/// What [`Vm::classify_read`] finds for a shape-backed object.
enum Readable {
    Place(Symbol),
    PropertyGetter(Value),
    Other,
}

/// What [`Vm::classify_write`] finds for a shape-backed object.
enum Writable {
    Place(Symbol),
    PropertySetter(Value),
    Other,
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
