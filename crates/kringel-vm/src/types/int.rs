//! `int`. The arithmetic itself is in `crate::int`.

use num_bigint::{BigInt, Sign};

use crate::error::Raised;
use crate::heap::{Heap, TypeId};
use crate::int::{int_slot, int_to_string, is_nonzero_int, negate};
use crate::native::{NativeSpec, Parameters};
use crate::protocol::avoid_minus_one;
use crate::types::str::{TextBuilder, format_without_spec};
use crate::types::{Comparison, Operator, TypeSpec, UnaryOperator, methods};
use crate::value::{MaybeBool, MaybeValue, Value};
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        &methods::REPR,
        &methods::FORMAT,
        &methods::BOOL,
        &methods::INT,
        &methods::FLOAT,
        &methods::INDEX,
        &methods::HASH,
        &methods::EQ,
        &methods::NE,
        &methods::LT,
        &methods::LE,
        &methods::GT,
        &methods::GE,
        &methods::ADD,
        &methods::RADD,
        &methods::SUB,
        &methods::RSUB,
        &methods::MUL,
        &methods::RMUL,
        &methods::TRUE_DIV,
        &methods::RTRUE_DIV,
        &methods::FLOOR_DIV,
        &methods::RFLOOR_DIV,
        &methods::MOD,
        &methods::RMOD,
        &methods::POW,
        &methods::RPOW,
        &methods::LSHIFT,
        &methods::RLSHIFT,
        &methods::RSHIFT,
        &methods::RRSHIFT,
        &methods::AND,
        &methods::RAND,
        &methods::OR,
        &methods::ROR,
        &methods::XOR,
        &methods::RXOR,
        &methods::NEG,
        &methods::POS,
        &methods::INVERT,
    ],
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "x", "base"])
            .optional(2)
            .positional_only(2),
        |vm, args| {
            let class = args.class(vm, TypeId::INT)?;
            if args.get(vm, 1).is_some() || args.get(vm, 2).is_some() {
                return Err(Raised::not_supported("converting a value to 'int'"));
            }
            Ok(if class == TypeId::INT {
                Value::from_i32(0)
            } else {
                vm.alloc_as(BigInt::ZERO, class)
            })
        },
    )),
    can_be_base: true,
    missing: "__abs__ __ceil__ __divmod__ __floor__ __getnewargs__ __rdivmod__ __round__ \
              __trunc__ as_integer_ratio bit_count bit_length conjugate denominator from_bytes \
              imag is_integer numerator real to_bytes",
    ..TypeSpec::built_in(TypeId::INT)
};

/// Any integer, also a `bool` or an instance of a subclass.
#[derive(Debug, Clone, Copy)]
pub enum IntRef<'heap> {
    /// Every number that fits is here.
    Small(i64),
    Big(&'heap BigInt),
}

impl<'heap> IntRef<'heap> {
    #[inline]
    pub fn read(heap: &'heap Heap, value: Value) -> Option<Self> {
        if let Some(number) = value.as_small_int() {
            return Some(Self::Small(number));
        }
        match value {
            Value::FALSE => return Some(Self::Small(0)),
            Value::TRUE => return Some(Self::Small(1)),
            _ => {}
        }
        let number = heap.get::<BigInt>(value)?;
        Some(i64::try_from(number).map_or(Self::Big(number), Self::Small))
    }

    pub fn is_negative(self) -> bool {
        match self {
            Self::Small(number) => number < 0,
            Self::Big(number) => number.sign() == Sign::Minus,
        }
    }
}

pub fn is_nonzero(vm: &Vm, value: Value) -> bool {
    is_nonzero_int(&vm.heap, value)
}

pub fn repr(vm: &Vm, value: Value) -> Result<Value, Raised> {
    vm.heap.alloc_str_ascii(&int_to_string(&vm.heap, value)?)
}

pub fn write_repr(vm: &Vm, text: &mut TextBuilder, value: Value) -> Result<(), Raised> {
    text.push(vm, &int_to_string(&vm.heap, value)?)
}

pub fn format(vm: &mut Vm, value: Value, spec: Value) -> Result<Value, Raised> {
    let text = format_without_spec(vm, value, spec)?;
    text.ok_or_else(|| Raised::not_supported("formatting an 'int'"))
}

/// The number modulo 2^61 - 1, like in `CPython`. Equal numbers of all types must have
/// the same hash.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "a remainder does not overflow, and the modulus is not 0"
)]
pub fn hash(vm: &Vm, value: Value) -> i64 {
    const MODULUS: i64 = (1 << 61) - 1;
    let hash = match vm.as_int(value) {
        Some(IntRef::Small(number)) => number % MODULUS,
        Some(IntRef::Big(number)) => i64::try_from(number % MODULUS).unwrap_or_default(),
        None => 0,
    };
    avoid_minus_one(hash)
}

pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<MaybeBool, Raised> {
    let op = match op {
        Comparison::Eq => BinaryOp::Eq,
        Comparison::Ne => BinaryOp::Ne,
        Comparison::Lt => BinaryOp::Lt,
        Comparison::Le => BinaryOp::Le,
        Comparison::Gt => BinaryOp::Gt,
        Comparison::Ge => BinaryOp::Ge,
    };
    let answer = int_slot(&mut vm.heap, op, left, right)?;
    Ok(MaybeBool::from_bool_value(answer))
}

/// `left op right` for two integers.
pub fn binary_operator(
    vm: &mut Vm,
    op: Operator,
    left: Value,
    right: Value,
) -> Result<MaybeValue, Raised> {
    let op = match op {
        Operator::Add => BinaryOp::Add,
        Operator::Sub => BinaryOp::Sub,
        Operator::Mul => BinaryOp::Mul,
        Operator::FloorDiv => BinaryOp::FloorDiv,
        Operator::Mod => BinaryOp::Mod,
        Operator::Pow => BinaryOp::Pow,
        Operator::MatMul => return Ok(MaybeValue::NONE),
        Operator::TrueDiv
        | Operator::LShift
        | Operator::RShift
        | Operator::And
        | Operator::Or
        | Operator::Xor => {
            if vm.as_int(left).is_none() || vm.as_int(right).is_none() {
                return Ok(MaybeValue::NONE);
            }
            let symbol = op.symbol();
            return Err(Raised::not_supported(&format!("the operator '{symbol}'")));
        }
    };
    int_slot(&mut vm.heap, op, left, right)
}

pub fn unary(vm: &mut Vm, op: UnaryOperator, value: Value) -> Result<MaybeValue, Raised> {
    match op {
        UnaryOperator::Neg => negate(&vm.types, &vm.heap, value).map(MaybeValue::some),
        UnaryOperator::Pos => Ok(MaybeValue::from_option(vm.exact_int(value))),
        UnaryOperator::Invert => Err(Raised::not_supported("the operator '~'")),
    }
}

/// The operators of [`int_slot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    FloorDiv,
    Mod,
    Pow,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// Evaluates `left op right` for two integers. The tests of `crate::int` use it.
#[cfg(test)]
pub fn binary(
    _types: &super::TypeTable,
    heap: &mut Heap,
    op: BinaryOp,
    left: Value,
    right: Value,
) -> Result<Value, Raised> {
    int_slot(heap, op, left, right).map(|answer| answer.into_option().unwrap())
}

#[cfg(test)]
impl BinaryOp {
    /// The operator as a program writes it.
    const fn symbol(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::FloorDiv => "//",
            Self::Mod => "%",
            Self::Pow => "**",
            Self::Eq => "==",
            Self::Ne => "!=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
        }
    }
}

/// Evaluates operators on operands that are written like in Python.
#[cfg(test)]
pub mod testing {
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::sync::Arc;

    use num_bigint::BigInt;

    use super::{BinaryOp, binary};
    use crate::error::Raised;
    use crate::heap::{Heap, Interrupt, TypeId};
    use crate::int::{int_to_string, negate, parse_int};
    use crate::types::TypeTable;
    use crate::value::Value;

    pub const ALL_OPS: [BinaryOp; 12] = [
        BinaryOp::Add,
        BinaryOp::Sub,
        BinaryOp::Mul,
        BinaryOp::FloorDiv,
        BinaryOp::Mod,
        BinaryOp::Pow,
        BinaryOp::Eq,
        BinaryOp::Ne,
        BinaryOp::Lt,
        BinaryOp::Le,
        BinaryOp::Gt,
        BinaryOp::Ge,
    ];

    pub struct Sandbox {
        pub types: TypeTable,
        pub heap: Heap,
    }

    impl Sandbox {
        pub fn new() -> Self {
            Self {
                types: TypeTable::new(),
                heap: Heap::new(Arc::new(Interrupt::new())),
            }
        }

        /// Creates the value of a literal, such as `None`, `-5` or `'a'`.
        pub fn value(&self, literal: &str) -> Value {
            if let Some(text) = literal.strip_prefix('\'') {
                let text = text.strip_suffix('\'').unwrap();
                return self.heap.alloc_str(text).unwrap();
            }
            match literal {
                "None" => Value::NONE,
                "False" => Value::FALSE,
                "True" => Value::TRUE,
                digits => {
                    let number: BigInt = digits.parse().unwrap();
                    parse_int(&self.heap, &number.to_str_radix(16))
                }
            }
        }

        /// Shows a result like the script in [`cpython`] does.
        pub fn show(&self, result: Result<Value, Raised>) -> String {
            let result = result.and_then(|value| match self.heap.type_of(value) {
                TypeId::NONE => Ok("None".to_owned()),
                TypeId::BOOL if value == Value::TRUE => Ok("True".to_owned()),
                TypeId::BOOL => Ok("False".to_owned()),
                _ => {
                    if let Some(number) = self.heap.get::<BigInt>(value) {
                        let small = i64::try_from(number).ok().and_then(Value::small_int);
                        assert_eq!(small, None, "{number} does not belong on the heap");
                    }
                    int_to_string(&self.heap, value)
                }
            });
            result.unwrap_or_else(|error| format!("{}: {}", error.kind.class_name(), error.message))
        }

        pub fn binary(&mut self, left: &str, op: BinaryOp, right: &str) -> String {
            let left = self.value(left);
            let right = self.value(right);
            let result = binary(&self.types, &mut self.heap, op, left, right);
            self.show(result)
        }

        pub fn negate(&self, operand: &str) -> String {
            let operand = self.value(operand);
            let result = negate(&self.types, &self.heap, operand);
            self.show(result)
        }
    }

    pub fn expression(left: &str, op: BinaryOp, right: &str) -> String {
        let symbol = op.symbol();
        format!("({left}) {symbol} ({right})")
    }

    /// Evaluates all expressions in one process.
    pub fn cpython(expressions: &[String]) -> Vec<String> {
        // Reading everything first keeps both processes from waiting for each other.
        const SCRIPT: &str = "
import sys
for line in sys.stdin.read().splitlines():
    try:
        print(eval(line))
    except Exception as error:
        print(f'{type(error).__name__}: {error}')
";
        let mut python = Command::new("python3.12")
            .args(["-I", "-W", "ignore", "-c", SCRIPT])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("this test needs python3.12");
        let mut input = python.stdin.take().unwrap();
        input.write_all(expressions.join("\n").as_bytes()).unwrap();
        drop(input);
        let output = python.wait_with_output().unwrap();
        assert!(output.status.success());
        let results: Vec<String> = String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        assert_eq!(results.len(), expressions.len());
        results
    }
}
