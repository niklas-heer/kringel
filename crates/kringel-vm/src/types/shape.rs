//! Shapes: which attribute of an instance is at which position.

#![cfg_attr(
    not(test),
    allow(dead_code, reason = "instances of classes come later")
)]

use crate::heap::TypeId;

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

    /// Returns the shape of all objects that have exactly this type and no attributes.
    pub const fn of_type(id: TypeId) -> Self {
        if id.0 < Self::FIRST {
            Self(id.0)
        } else {
            Self::IN_TABLE
        }
    }
}

const _: () = assert!(TypeId::BUILT_IN_COUNT <= 256, "see `ShapeId::of_type`");
