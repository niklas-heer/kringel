//! Typed values at the host boundary. Only the private traits see VM values.

mod containers;
mod scalar;

#[cfg(test)]
mod tests;

use std::fmt;

use crate::error::Raised;
use crate::value::Value;
use crate::{Handle, HostError, Vm};

/// A Rust value that can be passed to Python.
///
/// Integers, floats, booleans, strings (including `&str`), [`Bytes`], handles,
/// vectors, maps and tuples of up to four items can be nested. A `HashMap`,
/// `BTreeMap` or array of key-value pairs becomes a dictionary. Use `()` for
/// `None` and [`EmptyTuple`] for `()` in Python.
pub trait IntoPython: sealed::Input {}

/// An owned Rust result. Python values must match the requested type.
/// Use [`Handle`] to preserve object identity or refer to a cycle.
pub trait FromPython: sealed::Output {}

/// A tuple of up to four positional arguments. Use `()` for no arguments,
/// `((),)` for one `None` and `(EmptyTuple,)` for one empty tuple.
pub trait Arguments: sealed::Args {}

impl<T: sealed::Input> IntoPython for T {}
impl<T: sealed::Output> FromPython for T {}
impl<T: sealed::Args> Arguments for T {}

mod sealed {
    use super::{Converted, Value, Vm};

    // Keep even the signatures involving Vm and Value out of public trait bounds.
    pub struct Encoder<T>(pub(super) fn(T, &mut Vm) -> Converted<Value>);
    pub struct Decoder<T>(pub(super) fn(&mut Vm, Value) -> Converted<T>);
    pub struct Positions<T>(pub(super) fn(T, &mut Vm) -> Converted<Vec<Value>>);

    pub trait Input: Sized {
        const ENCODE: Encoder<Self>;
    }

    pub trait Output: Sized {
        const DECODE: Decoder<Self>;
    }

    pub trait Args: Sized {
        const ARGS: Positions<Self>;
    }

    impl<T: Encode> Input for T {
        const ENCODE: Encoder<Self> = Encoder(T::encode);
    }

    impl<T: Decode> Output for T {
        const DECODE: Decoder<Self> = Decoder(T::decode);
    }

    impl<T: Positional> Args for T {
        const ARGS: Positions<Self> = Positions(T::positional);
    }

    pub(super) trait Encode {
        fn encode(self, vm: &mut Vm) -> Converted<Value>;
    }

    pub(super) trait Decode: Sized {
        fn decode(vm: &mut Vm, value: Value) -> Converted<Self>;
    }

    pub(super) trait Positional {
        fn positional(self, vm: &mut Vm) -> Converted<Vec<Value>>;
    }
}

/// A Python byte string. A plain `Vec<u8>` represents a list of integers.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Bytes(pub Vec<u8>);

/// The Python tuple with no elements.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EmptyTuple;

/// Describes the part of an argument or result that could not be converted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversionError {
    path: String,
    message: String,
    overflow: bool,
}

impl ConversionError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            path: String::new(),
            message: message.into(),
            overflow: false,
        }
    }

    /// The zero-based position of the failing element, such as `[2][0].key`.
    /// An empty path refers to the whole value.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The reason the conversion failed.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Whether a number was outside the range of the requested Rust type.
    #[must_use]
    pub const fn is_overflow(&self) -> bool {
        self.overflow
    }
}

impl fmt::Display for ConversionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.path.is_empty() {
            write!(f, "{}: ", self.path)?;
        }
        f.write_str(&self.message)
    }
}

impl std::error::Error for ConversionError {}

#[derive(Debug)]
pub enum ConvertError {
    Host(HostError),
    Raised(Raised),
}

type Converted<T> = Result<T, ConvertError>;

impl From<Raised> for ConvertError {
    fn from(error: Raised) -> Self {
        Self::Raised(error)
    }
}

impl ConvertError {
    #[cold]
    fn mismatch(vm: &Vm, value: Value, expected: &str) -> Self {
        let message = format!("expected {expected}, got {}", vm.type_name(value));
        Self::Host(HostError::Conversion(ConversionError::new(message)))
    }

    #[cold]
    fn overflow(target: &str) -> Self {
        let mut error = ConversionError::new(format!("number out of range for {target}"));
        error.overflow = true;
        Self::Host(HostError::Conversion(error))
    }

    #[cold]
    pub(crate) fn at(self, prefix: &str) -> Self {
        match self {
            Self::Host(HostError::Conversion(mut error)) => {
                error.path.insert_str(0, prefix);
                Self::Host(HostError::Conversion(error))
            }
            Self::Host(error) => Self::Host(error),
            Self::Raised(error) => Self::Raised(error),
        }
    }
}

// Callers root returned values before doing anything else that can collect.
pub fn encode<T: IntoPython>(vm: &mut Vm, input: T) -> Converted<Value> {
    vm.can_collect(&[]);
    (T::ENCODE.0)(input, vm)
}

// The caller keeps the original value rooted throughout the conversion.
pub fn decode<R: FromPython>(vm: &mut Vm, value: Value) -> Converted<R> {
    vm.can_collect(&[value]);
    (R::DECODE.0)(vm, value)
}

fn tuple_items<A: Arguments>(vm: &mut Vm, args: A) -> Converted<Vec<Value>> {
    (A::ARGS.0)(args, vm)
}

pub fn arguments<A: Arguments>(vm: &mut Vm, args: A) -> Converted<Vec<Value>> {
    tuple_items(vm, args).map_err(|error| error.at("arguments"))
}
