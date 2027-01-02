//! The compiled program format of Kringel.
//!
//! The compiler writes a [`Program`] with [`Program::to_bytes`]. The engine
//! reads it with [`load`], which also checks it, and runs only a [`VerifiedProgram`].

mod built_ins;
mod compile;
mod decode;
mod encode;
mod verify;

use std::error::Error;
use std::fmt;

pub use built_ins::is_missing_built_in;
pub use compile::{CompileError, CompileErrorKind, CompileMode, SyntaxLocation};
pub use verify::{ProgramIdentity, VerifiedProgram, load};

/// The null byte is there because Python source cannot contain one. So no script
/// looks like a compiled file.
const MAGIC: &[u8; 4] = b"KRN\0";
const VERSION: u16 = 3;

// Each constant starts with one of these bytes.
const NONE_CONSTANT: u8 = 0;
const FALSE_CONSTANT: u8 = 1;
const TRUE_CONSTANT: u8 = 2;
const ELLIPSIS_CONSTANT: u8 = 3;
const STR_CONSTANT: u8 = 4;
const BYTES_CONSTANT: u8 = 5;
const INT_CONSTANT: u8 = 6;
const FLOAT_CONSTANT: u8 = 7;
const TUPLE_CONSTANT: u8 = 8;

/// A compiled Python file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub file_name: String,
    /// Names used by [`Op::LoadGlobal`], [`Op::StoreGlobal`] and [`Op::DeleteGlobal`].
    pub globals: Vec<String>,
    /// Names of attributes, registered modules and variables in class bodies.
    pub names: Vec<String>,
    pub constants: Vec<Constant>,
    /// The first function is the module body.
    pub functions: Vec<Function>,
}

/// A value that an instruction or another constant refers to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Constant {
    None,
    False,
    True,
    Ellipsis,
    Str(String),
    Bytes(Vec<u8>),
    /// Hexadecimal digits with an optional `-`, because integers have no size
    /// limit. Reading decimal digits takes much longer for large numbers.
    Int(String),
    /// The bits of an `f64`, so that `0.0` and `-0.0` stay apart.
    Float(u64),
    /// Indexes of earlier constants, so a tuple cannot contain itself.
    Tuple(Vec<u32>),
}

/// How a call starts this function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FunctionKind {
    Plain = 0,
    Generator = 1,
    Coroutine = 2,
}

/// The innermost handler for instructions in `start..end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExceptionHandler {
    pub start: u32,
    pub end: u32,
    pub target: u32,
    /// Register to receive the exception.
    pub exc: u16,
    /// Handled slots in this frame to retain before pushing it, including empty slots.
    pub keep: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub kind: FunctionKind,
    /// Disjoint ranges sorted by start instruction.
    pub handlers: Vec<ExceptionHandler>,
    pub name: String,
    /// The name with the classes and functions around it, such as `C.f`.
    pub qualified_name: String,
    pub doc: Option<String>,
    pub positional_only: u16,
    /// Includes the positional-only parameters.
    pub positional: u16,
    pub keyword_only: u16,
    /// Whether there is a parameter like `*args`.
    pub has_rest: bool,
    /// Whether there is a parameter like `**kwargs`.
    pub has_keywords: bool,
    pub registers: u16,
    /// Local `i` lives in register `i`. The order is positional parameters,
    /// keyword-only parameters, `*args`, `**kwargs`, then all other locals.
    /// Use [`local_name`] to strip the range of an inlined comprehension.
    pub locals: Vec<String>,
    /// A call copies the cells of the closure to the registers from here on.
    pub first_free: u16,
    /// Names of variables that belong to a function around this one.
    pub free: Vec<String>,
    /// One index into [`Program::names`] for each [`Op::GetAttr`], [`Op::SetAttr`]
    /// and [`Op::LoadMethod`]. The engine keeps a cache for each site, so two
    /// instructions cannot use the same one.
    pub sites: Vec<u32>,
    pub instructions: Vec<Instruction>,
    /// Sorted by `start`.
    pub lines: Vec<LineEntry>,
}

const COMPREHENSION_PREFIX: &str = ".comp:";

/// Keep inlined scopes in the existing local name table.
///
/// The leading dot cannot collide with a Python identifier. A `while` test is emitted twice,
/// so a single target can have more than one instruction range.
#[must_use]
pub fn comprehension_local(local: &str, start: usize, end: usize) -> String {
    let rest = local.strip_prefix(COMPREHENSION_PREFIX).unwrap_or(local);
    format!("{COMPREHENSION_PREFIX}{start}-{end}:{rest}")
}

/// The Python name, without any visibility information.
#[must_use]
pub fn local_name(local: &str) -> &str {
    comprehension_target(local).map_or(local, |target| target.name)
}

/// A loop target in an inlined comprehension.
pub struct ComprehensionTarget<'a> {
    pub name: &'a str,
    ranges: &'a str,
}

impl ComprehensionTarget<'_> {
    #[must_use]
    pub fn contains(&self, pc: u32) -> bool {
        self.ranges.split(':').any(|range| {
            let Some((start, end)) = range.split_once('-') else {
                return false;
            };
            let (Ok(start), Ok(end)) = (start.parse::<u32>(), end.parse::<u32>()) else {
                return false;
            };
            (start..end).contains(&pc)
        })
    }
}

/// Older programs have only plain names.
#[must_use]
pub fn comprehension_target(local: &str) -> Option<ComprehensionTarget<'_>> {
    let (ranges, name) = local.strip_prefix(COMPREHENSION_PREFIX)?.rsplit_once(':')?;
    Some(ComprehensionTarget { name, ranges })
}

impl Function {
    /// The compiler reserves the first local of a class body for its namespace.
    #[must_use]
    pub fn is_class_body(&self) -> bool {
        self.locals.first().is_some_and(|name| name == ".namespace")
    }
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
        /// What an instruction does. `r` means register, and `cell(x)` the
        /// variable in the cell `x`.
        ///
        /// A bit in the instruction says if an optional operand is there. An unset
        /// register cannot say it, because temporary registers keep old values.
        ///
        /// The numbers are part of the file format.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[repr(u8)]
        pub enum Op {
            $($(#[$doc])* $name = $byte,)+
        }

        impl Op {
            /// Every operation, in the order of its number.
            pub const ALL: &[Self] = &[$(Self::$name,)+];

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
    /// `r[a] =` `None` for 0, `False` for 1, `True` for 2, `Ellipsis` for 3,
    /// `NotImplemented` for 4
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
    /// Unsets `globals[value]`. Raises `NameError` if it is unset already.
    DeleteGlobal = 27,
    /// Unsets local `a`. Raises `UnboundLocalError` if it is unset already.
    DeleteLocal = 28,
    /// `r[a] =` a new cell. It is empty for `b = 0` and holds the old `r[a]` for `b = 1`.
    MakeCell = 29,
    /// `r[a] = cell(r[b])`. Raises an error if the variable is unset.
    LoadCell = 30,
    /// `cell(r[a]) = r[b]`
    StoreCell = 31,
    /// Unsets `cell(r[a])`. Raises an error if it is unset already.
    DeleteCell = 32,
    /// `r[a] = r[b] / r[c]`
    TrueDiv = 33,
    /// `r[a] = r[b] @ r[c]`
    MatMul = 34,
    /// `r[a] = r[b] << r[c]`
    LShift = 35,
    /// `r[a] = r[b] >> r[c]`
    RShift = 36,
    /// `r[a] = r[b] & r[c]`
    And = 37,
    /// `r[a] = r[b] | r[c]`
    Or = 38,
    /// `r[a] = r[b] ^ r[c]`
    Xor = 39,
    /// `r[a] = r[b] += r[c]`
    InPlaceAdd = 40,
    /// `r[a] = r[b] -= r[c]`
    InPlaceSub = 41,
    /// `r[a] = r[b] *= r[c]`
    InPlaceMul = 42,
    /// `r[a] = r[b] //= r[c]`
    InPlaceFloorDiv = 43,
    /// `r[a] = r[b] %= r[c]`
    InPlaceMod = 44,
    /// `r[a] = r[b] **= r[c]`
    InPlacePow = 45,
    /// `r[a] = r[b] /= r[c]`
    InPlaceTrueDiv = 46,
    /// `r[a] = r[b] @= r[c]`
    InPlaceMatMul = 47,
    /// `r[a] = r[b] <<= r[c]`
    InPlaceLShift = 48,
    /// `r[a] = r[b] >>= r[c]`
    InPlaceRShift = 49,
    /// `r[a] = r[b] &= r[c]`
    InPlaceAnd = 50,
    /// `r[a] = r[b] |= r[c]`
    InPlaceOr = 51,
    /// `r[a] = r[b] ^= r[c]`
    InPlaceXor = 52,
    /// `r[a] = r[b] is r[c]`
    Is = 53,
    /// `r[a] = r[b] is not r[c]`
    IsNot = 54,
    /// `r[a] = r[b] in r[c]`
    In = 55,
    /// `r[a] = r[b] not in r[c]`
    NotIn = 56,
    /// `r[a] = +r[b]`
    Pos = 57,
    /// `r[a] = ~r[b]`
    Invert = 58,
    /// `r[a] = iter(r[b])`
    GetIter = 59,
    /// `r[a] = next(r[b])`, and skips the next instruction, which is a [`Op::Jump`].
    /// At the end of the iterator, this changes nothing and does not skip the jump.
    ForIter = 60,
    /// Sets the `c` registers from `r[a]` on to the items of `r[b]`.
    /// Writes nothing before all items are there.
    Unpack = 61,
    /// Like [`Op::Unpack`], but one target has a star and takes a list. The high byte
    /// of `c` is the number of targets before it, and the low byte the number after it.
    UnpackRest = 62,
    /// `r[a] =` a list of the `c` registers from `r[b]` on
    BuildList = 63,
    /// `r[a] =` a tuple of the `c` registers from `r[b]` on
    BuildTuple = 64,
    /// `r[a] =` a set of the `c` registers from `r[b]` on
    BuildSet = 65,
    /// `r[a] =` the `c` strings from `r[b]` on in one string
    BuildString = 66,
    /// `r[a] =` a dictionary of `c` pairs from `r[b]` on. Each key comes before its value.
    BuildDict = 67,
    /// `r[a].append(r[b])` for the list `r[a]`
    ListAppend = 68,
    /// `r[a].add(r[b])` for the set `r[a]`
    SetAdd = 69,
    /// `r[a][r[b]] = r[c]` for the dictionary `r[a]`
    DictSet = 70,
    /// `r[a].extend(r[b])` for the list `r[a]`
    ListExtend = 71,
    /// `r[a].update(r[b])` for the set `r[a]`
    SetUpdate = 72,
    /// `r[a].update(r[b])` for the dictionary `r[a]`
    DictUpdate = 73,
    /// Like [`Op::DictUpdate`] for the keywords of a call. A repeated name is an error. The
    /// message names what is called: this reads it from `r[a - 2]`, where the compiler puts
    /// the callee, or the name of the class in a class statement. So the dictionary must be
    /// two registers after it, as [`Op::CallSpread`] and [`Op::MakeClass`] need it anyway.
    KeywordsUpdate = 74,
    /// `r[a] = tuple(r[b])` for the list `r[b]`
    ListToTuple = 75,
    /// `r[a] = format(r[b])`. The low two bits of `c` choose the conversion before that:
    /// 0 for none, 1 for `!s`, 2 for `!r`, 3 for `!a`. If bit 2 is set, `r[b + 1]` is the
    /// format specification.
    FormatValue = 76,
    /// `r[a] = slice(r[b], r[b + 1], r[b + 2])`
    BuildSlice = 77,
    /// `r[a] = r[b][r[c]]`
    GetItem = 78,
    /// `r[a][r[b]] = r[c]`
    SetItem = 79,
    /// `del r[a][r[b]]`
    DeleteItem = 80,
    /// `r[a] = r[b].name` with the name of site `c`
    GetAttr = 81,
    /// `r[a].name = r[b]` with the name of site `c`
    SetAttr = 82,
    /// `del r[a].name` with `names[value]`
    DeleteAttr = 83,
    /// Prepares a call of `r[b].name` with the name of site `c`. For a method, `r[a]` is
    /// its function and `r[a + 1]` is `r[b]`. For any other attribute, `r[a]` is its value
    /// and `r[a + 1]` is unset.
    LoadMethod = 84,
    /// Calls what [`Op::LoadMethod`] stored at `r[b]`, with `c` arguments from `r[b + 2]`
    /// on, and stores the result in `r[a]`.
    CallMethod = 85,
    /// Like [`Op::Call`], but the last arguments have names. [`Op::KeywordNames`] follows.
    CallKeywords = 86,
    /// Belongs to the [`Op::CallKeywords`] before it and does nothing on its own.
    /// `constants[value]` is a tuple with the names of the last arguments.
    KeywordNames = 87,
    /// Calls `r[b]` with the items of the iterable `r[b + 1]`, and with the mapping
    /// `r[b + 2]` as keywords if `c = 1`. Stores the result in `r[a]`.
    CallSpread = 88,
    /// Gives the function `r[a]` the tuple `r[b]` as default values.
    SetDefaults = 89,
    /// Gives the function `r[a]` the dictionary `r[b]` as default values of its
    /// keyword-only parameters.
    SetKeywordDefaults = 90,
    /// Gives the function `r[a]` the dictionary `r[b]` as annotations.
    SetAnnotations = 91,
    /// Gives the function `r[a]` the `c` cells from `r[b]` on for its free names.
    SetClosure = 92,
    /// `r[a] =` a new class. `r[b]` is the function with its body, `r[b + 1]` its name,
    /// `r[b + 2]` the tuple of its bases, and `r[b + 3]` a dictionary of keywords if `c = 1`.
    MakeClass = 93,
    /// Reads a local name into `r[a]`, or unsets it when missing. A class
    /// body uses the mapping in `r[0]`. A module uses the caller's locals.
    LoadNamespace = 94,
    /// Stores `r[a]` under `names[value]` in the same local mapping.
    StoreNamespace = 95,
    /// Deletes `names[value]` from the local mapping.
    DeleteNamespace = 96,
    /// Jumps by `value` unless `r[a]` is unset.
    JumpIfSet = 97,
    /// Raises `AssertionError`, with the message `r[a]` if `b = 1`.
    RaiseAssertion = 98,
    /// Raise again for mode `b = 0`, raise `r[a]` for 1, or raise it from `r[a + 1]` for 2.
    Raise = 99,
    /// Push an empty handled slot on a normal path into cleanup.
    PushNoExc = 100,
    /// Pop and propagate the top exception without another traceback entry. An empty slot is invalid.
    Reraise = 101,
    /// Discard the top handled slot of this frame.
    PopExc = 102,
    /// `r[a] =` whether exception `r[b]` matches the type or tuple in `r[c]`.
    CheckExc = 103,
    /// Bind a method of the type of `r[b]` into `r[a]`. Modes 0..=3 in `c` select
    /// `__enter__`, `__exit__`, `__aenter__` and `__aexit__`, respectively.
    BindSpecial = 104,
    /// Store the type, exception `r[b]` and traceback in three registers starting at `a`.
    ExcInfo = 105,
    /// Yield `r[a]` and receive the next sent value in `r[b]`.
    Yield = 106,
    /// Prepare the iterator of `r[b]` in `r[a]`. Mode `c` selects `yield from` (0),
    /// `await` (1) or the implicit await of `__aenter__` (2) or `__aexit__` (3).
    Delegate = 107,
    /// Send `r[c]` to delegate `r[b]`. Store the yield or return in `r[a]`. On completion
    /// take the following jump. On yield skip it, run `Yield a c`, then jump back here.
    Send = 108,
    /// `r[a] = len(r[b])` using the length protocol regardless of the global `len`.
    GetLen = 109,
    /// `r[a] =` whether `r[b]` qualifies for a sequence pattern.
    MatchSequence = 110,
    /// `r[a] =` whether `r[b]` qualifies for a mapping pattern.
    MatchMapping = 111,
    /// Store the tuple of values for keys `r[c]` in subject `r[b]` in `r[a]`, or `None` on a miss.
    MatchKeys = 112,
    /// Read subject, class and keyword names from three registers starting at `b`.
    /// Match `c` positional attributes and the named ones. Write a tuple or `None` to `r[a]`.
    MatchClass = 113,
    /// `r[a] =` the registered module named by `names[value]`.
    Import = 114,
    /// Import the name in `r[c]` from module `r[b]` into `r[a]`.
    ImportFrom = 115,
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
