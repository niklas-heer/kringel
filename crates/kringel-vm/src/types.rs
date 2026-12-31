//! Python types, and how an operator finds the code that handles its operands.

pub mod shape;

use crate::error::{ErrorKind, Raised};
use crate::heap::{Heap, Str, TypeId};
use crate::int::{int_slot, is_nonzero_int};
use crate::value::Value;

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

impl BinaryOp {
    /// The operator as `CPython` writes it in error messages.
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::FloorDiv => "//",
            Self::Mod => "%",
            Self::Pow => "** or pow()",
            Self::Eq => "==",
            Self::Ne => "!=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
        }
    }

    const fn is_comparison(self) -> bool {
        matches!(
            self,
            Self::Eq | Self::Ne | Self::Lt | Self::Le | Self::Gt | Self::Ge
        )
    }
}

/// Evaluates an operator for one type.
///
/// The operands are always in source order: the left one, then the right one.
/// `None` means that the type does not support these operands, like
/// `NotImplemented` in Python.
pub type BinarySlot = fn(&mut Heap, BinaryOp, Value, Value) -> Result<Option<Value>, Raised>;

/// What the engine knows about a Python type.
pub struct TypeInfo {
    pub name: String,
    /// Called if the left operand has this type.
    pub binary: Option<BinarySlot>,
    /// Called if the right operand has this type and the left one gave no answer.
    pub reflected: Option<BinarySlot>,
}

static UNKNOWN_TYPE: TypeInfo = TypeInfo {
    name: String::new(),
    binary: None,
    reflected: None,
};

/// The types of one engine. A [`TypeId`] is an index into this table.
pub struct TypeTable(Vec<TypeInfo>);

impl TypeTable {
    /// Creates a table with the built-in types.
    pub fn new() -> Self {
        let built_in = |(id, &name): (u32, &&str)| {
            let (binary, reflected): (Option<BinarySlot>, Option<BinarySlot>) = match TypeId(id) {
                // `bool` is a subclass of `int` and inherits its operators. The left
                // operand's slot already handles every pair of the two.
                TypeId::BOOL | TypeId::INT => (Some(int_slot), None),
                TypeId::STR => (Some(str_slot), Some(str_slot)),
                _ => (None, None),
            };
            TypeInfo {
                name: name.to_owned(),
                binary,
                reflected,
            }
        };
        Self((0..).zip(TypeId::BUILT_IN_NAMES).map(built_in).collect())
    }

    #[cfg_attr(not(test), expect(dead_code, reason = "classes will use this"))]
    pub fn register(&mut self, info: TypeInfo) -> TypeId {
        // Memory runs out long before the ids do.
        let id = u32::try_from(self.0.len()).unwrap_or(u32::MAX);
        self.0.push(info);
        TypeId(id)
    }

    /// Returns a type without a name or operators if `id` is not from this table.
    pub fn get(&self, id: TypeId) -> &TypeInfo {
        usize::try_from(id.0)
            .ok()
            .and_then(|index| self.0.get(index))
            .unwrap_or(&UNKNOWN_TYPE)
    }

    fn name_of(&self, heap: &Heap, value: Value) -> &str {
        &self.get(heap.type_of(value)).name
    }
}

/// Evaluates `left op right`.
pub fn binary(
    types: &TypeTable,
    heap: &mut Heap,
    op: BinaryOp,
    left: Value,
    right: Value,
) -> Result<Value, Raised> {
    let left_type = heap.type_of(left);
    let right_type = heap.type_of(right);
    if let Some(slot) = types.get(left_type).binary
        && let Some(result) = slot(heap, op, left, right)?
    {
        return Ok(result);
    }
    // CPython skips the second try for `a + b` if both have the same type, but
    // not for comparisons: `a < b` can still call `__gt__`.
    if (left_type != right_type || op.is_comparison())
        && let Some(slot) = types.get(right_type).reflected
        && let Some(result) = slot(heap, op, left, right)?
    {
        return Ok(result);
    }
    match op {
        BinaryOp::Eq => Ok(Value::bool(left == right)),
        BinaryOp::Ne => Ok(Value::bool(left != right)),
        _ => Err(unsupported_operands(types, heap, op, left, right)),
    }
}

fn unsupported_operands(
    types: &TypeTable,
    heap: &Heap,
    op: BinaryOp,
    left: Value,
    right: Value,
) -> Raised {
    let left_name = types.name_of(heap, left);
    let right_name = types.name_of(heap, right);
    let left_is_str = heap.type_of(left) == TypeId::STR;
    let right_is_str = heap.type_of(right) == TypeId::STR;
    let symbol = op.symbol();
    let message = match op {
        BinaryOp::Add if left_is_str => {
            format!("can only concatenate str (not \"{right_name}\") to str")
        }
        BinaryOp::Mul if left_is_str => {
            format!("can't multiply sequence by non-int of type '{right_name}'")
        }
        BinaryOp::Mul if right_is_str => {
            format!("can't multiply sequence by non-int of type '{left_name}'")
        }
        _ if op.is_comparison() => {
            format!(
                "'{symbol}' not supported between instances of '{left_name}' and '{right_name}'"
            )
        }
        _ => format!("unsupported operand type(s) for {symbol}: '{left_name}' and '{right_name}'"),
    };
    Raised::new(ErrorKind::TypeError, message)
}

/// Compares strings. The other operators that `CPython` has for strings raise
/// `NotImplementedError` for now.
fn str_slot(
    heap: &mut Heap,
    op: BinaryOp,
    left: Value,
    right: Value,
) -> Result<Option<Value>, Raised> {
    let left_type = heap.type_of(left);
    let right_type = heap.type_of(right);
    let both_str = left_type == TypeId::STR && right_type == TypeId::STR;
    let is_int = |id| id == TypeId::INT || id == TypeId::BOOL;
    let exists_in_python = match op {
        BinaryOp::Eq | BinaryOp::Ne => {
            if !both_str {
                return Ok(None);
            }
            let equal = heap.str(left).map(Str::as_str) == heap.str(right).map(Str::as_str);
            return Ok(Some(Value::bool(equal == (op == BinaryOp::Eq))));
        }
        BinaryOp::Add | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => both_str,
        BinaryOp::Mul => {
            left_type == TypeId::STR && is_int(right_type)
                || is_int(left_type) && right_type == TypeId::STR
        }
        BinaryOp::Mod => left_type == TypeId::STR,
        BinaryOp::Sub | BinaryOp::FloorDiv | BinaryOp::Pow => false,
    };
    if exists_in_python {
        return Err(Raised::new(
            ErrorKind::NotImplementedError,
            "str operators are not supported yet",
        ));
    }
    Ok(None)
}

/// Whether Python treats `value` as true in a condition.
pub fn is_true(heap: &Heap, value: Value) -> bool {
    match heap.type_of(value) {
        TypeId::NONE => false,
        TypeId::BOOL | TypeId::INT => is_nonzero_int(heap, value),
        TypeId::STR => heap
            .str(value)
            .is_some_and(|text| !text.as_str().is_empty()),
        _ => true,
    }
}

/// Evaluates operators on operands that are written like in Python.
#[cfg(test)]
pub mod testing {
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::sync::Arc;

    use num_bigint::BigInt;

    use super::{BinaryOp, TypeTable, binary};
    use crate::error::Raised;
    use crate::heap::{Heap, Interrupt, TypeId};
    use crate::int::{int_to_string, negate, parse_int};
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
        let symbol = if op == BinaryOp::Pow {
            "**"
        } else {
            op.symbol()
        };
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
            .args(["-I", "-c", SCRIPT])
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

#[cfg(test)]
mod tests {
    use super::shape::ShapeId;
    use super::testing::{ALL_OPS, Sandbox, cpython, expression};
    use super::*;

    #[test]
    fn built_in_types_have_their_fixed_ids() {
        let types = TypeTable::new();
        for (id, name) in [
            (TypeId::UNSET, "unset"),
            (TypeId::NONE, "NoneType"),
            (TypeId::BOOL, "bool"),
            (TypeId::INT, "int"),
            (TypeId::STR, "str"),
            (TypeId::FUNCTION, "function"),
            (TypeId::BUILT_IN_FUNCTION, "builtin_function_or_method"),
            (TypeId::FLOAT, "float"),
            (TypeId::MAPPING_PROXY, "mappingproxy"),
        ] {
            assert_eq!(types.get(id).name, name);
        }
        assert!(types.get(TypeId::UNSET).binary.is_none());
    }

    #[test]
    fn registered_types_continue_after_the_built_in_types() {
        let mut types = TypeTable::new();
        let first = u32::try_from(TypeId::BUILT_IN_COUNT).unwrap();
        for (name, id) in [("First", first), ("Second", first + 1)] {
            let registered = types.register(TypeInfo {
                name: name.to_owned(),
                binary: None,
                reflected: None,
            });
            assert_eq!(registered, TypeId(id));
            assert_eq!(types.get(registered).name, name);
        }
    }

    #[test]
    fn an_id_of_another_table_is_harmless() {
        let types = TypeTable::new();
        for id in [1000, u32::MAX] {
            let info = types.get(TypeId(id));
            assert!(info.binary.is_none() && info.reflected.is_none());
        }
    }

    #[test]
    fn unsupported_operands_raise_type_errors() {
        let mut sandbox = Sandbox::new();
        for (left, op, right, expected) in [
            (
                "None",
                BinaryOp::Add,
                "1",
                "unsupported operand type(s) for +: 'NoneType' and 'int'",
            ),
            (
                "None",
                BinaryOp::Pow,
                "1",
                "unsupported operand type(s) for ** or pow(): 'NoneType' and 'int'",
            ),
            (
                "None",
                BinaryOp::Lt,
                "1",
                "'<' not supported between instances of 'NoneType' and 'int'",
            ),
            (
                "True",
                BinaryOp::Sub,
                "None",
                "unsupported operand type(s) for -: 'bool' and 'NoneType'",
            ),
            (
                "'a'",
                BinaryOp::Add,
                "1",
                "can only concatenate str (not \"int\") to str",
            ),
            (
                "'a'",
                BinaryOp::Mul,
                "'b'",
                "can't multiply sequence by non-int of type 'str'",
            ),
            (
                "None",
                BinaryOp::Mul,
                "'b'",
                "can't multiply sequence by non-int of type 'NoneType'",
            ),
        ] {
            assert_eq!(
                sandbox.binary(left, op, right),
                format!("TypeError: {expected}")
            );
        }
    }

    #[test]
    fn equality_works_for_all_types() {
        let mut sandbox = Sandbox::new();
        for (left, right, equal) in [
            ("None", "None", true),
            ("None", "1", false),
            ("None", "False", false),
            ("'a'", "'a'", true),
            ("'a'", "'b'", false),
            ("'1'", "1", false),
            ("1", "True", true),
            ("0", "True", false),
        ] {
            let (eq, ne) = if equal {
                ("True", "False")
            } else {
                ("False", "True")
            };
            assert_eq!(sandbox.binary(left, BinaryOp::Eq, right), eq);
            assert_eq!(sandbox.binary(left, BinaryOp::Ne, right), ne);
            assert_eq!(sandbox.binary(right, BinaryOp::Eq, left), eq);
        }
    }

    #[test]
    fn str_operators_say_that_they_are_missing() {
        let mut sandbox = Sandbox::new();
        for (left, op, right) in [
            ("'a'", BinaryOp::Add, "'b'"),
            ("'a'", BinaryOp::Mul, "2"),
            ("2", BinaryOp::Mul, "'a'"),
            ("True", BinaryOp::Mul, "'a'"),
            ("'a'", BinaryOp::Mod, "None"),
            ("'a'", BinaryOp::Lt, "'b'"),
            ("'a'", BinaryOp::Ge, "'b'"),
        ] {
            assert_eq!(
                sandbox.binary(left, op, right),
                "NotImplementedError: str operators are not supported yet"
            );
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "Miri cannot start other programs")]
    fn all_type_combinations_match_cpython() {
        const BIG: &str = "1267650600228229401496703205376";
        let operands = ["7", BIG, "True", "None", "'a'", "'b'"];

        let mut sandbox = Sandbox::new();
        let mut expressions = Vec::new();
        let mut results = Vec::new();
        for op in ALL_OPS {
            for left in operands {
                for right in operands {
                    // CPython would compute this power until its memory is full.
                    // `'a' % x` depends on the format, which is not supported yet.
                    if op == BinaryOp::Pow && right == BIG
                        || op == BinaryOp::Mod && left.starts_with('\'')
                    {
                        continue;
                    }
                    expressions.push(expression(left, op, right));
                    results.push(sandbox.binary(left, op, right));
                }
            }
        }
        let expected = cpython(&expressions);
        for ((expression, result), expected) in expressions.iter().zip(results).zip(expected) {
            if result == "NotImplementedError: str operators are not supported yet" {
                assert!(!expected.starts_with("TypeError"), "{expression}");
            } else {
                assert_eq!(result, expected, "{expression}");
            }
        }
    }

    #[test]
    fn truth_of_values() {
        let sandbox = Sandbox::new();
        for (literal, expected) in [
            ("None", false),
            ("False", false),
            ("True", true),
            ("0", false),
            ("-1", true),
            ("1267650600228229401496703205376", true),
            ("''", false),
            ("'a'", true),
        ] {
            let value = sandbox.value(literal);
            assert_eq!(is_true(&sandbox.heap, value), expected, "{literal}");
        }
        // An object of an unknown type is true, even if its Rust value is empty.
        let instance = sandbox
            .heap
            .alloc_str_subclass("", TypeId(1000), ShapeId(1000))
            .unwrap();
        assert!(is_true(&sandbox.heap, instance));
    }

    /// Registers a type with the given slots and creates one instance.
    fn instance(
        sandbox: &mut Sandbox,
        binary: Option<BinarySlot>,
        reflected: Option<BinarySlot>,
    ) -> Value {
        let id = sandbox.types.register(TypeInfo {
            name: "Thing".to_owned(),
            binary,
            reflected,
        });
        let heap = &sandbox.heap;
        heap.alloc_str_subclass("x", id, ShapeId(1000)).unwrap()
    }

    #[allow(clippy::unnecessary_wraps, reason = "slots have this signature")]
    fn no_answer(_: &mut Heap, _: BinaryOp, _: Value, _: Value) -> Result<Option<Value>, Raised> {
        Ok(None)
    }

    #[allow(clippy::unnecessary_wraps, reason = "slots have this signature")]
    fn answer_100(_: &mut Heap, _: BinaryOp, _: Value, _: Value) -> Result<Option<Value>, Raised> {
        Ok(Value::small_int(100))
    }

    #[allow(clippy::unnecessary_wraps, reason = "slots have this signature")]
    fn answer_200(_: &mut Heap, _: BinaryOp, _: Value, _: Value) -> Result<Option<Value>, Raised> {
        Ok(Value::small_int(200))
    }

    fn fails(_: &mut Heap, _: BinaryOp, _: Value, _: Value) -> Result<Option<Value>, Raised> {
        Err(Raised::new(ErrorKind::ValueError, "from the slot"))
    }

    fn evaluate(sandbox: &mut Sandbox, op: BinaryOp, left: Value, right: Value) -> String {
        let result = binary(&sandbox.types, &mut sandbox.heap, op, left, right);
        sandbox.show(result)
    }

    #[test]
    fn the_left_type_uses_binary_and_the_right_type_reflected() {
        let mut sandbox = Sandbox::new();
        let thing = instance(&mut sandbox, Some(answer_100), Some(answer_200));
        for literal in ["1", "True", "None", "'a'"] {
            let other = sandbox.value(literal);
            for op in [BinaryOp::Add, BinaryOp::Lt, BinaryOp::Eq] {
                assert_eq!(evaluate(&mut sandbox, op, thing, other), "100");
                assert_eq!(evaluate(&mut sandbox, op, other, thing), "200");
            }
        }
        // `'a' * thing` asks `thing` before it complains about the type.
        let text = sandbox.value("'a'");
        assert_eq!(evaluate(&mut sandbox, BinaryOp::Mul, text, thing), "200");
    }

    #[test]
    fn slots_get_the_operands_in_source_order() {
        #[allow(clippy::unnecessary_wraps, reason = "slots have this signature")]
        fn left_operand(
            _: &mut Heap,
            _: BinaryOp,
            left: Value,
            _: Value,
        ) -> Result<Option<Value>, Raised> {
            Ok(Some(left))
        }

        let mut sandbox = Sandbox::new();
        let thing = instance(&mut sandbox, Some(left_operand), Some(left_operand));
        let one = sandbox.value("1");
        let types = &sandbox.types;
        let heap = &mut sandbox.heap;
        assert_eq!(binary(types, heap, BinaryOp::Lt, thing, one), Ok(thing));
        assert_eq!(binary(types, heap, BinaryOp::Lt, one, thing), Ok(one));
    }

    #[test]
    fn the_right_type_answers_if_the_left_type_does_not() {
        let mut sandbox = Sandbox::new();
        let left = instance(&mut sandbox, Some(no_answer), None);
        let right = instance(&mut sandbox, None, Some(answer_200));
        assert_eq!(evaluate(&mut sandbox, BinaryOp::Add, left, right), "200");
    }

    #[test]
    fn no_answer_raises_a_type_error_or_compares_identity() {
        let mut sandbox = Sandbox::new();
        let one = sandbox.value("1");
        let slots: [Option<BinarySlot>; 2] = [None, Some(no_answer)];
        for slot in slots {
            let thing = instance(&mut sandbox, slot, slot);
            assert_eq!(
                evaluate(&mut sandbox, BinaryOp::Add, thing, one),
                "TypeError: unsupported operand type(s) for +: 'Thing' and 'int'"
            );
            assert_eq!(
                evaluate(&mut sandbox, BinaryOp::Add, one, thing),
                "TypeError: unsupported operand type(s) for +: 'int' and 'Thing'"
            );
            assert_eq!(
                evaluate(&mut sandbox, BinaryOp::Ge, one, thing),
                "TypeError: '>=' not supported between instances of 'int' and 'Thing'"
            );
            assert_eq!(evaluate(&mut sandbox, BinaryOp::Eq, thing, one), "False");
            assert_eq!(evaluate(&mut sandbox, BinaryOp::Ne, one, thing), "True");
            assert_eq!(evaluate(&mut sandbox, BinaryOp::Eq, thing, thing), "True");
            assert_eq!(evaluate(&mut sandbox, BinaryOp::Ne, thing, thing), "False");
            // Both hold the same Rust string, but only one is a Python string.
            let text = sandbox.value("'x'");
            assert_eq!(evaluate(&mut sandbox, BinaryOp::Eq, text, thing), "False");
        }
    }

    // In CPython 3.12, `a + b` does not call `__radd__` if both have the same
    // type, but `a < b` still calls `__gt__`.
    #[test]
    fn only_comparisons_reflect_within_one_type() {
        let mut sandbox = Sandbox::new();
        let thing = instance(&mut sandbox, Some(no_answer), Some(answer_200));
        for op in ALL_OPS {
            let result = evaluate(&mut sandbox, op, thing, thing);
            if op.is_comparison() {
                assert_eq!(result, "200");
            } else {
                assert!(result.starts_with("TypeError: unsupported"), "{result}");
            }
        }
    }

    #[test]
    fn errors_of_slots_are_passed_on() {
        let mut sandbox = Sandbox::new();
        let left = instance(&mut sandbox, Some(fails), None);
        let right = instance(&mut sandbox, None, Some(fails));
        let one = sandbox.value("1");
        for (left, right) in [(left, one), (one, right)] {
            for op in [BinaryOp::Add, BinaryOp::Eq] {
                assert_eq!(
                    evaluate(&mut sandbox, op, left, right),
                    "ValueError: from the slot"
                );
            }
        }
    }
}
