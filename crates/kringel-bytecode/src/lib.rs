//! The compiled program format of Kringel.
//!
//! The compiler writes a [`Program`] with [`Program::to_bytes`]. The engine
//! reads it with [`load`], which also checks it, and runs only a [`VerifiedProgram`].

mod built_ins;
mod decode;
mod encode;
mod verify;

use std::error::Error;
use std::fmt;

pub use built_ins::is_missing_built_in;
pub use verify::{VerifiedProgram, load};

/// The null byte is there because Python source cannot contain one. So no script
/// looks like a compiled file.
const MAGIC: &[u8; 4] = b"KRN\0";
const VERSION: u16 = 1;

// Each constant starts with one of these bytes.
const STR_CONSTANT: u8 = 0;
const INT_CONSTANT: u8 = 1;

/// A compiled Python file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub file_name: String,
    /// Names used by [`Op::LoadGlobal`] and [`Op::StoreGlobal`].
    pub globals: Vec<String>,
    pub constants: Vec<Constant>,
    /// The first function is the module body.
    pub functions: Vec<Function>,
}

/// A value that is too large for an instruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Constant {
    Str(String),
    /// Decimal digits with an optional `-`, because integers have no size limit.
    Int(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    pub parameters: u16,
    pub registers: u16,
    /// Parameters come first. Local `i` lives in register `i`.
    pub locals: Vec<String>,
    pub instructions: Vec<Instruction>,
    /// Sorted by `start`.
    pub lines: Vec<LineEntry>,
}

/// Instructions from `start` up to the next entry belong to `line`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineEntry {
    pub start: u32,
    pub line: u32,
}

/// One operation and its operands. See [`Op`] for their meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct Instruction {
    pub op: Op,
    pub a: u16,
    pub b: u16,
    pub c: u16,
}

impl Instruction {
    #[must_use]
    pub const fn abc(op: Op, a: u16, b: u16, c: u16) -> Self {
        Self { op, a, b, c }
    }

    /// Creates an instruction with a 32-bit operand, which takes the place of `b` and `c`.
    #[must_use]
    pub const fn wide(op: Op, a: u16, value: i32) -> Self {
        let [b0, b1, c0, c1] = value.to_le_bytes();
        Self {
            op,
            a,
            b: u16::from_le_bytes([b0, b1]),
            c: u16::from_le_bytes([c0, c1]),
        }
    }

    /// The operand given to [`Instruction::wide`].
    #[must_use]
    pub const fn value(self) -> i32 {
        let [b0, b1] = self.b.to_le_bytes();
        let [c0, c1] = self.c.to_le_bytes();
        i32::from_le_bytes([b0, b1, c0, c1])
    }
}

/// Defines `Op` and both byte conversions from one list, so they cannot disagree.
macro_rules! ops {
    ($($(#[$doc:meta])* $name:ident = $byte:literal,)+) => {
        /// What an instruction does. `r` means register.
        ///
        /// The numbers are part of the file format.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[repr(u8)]
        pub enum Op {
            $($(#[$doc])* $name = $byte,)+
        }

        impl Op {
            const fn to_byte(self) -> u8 {
                match self {
                    $(Self::$name => $byte,)+
                }
            }

            const fn from_byte(byte: u8) -> Option<Self> {
                match byte {
                    $($byte => Some(Self::$name),)+
                    _ => None,
                }
            }
        }
    };
}

ops! {
    /// `r[a] = constants[value]`
    LoadConst = 0,
    /// `r[a] = value`
    LoadInt = 1,
    /// `r[a] =` `None` for 0, `False` for 1, `True` for 2
    LoadSpecial = 2,
    /// `r[a] = r[b]`
    Move = 3,
    /// `r[a] = globals[value]`
    LoadGlobal = 4,
    /// `globals[value] = r[a]`
    StoreGlobal = 5,
    /// Raises `UnboundLocalError` if local `a` is unset.
    CheckLocal = 6,
    /// `r[a] = r[b] + r[c]`
    Add = 7,
    /// `r[a] = r[b] - r[c]`
    Sub = 8,
    /// `r[a] = r[b] * r[c]`
    Mul = 9,
    /// `r[a] = r[b] // r[c]`
    FloorDiv = 10,
    /// `r[a] = r[b] % r[c]`
    Mod = 11,
    /// `r[a] = r[b] ** r[c]`
    Pow = 12,
    /// `r[a] = r[b] == r[c]`
    Eq = 13,
    /// `r[a] = r[b] != r[c]`
    Ne = 14,
    /// `r[a] = r[b] < r[c]`
    Lt = 15,
    /// `r[a] = r[b] <= r[c]`
    Le = 16,
    /// `r[a] = r[b] > r[c]`
    Gt = 17,
    /// `r[a] = r[b] >= r[c]`
    Ge = 18,
    /// `r[a] = -r[b]`
    Neg = 19,
    /// `r[a] = not r[b]`
    Not = 20,
    /// Jumps by `value`, counted from the next instruction.
    Jump = 21,
    /// Jumps by `value` if `r[a]` is false.
    JumpIfFalse = 22,
    /// Jumps by `value` if `r[a]` is true.
    JumpIfTrue = 23,
    /// `r[a] = functions[value]`
    MakeFunction = 24,
    /// Calls `r[b]` with `c` arguments from `r[b + 1]` on and stores the result in `r[a]`.
    Call = 25,
    /// Returns `r[a]`.
    Return = 26,
}

/// Why a compiled file cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// The file does not start like a compiled Kringel file.
    NotKringel,
    /// The file has a format version that this engine does not read.
    Version { found: u16 },
    /// The file ends too early.
    Truncated,
    /// The file is damaged. The text says how.
    Invalid(String),
}

impl fmt::Display for LoadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotKringel => write!(formatter, "this is not a compiled Kringel file"),
            Self::Version { found } => write!(
                formatter,
                "this file was compiled for Kringel format {found}, \
                 but this engine reads format {VERSION}; compile it again"
            ),
            Self::Truncated => write!(formatter, "this compiled Kringel file ends too early"),
            Self::Invalid(reason) => {
                write!(formatter, "this compiled Kringel file is damaged: {reason}")
            }
        }
    }
}

impl Error for LoadError {}
