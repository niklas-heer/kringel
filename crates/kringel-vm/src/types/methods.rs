//! The special methods that built-in types share.
//!
//! A type lists those that it has, such as `methods: &[&methods::LEN, &methods::ITER]`. Each
//! one finds the function of the type like `protocol.rs` does. So a subclass, a call such
//! as `list.__len__(x)` and `len(x)` all run the same code.

use crate::error::{ErrorKind, Raised};
use crate::heap::TypeId;
use crate::native::{Args, NativeSpec, Parameters};
use crate::protocol::is_sequence;
use crate::types::{Comparison, Operator, Special, UnaryOperator};
use crate::value::{Truth, Value};
use crate::vm::Vm;

const fn special(
    method: Special,
    parameters: Parameters,
    code: crate::native::NativeCode,
) -> NativeSpec {
    NativeSpec::new(method.name(), parameters, code)
}

/// Returns the object and the built-in type whose functions know it.
#[inline(never)]
fn receiver(vm: &Vm, args: Args) -> (TypeId, Value) {
    let object = args.receiver(vm);
    (vm.layout_of(object), object)
}

/// A type has listed a method that `protocol.rs` does not know for it.
#[cold]
#[inline(never)]
fn missing() -> Raised {
    Raised::not_supported("this special method")
}

#[cold]
#[inline(never)]
pub fn bad_format_spec(vm: &Vm, spec: Value) -> Raised {
    let name = vm.name_of_argument(spec);
    Raised::type_error(format!("__format__() argument must be str, not {name}"))
}

#[inline(never)]
fn compare_method(vm: &mut Vm, args: Args, op: Comparison) -> Result<Value, Raised> {
    let (id, left) = receiver(vm, args);
    let right = args.required(vm, 1);
    let answer = vm.built_in_compare(id, op, left, right)?;
    Ok(answer.unwrap_or(Value::NOT_IMPLEMENTED))
}

#[inline(never)]
fn binary_method(vm: &mut Vm, args: Args, op: Operator, reflected: bool) -> Result<Value, Raised> {
    let (id, object) = receiver(vm, args);
    let other = args.required(vm, 1);
    let (left, right) = if reflected {
        (other, object)
    } else {
        (object, other)
    };
    let answer = vm.built_in_binary(id, op, left, right)?;
    answer
        .into_option()
        .map_or_else(|| not_handled(vm, id, op, object, other), Ok)
}

#[inline(never)]
fn in_place_method(vm: &mut Vm, args: Args, op: Operator) -> Result<Value, Raised> {
    let (id, left) = receiver(vm, args);
    let right = args.required(vm, 1);
    let answer = vm.built_in_in_place(id, op, left, right)?;
    answer
        .into_option()
        .map_or_else(|| not_handled(vm, id, op, left, right), Ok)
}

/// The result of an operator that a type cannot do. In `CPython`, `+` and `*` of a sequence
/// raise an error here, and the others leave it to the other operand.
#[cold]
fn not_handled(
    vm: &Vm,
    id: TypeId,
    op: Operator,
    object: Value,
    other: Value,
) -> Result<Value, Raised> {
    match op {
        Operator::Add if is_sequence(id) => Err(vm.no_concatenation(object, other)),
        Operator::Mul if is_sequence(id) => {
            let name = vm.type_name(other);
            Err(Raised::type_error(format!(
                "'{name}' object cannot be interpreted as an integer"
            )))
        }
        _ => Ok(Value::NOT_IMPLEMENTED),
    }
}

#[inline(never)]
fn unary_method(vm: &mut Vm, args: Args, op: UnaryOperator) -> Result<Value, Raised> {
    let (id, object) = receiver(vm, args);
    vm.built_in_unary(id, op, object)?.ok_or_else(missing)
}

const ONE: Parameters = Parameters::positional(&["self", "other"]);

pub static LEN: NativeSpec = special(Special::Len, Parameters::SELF, |vm, args| {
    let (id, object) = receiver(vm, args);
    let length = vm.built_in_len(id, object)?.ok_or_else(missing)?;
    vm.try_int(length)
});

pub static BOOL: NativeSpec = special(Special::Bool, Parameters::SELF, |vm, args| {
    let (id, object) = receiver(vm, args);
    vm.built_in_truth(id, object).map(Truth::into_value)
});

/// For numbers. `Vm::to_int` asks this method for a subclass, so this does not ask back.
pub static INT: NativeSpec = special(Special::Int, Parameters::SELF, |vm, args| {
    let value = args.receiver(vm);
    if let Some(number) = vm.try_exact_int(value)? {
        return Ok(number);
    }
    let number = vm.as_float(value).ok_or_else(missing)?;
    vm.float_to_int(number)
});

/// Like [`INT`], for `Vm::to_float`.
pub static FLOAT: NativeSpec = special(Special::Float, Parameters::SELF, |vm, args| {
    let value = args.receiver(vm);
    if let Some(number) = vm.as_float(value) {
        return Ok(Value::float(number));
    }
    vm.int_to_float(value).map(Value::float)
});

pub static INDEX: NativeSpec = special(Special::Index, Parameters::SELF, |vm, args| {
    vm.try_exact_int(args.receiver(vm))?.ok_or_else(missing)
});

pub static ITER: NativeSpec = special(Special::Iter, Parameters::SELF, |vm, args| {
    let (id, object) = receiver(vm, args);
    vm.built_in_iter(id, object)?.ok_or_else(missing)
});

pub static NEXT: NativeSpec = special(Special::Next, Parameters::SELF, |vm, args| {
    let (id, object) = receiver(vm, args);
    let item = vm.built_in_next(id, object)?;
    item.ok_or_else(|| Raised::new(ErrorKind::StopIteration, ""))
});

pub static CONTAINS: NativeSpec = special(Special::Contains, ONE, |vm, args| {
    let (id, object) = receiver(vm, args);
    let item = args.required(vm, 1);
    let result = vm.built_in_contains(id, object, item)?;
    result.into_maybe_value().ok_or_else(missing)
});

pub static HASH: NativeSpec = special(Special::Hash, Parameters::SELF, |vm, args| {
    let (id, object) = receiver(vm, args);
    let hash = vm.built_in_hash(id, object)?;
    vm.try_int(hash)
});

pub static REPR: NativeSpec = special(Special::Repr, Parameters::SELF, |vm, args| {
    let (id, object) = receiver(vm, args);
    vm.built_in_repr(id, object)
});

pub static FORMAT: NativeSpec = special(
    Special::Format,
    Parameters::positional(&["self", "format_spec"]),
    |vm, args| {
        let (id, object) = receiver(vm, args);
        let spec = args.required(vm, 1);
        if vm.heap.str(spec).is_none() {
            return Err(bad_format_spec(vm, spec));
        }
        vm.built_in_format(id, object, spec)
    },
);

pub static GET_ITEM: NativeSpec = special(
    Special::GetItem,
    Parameters::positional(&["self", "key"]),
    |vm, args| {
        let (id, object) = receiver(vm, args);
        let key = args.required(vm, 1);
        vm.built_in_get_item(id, object, key)?.ok_or_else(missing)
    },
);

pub static SET_ITEM: NativeSpec = special(
    Special::SetItem,
    Parameters::positional(&["self", "key", "value"]),
    |vm, args| {
        let (id, object) = receiver(vm, args);
        let (key, value) = (args.required(vm, 1), args.required(vm, 2));
        if !vm.built_in_set_item(id, object, key, value)?.as_bool() {
            return Err(missing());
        }
        Ok(Value::NONE)
    },
);

pub static DEL_ITEM: NativeSpec = special(
    Special::DelItem,
    Parameters::positional(&["self", "key"]),
    |vm, args| {
        let (id, object) = receiver(vm, args);
        let key = args.required(vm, 1);
        if !vm.built_in_delete_item(id, object, key)?.as_bool() {
            return Err(missing());
        }
        Ok(Value::NONE)
    },
);

macro_rules! comparisons {
    ($($name:ident = $op:ident,)+) => {
        $(
            pub static $name: NativeSpec = special(Special::$op, ONE, |vm, args| {
                compare_method(vm, args, Comparison::$op)
            });
        )+
    };
}

comparisons! {
    EQ = Eq,
    NE = Ne,
    LT = Lt,
    LE = Le,
    GT = Gt,
    GE = Ge,
}

/// For each operator: the method of the left operand and that of the right one.
macro_rules! operators {
    ($($name:ident $reflected:ident = $op:ident $right:ident,)+) => {
        $(
            pub static $name: NativeSpec = special(Special::$op, ONE, |vm, args| {
                binary_method(vm, args, Operator::$op, false)
            });

            pub static $reflected: NativeSpec = special(Special::$right, ONE, |vm, args| {
                binary_method(vm, args, Operator::$op, true)
            });
        )+
    };
}

operators! {
    ADD RADD = Add RAdd,
    SUB RSUB = Sub RSub,
    MUL RMUL = Mul RMul,
    TRUE_DIV RTRUE_DIV = TrueDiv RTrueDiv,
    FLOOR_DIV RFLOOR_DIV = FloorDiv RFloorDiv,
    MOD RMOD = Mod RMod,
    POW RPOW = Pow RPow,
    LSHIFT RLSHIFT = LShift RLShift,
    RSHIFT RRSHIFT = RShift RRShift,
    AND RAND = And RAnd,
    OR ROR = Or ROr,
    XOR RXOR = Xor RXor,
}

macro_rules! in_place_operators {
    ($($name:ident = $method:ident $op:ident,)+) => {
        $(
            pub static $name: NativeSpec = special(Special::$method, ONE, |vm, args| {
                in_place_method(vm, args, Operator::$op)
            });
        )+
    };
}

in_place_operators! {
    IADD = IAdd Add,
    ISUB = ISub Sub,
    IMUL = IMul Mul,
    IAND = IAnd And,
    IOR = IOr Or,
    IXOR = IXor Xor,
}

macro_rules! unary_operators {
    ($($name:ident = $op:ident,)+) => {
        $(
            pub static $name: NativeSpec = special(Special::$op, Parameters::SELF, |vm, args| {
                unary_method(vm, args, UnaryOperator::$op)
            });
        )+
    };
}

unary_operators! {
    NEG = Neg,
    POS = Pos,
    INVERT = Invert,
}
