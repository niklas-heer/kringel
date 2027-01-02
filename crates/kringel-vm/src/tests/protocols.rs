//! Operations on all values, such as `len` and `==`. The messages come from `CPython` 3.12.

use num_bigint::BigInt;

use super::*;
use crate::error::ErrorKind;
use crate::types::{Comparison, Operator, Special, UnaryOperator, methods};

/// Returns the entry of the class that is stored as `result`.
fn give_result(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let name = vm.intern("result").unwrap();
    let class = vm.type_of(args.rest(vm, 0).unwrap());
    Ok(vm.types.lookup(class, name).unwrap())
}

/// Creates an object with one special method that returns `result`.
fn returns(vm: &mut Vm, name: &str, result: Value) -> Value {
    let give = method(vm, native!("give", ANY, give_result));
    object(vm, &[(name, give), ("result", result)])
}

fn type_error(message: &str) -> String {
    format!("TypeError: {message}")
}

fn as_value<T>(vm: &Vm, result: Result<T, Raised>) -> Result<Value, Raised>
where
    T: TryInto<i64>,
{
    result.map(|number| vm.int(number.try_into().unwrap_or_default()))
}

#[test]
fn truth() {
    let (mut vm, _) = new_vm(true);
    let empty = (text(&vm, ""), list(&vm, vec![]));
    let full = (text(&vm, "a"), list(&vm, vec![int(0)]));
    let plain = object(&mut vm, &[]);
    let class = vm.type_value(TypeId::INT);
    for (value, expected) in [
        (Value::NONE, false),
        (Value::FALSE, false),
        (Value::TRUE, true),
        (int(0), false),
        (int(-1), true),
        (vm.int(1_i64 << 60), true),
        (Value::float(0.0), false),
        (Value::float(-0.0), false),
        (Value::float(f64::NAN), true),
        (empty.0, false),
        (empty.1, false),
        (full.0, true),
        (full.1, true),
        (Value::ELLIPSIS, true),
        (class, true),
        (plain, true),
    ] {
        assert_eq!(vm.truth(value), Ok(expected), "{value:?}");
    }
    for (name, result, expected) in [
        ("__bool__", Value::FALSE, "False"),
        ("__bool__", Value::TRUE, "True"),
        (
            "__bool__",
            int(1),
            "TypeError: __bool__ should return bool, returned int",
        ),
        ("__len__", int(0), "False"),
        ("__len__", int(2), "True"),
        (
            "__len__",
            int(-1),
            "ValueError: __len__() should return >= 0",
        ),
    ] {
        let object = returns(&mut vm, name, result);
        let truth = vm.truth(object).map(Value::bool);
        assert_eq!(show(&mut vm, truth), expected);
    }
    let disabled = object(&mut vm, &[("__bool__", Value::NONE)]);
    let truth = vm.truth(disabled).map(Value::bool);
    assert_eq!(
        show(&mut vm, truth),
        type_error("'NoneType' object is not callable")
    );
    assert!(vm.truth(Value::UNSET).is_err());
}

#[test]
fn length() {
    let (mut vm, _) = new_vm(true);
    let a = text(&vm, "äö");
    assert_eq!(vm.len(a), Ok(2));
    let result = vm.len(int(5));
    let result = as_value(&vm, result);
    assert_eq!(
        show(&mut vm, result),
        type_error("object of type 'int' has no len()")
    );
    let index = returns(&mut vm, "__index__", int(3));
    let huge = vm.int(u64::MAX);
    let huge_index = returns(&mut vm, "__index__", huge);
    for (result, expected) in [
        (int(4), "4".to_owned()),
        (Value::TRUE, "1".to_owned()),
        (index, "3".to_owned()),
        (
            int(-1),
            "ValueError: __len__() should return >= 0".to_owned(),
        ),
        (
            a,
            type_error("'str' object cannot be interpreted as an integer"),
        ),
        (
            huge,
            "OverflowError: cannot fit 'int' into an index-sized integer".to_owned(),
        ),
        (
            huge_index,
            "OverflowError: cannot fit 'int' into an index-sized integer".to_owned(),
        ),
    ] {
        let object = returns(&mut vm, "__len__", result);
        let length = vm.len(object);
        let length = as_value(&vm, length);
        assert_eq!(show(&mut vm, length), expected);
    }
}

#[test]
fn iteration() {
    let (mut vm, _) = new_vm(true);
    let items = list(&vm, vec![int(1), int(2)]);
    let iterator = vm.iter(items).unwrap();
    assert_eq!(vm.iter(iterator), Ok(iterator));
    assert_eq!(vm.next(iterator), Ok(Some(int(1))));
    assert_eq!(vm.next(iterator), Ok(Some(int(2))));
    assert_eq!(vm.next(iterator), Ok(None));
    // An iterator that has ended stays so.
    vm.heap.get_mut::<List>(items).unwrap().items.push(int(3));
    assert_eq!(vm.next(iterator), Ok(None));

    let returns_int = returns(&mut vm, "__iter__", int(1));
    let disabled = object(
        &mut vm,
        &[("__iter__", Value::NONE), ("__getitem__", Value::NONE)],
    );
    let class = vm.type_value(TypeId::INT);
    for (value, expected) in [
        (int(5), "'int' object is not iterable"),
        (class, "'type' object is not iterable"),
        (disabled, "'C' object is not iterable"),
        (returns_int, "iter() returned non-iterator of type 'int'"),
    ] {
        let result = vm.iter(value);
        assert_eq!(show(&mut vm, result), type_error(expected));
    }
    let result = vm.next(items).map(Option::unwrap);
    assert_eq!(
        show(&mut vm, result),
        type_error("'list' object is not an iterator")
    );
}

/// Without `__iter__`, iteration calls `__getitem__` until `IndexError`.
#[test]
fn iteration_by_position() {
    let (mut vm, _) = new_vm(true);
    let get_item = native!("__getitem__", ANY, |vm, args| {
        let index = argument(vm, args);
        if index == int(3) {
            return Err(Raised::new(ErrorKind::IndexError, "the end"));
        }
        vm.binary(Operator::Mul, index, int(10))
    });
    let get_item = method(&vm, get_item);
    let sequence = object(&mut vm, &[("__getitem__", get_item)]);
    let iterator = vm.iter(sequence).unwrap();
    for expected in [Some(int(0)), Some(int(10)), Some(int(20)), None, None] {
        assert_eq!(vm.next(iterator), Ok(expected));
    }
    assert_eq!(vm.contains(sequence, int(20)), Ok(true));
    assert_eq!(vm.contains(sequence, int(30)), Ok(false));

    let fail = native!("__getitem__", ANY, |_, _| Err(Raised::value_error(
        "no item"
    )));
    let fail = method(&vm, fail);
    let broken = object(&mut vm, &[("__getitem__", fail)]);
    let result = vm.fold(broken, int(0), count);
    assert_eq!(show(&mut vm, result), "ValueError: no item");
}

#[test]
fn an_iterator_class_ends_with_stop_iteration() {
    let (mut vm, _) = new_vm(true);
    let itself = native!("__iter__", ANY, |vm, args| Ok(args.rest(vm, 0).unwrap()));
    let next = native!("__next__", ANY, |vm, args| {
        let itself = args.rest(vm, 0).unwrap();
        let left = vm.intern("left").unwrap();
        let number = vm.get_attr(itself, left)?;
        if number == int(0) {
            return Err(Raised::new(ErrorKind::StopIteration, ""));
        }
        let less = vm.binary(Operator::Sub, number, int(1))?;
        vm.set_attr(itself, left, less)?;
        Ok(number)
    });
    let (itself, next) = (method(&vm, itself), method(&vm, next));
    let countdown = object(&mut vm, &[("__iter__", itself), ("__next__", next)]);
    let left = vm.intern("left").unwrap();
    vm.set_attr(countdown, left, int(5)).unwrap();
    assert_eq!(vm.contains(countdown, int(4)), Ok(true));
    assert_eq!(vm.fold(countdown, int(0), count), Ok(int(3)));
    assert_eq!(vm.next(countdown), Ok(None));
}

#[test]
fn containment() {
    let (mut vm, _) = new_vm(true);
    let disabled = object(&mut vm, &[("__contains__", Value::NONE)]);
    let plain = object(&mut vm, &[]);
    for (container, expected) in [
        (int(5), "argument of type 'int' is not iterable"),
        (plain, "argument of type 'C' is not iterable"),
        (disabled, "'C' object is not a container"),
    ] {
        let result = vm.contains(container, int(1)).map(Value::bool);
        assert_eq!(show(&mut vm, result), type_error(expected));
    }
    // Any result counts as a truth value.
    for (result, expected) in [(int(0), false), (int(7), true)] {
        let container = returns(&mut vm, "__contains__", result);
        assert_eq!(vm.contains(container, int(1)), Ok(expected));
    }
}

#[test]
fn hashes() {
    let (mut vm, _) = new_vm(true);
    let big = |vm: &Vm, power: u32| vm.int(BigInt::from(2).pow(power).clone_small());
    for (value, expected) in [
        (int(5), 5),
        (int(-1), -2),
        (Value::TRUE, 1),
        (vm.int((1_i64 << 61) - 1), 0),
        (vm.int(1_i64 << 61), 1),
        (vm.int(-(1_i64 << 61)), -2),
        (vm.int(-(1_i64 << 62)), -2),
        (big(&vm, 63), 4),
    ] {
        assert_eq!(vm.hash(value), Ok(expected));
    }
    let (first, second) = (text(&vm, "text"), text(&vm, "text"));
    assert_eq!(vm.hash(first), vm.hash(second));

    let items = list(&vm, vec![]);
    let disabled = object(&mut vm, &[("__hash__", Value::NONE)]);
    for (value, expected) in [(items, "list"), (disabled, "C")] {
        let result = vm.hash(value);
        let result = as_value(&vm, result);
        let expected = type_error(&format!("unhashable type: '{expected}'"));
        assert_eq!(show(&mut vm, result), expected);
    }
    // These are results of `__hash__`, and not numbers to hash.
    for (result, expected) in [
        (int(-1), -2),
        (vm.int((1_i64 << 61) - 1), (1 << 61) - 1),
        (vm.int(1_i64 << 62), 1 << 62),
        (big(&vm, 63), 4),
        (Value::TRUE, 1),
    ] {
        let object = returns(&mut vm, "__hash__", result);
        assert_eq!(vm.hash(object), Ok(expected));
    }
    let object = returns(&mut vm, "__hash__", first);
    let result = vm.hash(object);
    let result = as_value(&vm, result);
    let expected = type_error("__hash__ method should return an integer");
    assert_eq!(show(&mut vm, result), expected);
}

trait CloneSmall {
    fn clone_small(self) -> u64;
}

impl CloneSmall for BigInt {
    fn clone_small(self) -> u64 {
        self.try_into().unwrap()
    }
}

#[test]
fn texts() {
    let (mut vm, _) = new_vm(true);
    for (value, expected) in [
        (Value::NONE, "None"),
        (Value::TRUE, "True"),
        (Value::ELLIPSIS, "Ellipsis"),
        (Value::NOT_IMPLEMENTED, "NotImplemented"),
        (int(-5), "-5"),
        (vm.type_value(TypeId::INT), "<class 'int'>"),
    ] {
        let expected = format!("'{expected}'");
        let result = vm.repr(value);
        assert_eq!(show(&mut vm, result), expected);
        let result = vm.str(value);
        assert_eq!(show(&mut vm, result), expected);
    }
    let special = text(&vm, "aé€😀\n");
    let ascii = returns(&mut vm, "__repr__", special);
    let result = vm.ascii(ascii);
    assert_eq!(show(&mut vm, result), "'a\\xe9\\u20ac\\U0001f600\n'");
    // `str` uses `__repr__` if there is no `__str__`.
    let result = vm.str(ascii);
    assert_eq!(result, Ok(special));

    let wrong_repr = returns(&mut vm, "__repr__", int(1));
    let wrong_str = returns(&mut vm, "__str__", int(1));
    let wrong_format = returns(&mut vm, "__format__", int(1));
    let plain = object(&mut vm, &[]);
    let (empty, spec) = (text(&vm, ""), text(&vm, "5"));
    for (result, expected) in [
        (
            vm.repr(wrong_repr),
            "__repr__ returned non-string (type int)",
        ),
        (vm.str(wrong_repr), "__str__ returned non-string (type int)"),
        (vm.str(wrong_str), "__str__ returned non-string (type int)"),
        (
            vm.format(wrong_format, empty),
            "__format__ must return a str, not int",
        ),
        (
            vm.format(int(1), int(2)),
            "format() argument 2 must be str, not int",
        ),
        (
            vm.format(plain, spec),
            "unsupported format string passed to C.__format__",
        ),
        (
            vm.format(Value::NONE, spec),
            "unsupported format string passed to NoneType.__format__",
        ),
    ] {
        assert_eq!(show(&mut vm, result), type_error(expected));
    }
    let result = vm.format(Value::NONE, empty);
    assert_eq!(show(&mut vm, result), "'None'");
    let result = vm.repr(plain).unwrap();
    let result = vm.heap.str(result).unwrap().as_str().to_owned();
    assert!(
        result.starts_with("<C object at 0x") && result.ends_with('>'),
        "{result}"
    );
}

/// A collection shows `[...]` instead of calling its own `repr` without an end.
#[test]
fn an_object_can_contain_itself() {
    let (mut vm, _) = new_vm(true);
    let repr = native!("__repr__", ANY, |vm, args| {
        let itself = args.rest(vm, 0).unwrap();
        if !vm.enter_repr(itself)? {
            return vm.heap.alloc_str("[...]");
        }
        let name = vm.intern("item").unwrap();
        let item = vm.get_attr(itself, name);
        let item = item.and_then(|item| vm.repr(item));
        vm.leave_repr(itself);
        let item = vm.heap.str(item?).unwrap().as_str().to_owned();
        vm.heap.alloc_str(&format!("[{item}]"))
    });
    let repr = method(&vm, repr);
    let outer = object(&mut vm, &[("__repr__", repr)]);
    let inner = instance(&vm, vm.type_of(outer));
    let name = vm.intern("item").unwrap();
    vm.set_attr(outer, name, inner).unwrap();
    vm.set_attr(inner, name, outer).unwrap();
    let result = vm.repr(outer);
    assert_eq!(show(&mut vm, result), "'[[[...]]]'");
    vm.delete_attr(inner, name).unwrap();
    assert!(vm.repr(outer).is_err());
    assert_at_rest(&vm);
}

/// `CPython` asks the dictionary behind the proxy.
#[test]
fn a_mapping_proxy_has_no_hash() {
    let (mut vm, _) = new_vm(true);
    let object = vm.type_value(TypeId::INT);
    let proxy = vm.heap.alloc(crate::heap::MappingProxy { object });
    let result = vm.hash(proxy);
    let result = as_value(&vm, result);
    assert_eq!(show(&mut vm, result), type_error("unhashable type: 'dict'"));
}

/// `C.f = classmethod(C.f)`, again and again, makes each method the function of the next.
#[test]
fn deeply_nested_methods_raise_an_error() {
    let (mut vm, _) = new_vm(false);
    let code = native!("f", ANY, |_, _| Ok(Value::NONE));
    let mut nested = function(&vm, code);
    for _ in 0..if cfg!(miri) { 100 } else { 200_000 } {
        nested = vm.bound_method(nested, Value::NONE);
    }
    let is_recursion = |result: Result<(), Raised>, vm: &Vm| {
        assert!(vm.is_error(&result.unwrap_err(), ErrorKind::RecursionError));
    };
    is_recursion(vm.hash(nested).map(drop), &vm);
    is_recursion(vm.call(nested, &[]).map(drop), &vm);
    assert!(vm.repr(nested).is_ok());
    let same = vm.compare(Comparison::Eq, nested, nested);
    assert_eq!(same, Ok(Value::TRUE));
    assert_at_rest(&vm);
}

/// Special methods that call themselves through the operation.
#[test]
fn endless_recursion_in_a_special_method_raises_an_error() {
    let (mut vm, _) = new_vm(false);
    let repr = native!("__repr__", ANY, |vm, args| vm
        .repr(args.rest(vm, 0).unwrap()));
    let hash = native!("__hash__", ANY, |vm, args| {
        let hash = vm.hash(args.rest(vm, 0).unwrap())?;
        Ok(vm.int(hash))
    });
    let equal = native!("__eq__", ANY, |vm, args| {
        let itself = args.rest(vm, 0).unwrap();
        vm.compare(Comparison::Eq, itself, itself)
    });
    let (repr, hash, equal) = (method(&vm, repr), method(&vm, hash), method(&vm, equal));
    let object = object(
        &mut vm,
        &[("__repr__", repr), ("__hash__", hash), ("__eq__", equal)],
    );
    let is_recursion = |result: Result<(), Raised>, vm: &Vm| {
        assert!(vm.is_error(&result.unwrap_err(), ErrorKind::RecursionError));
    };
    is_recursion(vm.repr(object).map(drop), &vm);
    is_recursion(vm.hash(object).map(drop), &vm);
    is_recursion(vm.equal(object, int(1)).map(drop), &vm);
    assert_at_rest(&vm);
}

#[test]
fn items() {
    let (mut vm, _) = new_vm(true);
    let object_class = vm.type_value(TypeId::INT);
    let plain = object(&mut vm, &[]);
    let any = method(&vm, native!("any", ANY, |vm, args| Ok(argument(vm, args))));
    let only_set = object(&mut vm, &[("__setitem__", any)]);
    let only_delete = object(&mut vm, &[("__delitem__", any)]);
    let readable = object(&mut vm, &[("__getitem__", any)]);
    assert_eq!(vm.get_item(readable, int(4)), Ok(int(4)));
    assert_eq!(vm.set_item(only_set, int(1), int(2)), Ok(()));
    assert_eq!(vm.delete_item(only_delete, int(1)), Ok(()));
    let done = |result: Result<(), Raised>| result.map(|()| Value::NONE);
    for (result, expected) in [
        (
            vm.get_item(int(5), int(0)),
            "TypeError: 'int' object is not subscriptable",
        ),
        (
            vm.get_item(plain, int(0)),
            "TypeError: 'C' object is not subscriptable",
        ),
        (
            vm.get_item(object_class, int(0)),
            "TypeError: type 'int' is not subscriptable",
        ),
        (
            done(vm.set_item(int(5), int(0), int(0))),
            "TypeError: 'int' object does not support item assignment",
        ),
        (
            done(vm.delete_item(plain, int(0))),
            "TypeError: 'C' object doesn't support item deletion",
        ),
        (
            done(vm.delete_item(plain, Value::NONE)),
            "TypeError: 'C' object does not support item deletion",
        ),
        (
            done(vm.delete_item(int(5), int(0))),
            "TypeError: 'int' object does not support item deletion",
        ),
        (
            done(vm.delete_item(only_set, int(0))),
            "AttributeError: __delitem__",
        ),
        (
            done(vm.set_item(only_delete, int(0), int(0))),
            "AttributeError: __setitem__",
        ),
    ] {
        assert_eq!(show(&mut vm, result), expected);
    }
    let generic = native!("__class_getitem__", ANY, |vm, args| {
        Ok(args.rest(vm, 0).unwrap_or(Value::NONE))
    });
    let generic = function(&vm, generic);
    let class = class(
        &mut vm,
        "G",
        TypeId::OBJECT,
        &[("__class_getitem__", generic)],
    );
    let class = vm.type_value(class);
    assert_eq!(vm.get_item(class, int(7)), Ok(int(7)));
}

#[test]
fn collections_treat_an_object_as_equal_to_itself() {
    let (mut vm, _) = new_vm(true);
    let nan = Value::float(f64::NAN);
    assert_eq!(vm.equal(nan, nan), Ok(true));
    assert_eq!(vm.compare(Comparison::Eq, nan, nan), Ok(Value::FALSE));
    assert_eq!(vm.compare(Comparison::Ne, nan, nan), Ok(Value::TRUE));
    assert_eq!(vm.compare(Comparison::Le, nan, nan), Ok(Value::FALSE));

    let never = native!("__eq__", ANY, |_, _| Ok(Value::FALSE));
    let never = method(&vm, never);
    let object = object(&mut vm, &[("__eq__", never)]);
    assert_eq!(vm.equal(object, object), Ok(true));
    assert_eq!(vm.compare(Comparison::Eq, object, object), Ok(Value::FALSE));
    // `object.__ne__` asks `__eq__`.
    assert_eq!(vm.compare(Comparison::Ne, object, object), Ok(Value::TRUE));
    // The result of an operator can be anything.
    let strange = returns(&mut vm, "__lt__", int(5));
    assert_eq!(vm.compare(Comparison::Lt, strange, int(1)), Ok(int(5)));
    assert_eq!(vm.less(strange, int(1)), Ok(true));
}

/// Prints `<name of the class>.<method> ` and returns `NotImplemented`.
macro_rules! logging {
    ($($name:literal),+) => {
        [$((
            $name,
            native!($name, ANY, |vm, args| {
                let class = vm.type_name(args.rest(vm, 0).unwrap()).to_owned();
                log(vm, &format!("{class}.{} ", $name));
                Ok(Value::NOT_IMPLEMENTED)
            }),
        )),+]
    };
}

fn logging_class(
    vm: &mut Vm,
    name: &str,
    base: TypeId,
    methods: &[(&'static str, &'static NativeSpec)],
) -> TypeId {
    let methods: Vec<_> = methods
        .iter()
        .map(|&(name, code)| (name, method(vm, code)))
        .collect();
    class(vm, name, base, &methods)
}

/// The expected orders come from running the same classes in `CPython` 3.12.
#[test]
fn operators_ask_both_operands_in_the_order_of_python() {
    let (mut vm, output) = new_vm(true);
    let all = logging!(
        "__add__", "__radd__", "__iadd__", "__lt__", "__gt__", "__eq__"
    );
    let base = logging_class(&mut vm, "A", TypeId::OBJECT, &all);
    let other = logging_class(&mut vm, "B", TypeId::OBJECT, &all);
    let plain = logging_class(&mut vm, "P", base, &[]);
    let reflecting = logging_class(&mut vm, "R", base, &logging!("__radd__"));
    let [a, b, p, r] = [base, other, plain, reflecting].map(|class| instance(&vm, class));
    let add = "TypeError: unsupported operand type(s) for +";
    let less = "TypeError: '<' not supported between instances of";
    for (left, right, expected_add, expected_less) in [
        (a, b, "A.__add__ B.__radd__ ", "A.__lt__ B.__gt__ "),
        // For arithmetic, equal types have no second try.
        (a, a, "A.__add__ ", "A.__lt__ A.__gt__ "),
        (a, p, "A.__add__ P.__radd__ ", "P.__gt__ A.__lt__ "),
        (a, r, "R.__radd__ A.__add__ ", "R.__gt__ A.__lt__ "),
        (r, a, "R.__add__ A.__radd__ ", "R.__lt__ A.__gt__ "),
        (a, int(1), "A.__add__ ", "A.__lt__ "),
        (int(1), a, "A.__radd__ ", "A.__gt__ "),
    ] {
        let names = [left, right].map(|value| vm.type_name(value).to_owned());
        let names = names.each_ref();
        let result = vm.binary(Operator::Add, left, right);
        let message = format!("{add}: '{}' and '{}'", names[0], names[1]);
        assert_eq!(show(&mut vm, result), message);
        assert_eq!(output.take(), expected_add);

        let result = vm.compare(Comparison::Lt, left, right);
        let message = format!("{less} '{}' and '{}'", names[0], names[1]);
        assert_eq!(show(&mut vm, result), message);
        assert_eq!(output.take(), expected_less);
    }
    let result = vm.in_place(Operator::Add, a, b);
    let message = "TypeError: unsupported operand type(s) for +=: 'A' and 'B'";
    assert_eq!(show(&mut vm, result), message);
    assert_eq!(output.take(), "A.__iadd__ A.__add__ B.__radd__ ");

    assert_eq!(vm.compare(Comparison::Eq, a, b), Ok(Value::FALSE));
    assert_eq!(output.take(), "A.__eq__ B.__eq__ ");
    assert_eq!(vm.compare(Comparison::Eq, a, a), Ok(Value::TRUE));
    assert_eq!(output.take(), "A.__eq__ A.__eq__ ");
}

/// `[1] + x` asks `x.__radd__` before the list, because `CPython` tries numbers first. The
/// expected orders come from running the same classes in `CPython` 3.12.
#[test]
fn sequences_come_after_the_methods_of_numbers() {
    use Operator::{Add, Mul};

    let (mut vm, output) = new_vm(true);
    let logs = logging!("__radd__", "__rmul__");
    let answers = [
        native!("__radd__", ANY, |_, _| Ok(int(7))),
        native!("__rmul__", ANY, |_, _| Ok(int(7))),
        native!("__index__", ANY, |_, _| Ok(int(2))),
    ]
    .map(|code| (code.name, method(&vm, code)));
    let answering = class(&mut vm, "X", TypeId::OBJECT, &answers);
    let count = class(&mut vm, "I", TypeId::INT, &answers);
    let logging = logging_class(&mut vm, "L", TypeId::OBJECT, &logs);
    let plain_list = class(&mut vm, "S", TypeId::LIST, &[]);
    let [x, logging] = [answering, logging].map(|class| instance(&vm, class));
    let count = vm.alloc_as(BigInt::from(2), count);
    let bytes = vm.heap.alloc(crate::heap::Bytes {
        data: Box::default(),
    });
    let sequences = [
        list(&vm, vec![int(1)]),
        vm.heap.alloc_tuple(&[int(1)]).unwrap(),
        text(&vm, "a"),
        bytes,
    ];
    for left in sequences {
        for (op, right) in [(Add, x), (Mul, x), (Add, count), (Mul, count)] {
            assert_eq!(vm.binary(op, left, right), Ok(int(7)));
            assert_eq!(vm.in_place(op, left, right), Ok(int(7)));
        }
        for (op, expected) in [(Add, "L.__radd__ "), (Mul, "L.__rmul__ ")] {
            assert!(vm.binary(op, left, logging).is_err());
            assert_eq!(output.take(), expected);
            assert!(vm.in_place(op, left, logging).is_err());
            assert_eq!(output.take(), expected);
        }
    }
    let is_sorting = false;
    let items = vec![int(1)];
    let sub = vm.alloc_as(List { items, is_sorting }, plain_list);
    assert_eq!(vm.binary(Add, sub, x), Ok(int(7)));
    assert_eq!(vm.binary(Mul, sub, x), Ok(int(7)));
    assert_eq!(vm.in_place(Mul, sub, x), Ok(int(7)));
}

/// A subclass of a sequence with its own method takes part like a number.
#[test]
fn a_sequence_with_its_own_operator_goes_first() {
    let (mut vm, output) = new_vm(true);
    let own = logging_class(&mut vm, "S", TypeId::LIST, &logging!("__add__", "__mul__"));
    let other = logging_class(
        &mut vm,
        "L",
        TypeId::OBJECT,
        &logging!("__radd__", "__rmul__"),
    );
    let is_sorting = false;
    let items = Vec::new();
    let left = vm.alloc_as(List { items, is_sorting }, own);
    let right = instance(&vm, other);
    for (op, symbol, expected) in [
        (Operator::Add, "+", "S.__add__ L.__radd__ "),
        (Operator::Mul, "*", "S.__mul__ L.__rmul__ "),
    ] {
        let message = format!("unsupported operand type(s) for {symbol}: 'S' and 'L'");
        let result = vm.binary(op, left, right);
        assert_eq!(show(&mut vm, result), type_error(&message));
        assert_eq!(output.take(), expected);
    }
}

/// After a class of a program, `*=` names both types, and `*` only one.
#[test]
fn the_messages_of_repeating_name_the_right_type() {
    let (mut vm, _) = new_vm(true);
    let items = text(&vm, "a");
    let plain = object(&mut vm, &[]);
    let no_count = "can't multiply sequence by non-int of type 'C'";
    let result = vm.binary(Operator::Mul, plain, items);
    assert_eq!(show(&mut vm, result), type_error(no_count));
    let result = vm.in_place(Operator::Mul, items, plain);
    assert_eq!(show(&mut vm, result), type_error(no_count));
    let result = vm.in_place(Operator::Mul, plain, items);
    let expected = "unsupported operand type(s) for *=: 'C' and 'str'";
    assert_eq!(show(&mut vm, result), type_error(expected));
}

/// `n` in `'a' * n`
#[test]
fn a_repeat_count_is_any_kind_of_integer() {
    let (mut vm, _) = new_vm(true);
    let index = native!("__index__", ANY, |_, _| Ok(int(3)));
    let index = method(&vm, index);
    let index = object(&mut vm, &[("__index__", index)]);
    let plain = object(&mut vm, &[]);
    assert_eq!(vm.repeat_count(index), Ok(Some(3)));
    assert_eq!(vm.repeat_count(Value::TRUE), Ok(Some(1)));
    assert_eq!(vm.repeat_count(int(-2)), Ok(Some(-2)));
    assert_eq!(vm.repeat_count(plain), Ok(None));
    assert_eq!(vm.repeat_count(Value::float(1.0)), Ok(None));
    let big = vm.big_int(BigInt::from(1_u128 << 70));
    let error = vm.repeat_count(big).unwrap_err();
    assert!(vm.is_error(&error, ErrorKind::OverflowError));
}

#[test]
#[allow(clippy::too_many_lines, reason = "this is a list")]
fn unsupported_operands_raise_type_errors() {
    use Operator::{Add, FloorDiv, MatMul, Mod, Mul, Pow, Sub};

    let (mut vm, _) = new_vm(true);
    let a = text(&vm, "a");
    let bytes = vm.heap.alloc(crate::heap::Bytes {
        data: Box::default(),
    });
    let items = list(&vm, vec![]);
    let tuple = vm.heap.alloc_tuple(&[]).unwrap();
    let plain = object(&mut vm, &[]);
    let big = vm.int(1_i64 << 60);
    for (op, left, right, expected) in [
        (
            Add,
            Value::NONE,
            int(1),
            "unsupported operand type(s) for +: 'NoneType' and 'int'",
        ),
        (
            Sub,
            Value::TRUE,
            Value::NONE,
            "unsupported operand type(s) for -: 'bool' and 'NoneType'",
        ),
        (
            Pow,
            Value::NONE,
            int(1),
            "unsupported operand type(s) for ** or pow(): 'NoneType' and 'int'",
        ),
        (
            MatMul,
            int(1),
            big,
            "unsupported operand type(s) for @: 'int' and 'int'",
        ),
        (
            FloorDiv,
            items,
            items,
            "unsupported operand type(s) for //: 'list' and 'list'",
        ),
        (
            Mod,
            int(1),
            a,
            "unsupported operand type(s) for %: 'int' and 'str'",
        ),
        (
            Add,
            a,
            int(1),
            "can only concatenate str (not \"int\") to str",
        ),
        (
            Add,
            int(1),
            a,
            "unsupported operand type(s) for +: 'int' and 'str'",
        ),
        (
            Add,
            items,
            plain,
            "can only concatenate list (not \"C\") to list",
        ),
        (
            Add,
            tuple,
            items,
            "can only concatenate tuple (not \"list\") to tuple",
        ),
        (Add, bytes, int(1), "can't concat int to bytes"),
        (
            Mul,
            a,
            a,
            "can't multiply sequence by non-int of type 'str'",
        ),
        (
            Mul,
            Value::NONE,
            a,
            "can't multiply sequence by non-int of type 'NoneType'",
        ),
        (
            Mul,
            plain,
            items,
            "can't multiply sequence by non-int of type 'C'",
        ),
    ] {
        let result = vm.binary(op, left, right);
        assert_eq!(show(&mut vm, result), type_error(expected));
    }
    let result = vm.in_place(Pow, Value::NONE, int(1));
    let expected = "unsupported operand type(s) for **=: 'NoneType' and 'int'";
    assert_eq!(show(&mut vm, result), type_error(expected));
    for (op, value, expected) in [
        (
            UnaryOperator::Neg,
            plain,
            "bad operand type for unary -: 'C'",
        ),
        (UnaryOperator::Pos, a, "bad operand type for unary +: 'str'"),
        (
            UnaryOperator::Invert,
            items,
            "bad operand type for unary ~: 'list'",
        ),
    ] {
        let result = vm.unary(op, value);
        assert_eq!(show(&mut vm, result), type_error(expected));
    }
}

#[test]
fn integers() {
    let (mut vm, _) = new_vm(true);
    let huge = vm.int(1_i64 << 62);
    let larger = vm.binary(Operator::Mul, huge, int(8)).unwrap();
    let smaller = vm.unary(UnaryOperator::Neg, larger).unwrap();
    let three = returns(&mut vm, "__index__", int(3));
    let a = text(&vm, "a");
    let wrong = returns(&mut vm, "__index__", a);
    assert_eq!(vm.index(Value::TRUE), Ok(int(1)));
    assert_eq!(vm.index(three), Ok(int(3)));
    assert_eq!(vm.index(larger), Ok(larger));
    assert_eq!(vm.index_clamped(three), Ok(3));
    assert_eq!(vm.index_clamped(larger), Ok(i64::MAX));
    assert_eq!(vm.index_clamped(smaller), Ok(i64::MIN));
    assert_eq!(vm.index_or(three, ErrorKind::IndexError), Ok(3));
    for (kind, name) in [
        (ErrorKind::IndexError, "IndexError"),
        (ErrorKind::OverflowError, "OverflowError"),
    ] {
        let result = vm.index_or(smaller, kind).map(|_| Value::NONE);
        let expected = format!("{name}: cannot fit 'int' into an index-sized integer");
        assert_eq!(show(&mut vm, result), expected);
    }
    let result = vm.index(a);
    let expected = type_error("'str' object cannot be interpreted as an integer");
    assert_eq!(show(&mut vm, result), expected);
    let result = vm.index(wrong);
    let expected = type_error("__index__ returned non-int (type str)");
    assert_eq!(show(&mut vm, result), expected);
    let result = vm.index_clamped(a).map(|_| Value::NONE);
    let expected = type_error("slice indices must be integers or None or have an __index__ method");
    assert_eq!(show(&mut vm, result), expected);
}

/// A subclass of `int` is an integer everywhere, but `index` returns a plain one.
#[test]
fn numbers_of_subclasses() {
    let (mut vm, _) = new_vm(true);
    let class = class(&mut vm, "I", TypeId::INT, &[]);
    let five = vm.alloc_as(BigInt::from(5), class);
    assert_eq!(vm.index(five), Ok(int(5)));
    assert_eq!(vm.hash(five), Ok(5));
    assert_eq!(vm.truth(five), Ok(true));
    assert_eq!(vm.equal(five, int(5)), Ok(true));
    assert_eq!(vm.less(int(4), five), Ok(true));
    assert_eq!(vm.binary(Operator::Add, five, five), Ok(int(10)));
    assert_eq!(vm.binary(Operator::Sub, int(7), five), Ok(int(2)));
    assert_eq!(vm.unary(UnaryOperator::Neg, five), Ok(int(-5)));
    let result = vm.str(five);
    assert_eq!(show(&mut vm, result), "'5'");
    let class = super::class(&mut vm, "F", TypeId::FLOAT, &[]);
    let float = vm.alloc_as(crate::heap::Float { value: 1.5 }, class);
    assert_eq!(vm.as_float(float), Some(1.5));
    assert_eq!(vm.as_float(int(1)), None);
}

#[test]
fn the_table_of_special_methods_follows_the_classes() {
    let (mut vm, _) = new_vm(true);
    let base = class(&mut vm, "A", TypeId::OBJECT, &[]);
    let middle = class(&mut vm, "B", base, &[]);
    let last = class(&mut vm, "C", middle, &[]);
    let object = instance(&vm, last);
    let name = Special::Len.symbol();
    assert_eq!(vm.symbol_name(name), "__len__");
    let [one, two] = [
        native!("__len__", ANY, |_, _| Ok(int(1))),
        native!("__len__", ANY, |_, _| Ok(int(2))),
    ]
    .map(|code| method(&vm, code));
    assert!(vm.len(object).is_err());
    vm.set_class_attribute(base, name, one).unwrap();
    assert_eq!(vm.len(object), Ok(1));
    vm.set_class_attribute(middle, name, two).unwrap();
    assert_eq!(vm.len(object), Ok(2));
    assert_eq!(vm.type_object(base).special(Special::Len), one);
    vm.remove_class_attribute(middle, name).unwrap();
    assert_eq!(vm.len(object), Ok(1));
    assert_eq!(vm.remove_class_attribute(middle, name), None);
    vm.remove_class_attribute(base, name).unwrap();
    assert!(vm.len(object).is_err());
}

/// Creates a class with several bases, and `mro` as the order in which they are searched.
fn derived(vm: &mut Vm, bases: &[TypeId], mro: &[TypeId]) -> TypeId {
    let new = NewClass {
        name: "D".to_owned(),
        bases: bases.to_vec(),
        mro: mro.to_vec(),
        metaclass: TypeId::TYPE,
        attributes: NameTable::new(),
    };
    vm.add_class(new).unwrap()
}

/// A change can matter to a subclass even if the class in between looks the same before
/// and after it.
#[test]
fn a_change_of_a_class_reaches_subclasses_with_several_bases() {
    let (mut vm, _) = new_vm(true);
    let [one, two] = [
        native!("__len__", ANY, |_, _| Ok(int(1))),
        native!("__len__", ANY, |_, _| Ok(int(2))),
    ]
    .map(|code| method(&vm, code));
    let top = class(&mut vm, "A", TypeId::OBJECT, &[("__len__", one)]);
    let left = class(&mut vm, "X", top, &[]);
    let right = class(&mut vm, "Y", top, &[("__len__", two)]);
    let object = TypeId::OBJECT;
    let direct = derived(&mut vm, &[left, right], &[left, right, top, object]);
    let below = class(&mut vm, "M", left, &[]);
    let indirect = derived(&mut vm, &[below, right], &[below, left, right, top, object]);
    let objects = [direct, indirect].map(|class| instance(&vm, class));
    let name = Special::Len.symbol();
    let lengths = |vm: &mut Vm| objects.map(|object| vm.len(object).unwrap());
    assert_eq!(lengths(&mut vm), [2, 2]);
    vm.set_class_attribute(left, name, one).unwrap();
    assert_eq!(lengths(&mut vm), [1, 1]);
    vm.remove_class_attribute(left, name).unwrap();
    assert_eq!(lengths(&mut vm), [2, 2]);
    // An own entry of a class in between hides the change.
    vm.set_class_attribute(below, name, two).unwrap();
    vm.set_class_attribute(left, name, one).unwrap();
    assert_eq!(lengths(&mut vm), [1, 2]);
}

/// Every level doubles the number of ways from the first class to the last one.
#[test]
fn a_change_visits_each_subclass_once() {
    let (mut vm, _) = new_vm(false);
    let top = class(&mut vm, "A", TypeId::OBJECT, &[]);
    let mut last = top;
    for _ in 0..if cfg!(miri) { 12 } else { 60 } {
        let mro = vm.type_object(last).mro.to_vec();
        let left = derived(&mut vm, &[last], &mro);
        let right = derived(&mut vm, &[last], &mro);
        let both = [&[left, right], &*mro].concat();
        last = derived(&mut vm, &[left, right], &both);
    }
    let code = native!("__len__", ANY, |_, _| Ok(int(1)));
    let code = method(&vm, code);
    let name = Special::Len.symbol();
    vm.set_class_attribute(top, name, code).unwrap();
    let object = instance(&vm, last);
    assert_eq!(vm.len(object), Ok(1));
}

/// The numbers of the names must be those of the methods, also for a `None` entry.
#[test]
fn every_special_method_has_the_symbol_of_its_name() {
    let (mut vm, _) = new_vm(false);
    for special in Special::ALL {
        assert_eq!(vm.intern(special.name()).unwrap(), special.symbol());
    }
    let list = vm.type_object(TypeId::LIST);
    assert_eq!(list.special(Special::Hash), Value::NONE);
    assert_eq!(list.special(Special::GetAttr), Value::UNSET);
}

#[test]
fn texts_of_subclasses() {
    let (mut vm, _) = new_vm(true);
    let class = class(&mut vm, "S", TypeId::STR, &[]);
    let subclass = vm.alloc_str_as("text", class).unwrap();
    let plain = vm.alloc_str_as("text", TypeId::STR).unwrap();
    assert_eq!(vm.type_of(subclass), class);
    assert_eq!(vm.type_of(plain), TypeId::STR);
    assert_eq!(vm.len(subclass), Ok(4));
    assert_eq!(vm.hash(subclass), vm.hash(plain));
    assert_eq!(vm.equal(subclass, plain), Ok(true));
    // `str` gives a string without the class.
    let result = vm.str(subclass).unwrap();
    assert_eq!(vm.type_of(result), TypeId::STR);
}

#[test]
fn an_object_has_a_largest_size() {
    let (vm, _) = new_vm(false);
    assert_eq!(vm.reserve(0xFFFF_FFFF), Ok(()));
    let error = vm.reserve(usize::MAX).unwrap_err();
    assert!(vm.is_error(&error, ErrorKind::MemoryError));
}

/// Returns an object of a new class with this base, whose special methods return these.
fn number(vm: &mut Vm, base: TypeId, methods: &[(&str, Value)]) -> TypeId {
    let mut attributes = Vec::new();
    for &(name, result) in methods {
        let give = match name {
            "__int__" => native!("__int__", ANY, |vm, args| stored(vm, args, "int")),
            "__float__" => native!("__float__", ANY, |vm, args| stored(vm, args, "float")),
            _ => native!("__index__", ANY, |vm, args| stored(vm, args, "index")),
        };
        attributes.push((name, method(vm, give)));
        attributes.push((name.trim_matches('_'), result));
    }
    class(vm, "C", base, &attributes)
}

fn stored(vm: &mut Vm, args: Args, name: &str) -> Result<Value, Raised> {
    let name = vm.intern(name).unwrap();
    vm.get_attr(args.rest(vm, 0).unwrap(), name)
}

#[test]
fn conversions_to_int() {
    let (mut vm, _) = new_vm(true);
    let a = text(&vm, "a");
    let plain = object(&mut vm, &[]);
    let huge = vm.big_int(BigInt::from(1) << 70_u32);
    let subclass = class(&mut vm, "I", TypeId::INT, &[]);
    let nine = vm.alloc_as(BigInt::from(9), subclass);
    let own_int = number(&mut vm, TypeId::INT, &[("__int__", int(8))]);
    let own_int = vm.alloc_as(BigInt::from(3), own_int);
    let subclass = class(&mut vm, "F", TypeId::FLOAT, &[]);
    let float = vm.alloc_as(crate::heap::Float { value: -3.5 }, subclass);
    let with = |vm: &mut Vm, methods: &[(&str, Value)]| {
        let class = number(vm, TypeId::OBJECT, methods);
        instance(vm, class)
    };
    let argument = "TypeError: int() argument must be a string, a bytes-like object or a real \
                    number, not";
    for (value, expected) in [
        (Value::float(1.9), "1".to_owned()),
        (Value::float(-1.9), "-1".to_owned()),
        (Value::float(1e20), "100000000000000000000".to_owned()),
        (
            Value::float(-9_007_199_254_740_994.0),
            "-9007199254740994".to_owned(),
        ),
        (
            Value::float(f64::NAN),
            "ValueError: cannot convert float NaN to integer".to_owned(),
        ),
        (
            Value::float(f64::INFINITY),
            "OverflowError: cannot convert float infinity to integer".to_owned(),
        ),
        (Value::TRUE, "1".to_owned()),
        (Value::NONE, format!("{argument} 'NoneType'")),
        (a, format!("{argument} 'str'")),
        (plain, format!("{argument} 'C'")),
        (nine, "9".to_owned()),
        (own_int, "8".to_owned()),
        (float, "-3".to_owned()),
        (
            with(&mut vm, &[("__int__", huge)]),
            "1180591620717411303424".to_owned(),
        ),
        (with(&mut vm, &[("__int__", Value::TRUE)]), "1".to_owned()),
        (with(&mut vm, &[("__int__", nine)]), "9".to_owned()),
        (
            with(&mut vm, &[("__int__", a), ("__index__", int(3))]),
            "TypeError: __int__ returned non-int (type str)".to_owned(),
        ),
        (with(&mut vm, &[("__index__", int(7))]), "7".to_owned()),
        (
            with(&mut vm, &[("__index__", a)]),
            "TypeError: __index__ returned non-int (type str)".to_owned(),
        ),
        (
            with(&mut vm, &[("__float__", Value::float(1.5))]),
            format!("{argument} 'C'"),
        ),
    ] {
        let result = vm.to_int(value);
        if let Ok(result) = result {
            assert_eq!(vm.type_of(result), TypeId::INT);
        }
        assert_eq!(show(&mut vm, result), expected);
    }
}

#[test]
fn conversions_to_float() {
    let (mut vm, _) = new_vm(true);
    let power =
        |vm: &Vm, exponent: u32, more: i64| vm.big_int((BigInt::from(1) << exponent) + more);
    let largest: BigInt = (BigInt::from(1) << 1024_u32) - (BigInt::from(1) << 970_u32);
    let too_large = vm.big_int(largest.clone());
    let largest = vm.big_int(largest - 1);
    let class_of_f = class(&mut vm, "F", TypeId::FLOAT, &[]);
    let subclass = vm.alloc_as(crate::heap::Float { value: 1.5 }, class_of_f);
    let own_float = number(&mut vm, TypeId::INT, &[("__float__", Value::float(9.5))]);
    let own_float = vm.alloc_as(BigInt::from(3), own_float);
    let with = |vm: &mut Vm, name, value| {
        let class = number(vm, TypeId::OBJECT, &[(name, value)]);
        instance(vm, class)
    };
    for (value, expected) in [
        (int(1), 1.0),
        (int(-5), -5.0),
        (Value::TRUE, 1.0),
        (Value::float(2.5), 2.5),
        (subclass, 1.5),
        (own_float, 9.5),
        (largest, f64::MAX),
        (power(&vm, 1023, 0), 8.988_465_674_311_58e307),
        // The middle between two numbers goes to the even one, but only the exact middle.
        (power(&vm, 53, 1), 9_007_199_254_740_992.0),
        (power(&vm, 53, 3), 9_007_199_254_740_996.0),
        (
            power(&vm, 100, 1 << 47),
            1_267_650_600_228_229_401_496_703_205_376.0,
        ),
        (
            vm.big_int((BigInt::from(1) << 100_u32) + (1_i64 << 47) + 1),
            1_267_650_600_228_229_682_971_679_916_032.0,
        ),
        (with(&mut vm, "__float__", Value::float(2.5)), 2.5),
        (with(&mut vm, "__float__", subclass), 1.5),
        (with(&mut vm, "__index__", int(7)), 7.0),
    ] {
        assert_eq!(vm.to_float(value).map(f64::to_bits), Ok(expected.to_bits()));
    }
    let a = text(&vm, "a");
    let overflow = "OverflowError: int too large to convert to float";
    let argument = "TypeError: float() argument must be a string or a real number, not";
    for (value, expected) in [
        (too_large, overflow.to_owned()),
        (power(&vm, 5000, 0), overflow.to_owned()),
        (with(&mut vm, "__index__", too_large), overflow.to_owned()),
        (Value::NONE, format!("{argument} 'NoneType'")),
        (with(&mut vm, "__int__", int(3)), format!("{argument} 'C'")),
        (
            with(&mut vm, "__float__", int(1)),
            "TypeError: C.__float__ returned non-float (type int)".to_owned(),
        ),
        (
            with(&mut vm, "__index__", a),
            "TypeError: __index__ returned non-int (type str)".to_owned(),
        ),
    ] {
        let result = vm.to_float(value).map(Value::float);
        assert_eq!(show(&mut vm, result), expected);
    }
}

#[test]
fn a_key_error_shows_the_key() {
    let (mut vm, _) = new_vm(true);
    let error = Raised::key_error(&vm, int(5));
    assert_eq!(show(&mut vm, Err(error)), "KeyError: 5");
    let broken = returns(&mut vm, "__repr__", int(1));
    let error = Raised::key_error(&vm, broken);
    let expected = "KeyError: <exception str() failed>";
    assert_eq!(show(&mut vm, Err(error)), expected);
}

#[test]
fn errors_belong_to_groups() {
    use ErrorKind::{
        ArithmeticError, BaseException, Exception, IndexError, KeyError, KeyboardInterrupt,
        LookupError, OverflowError, RecursionError, RuntimeError, UnicodeDecodeError, ValueError,
    };
    let (vm, _) = new_vm(false);
    for (error, class, expected) in [
        (KeyError, LookupError, true),
        (IndexError, LookupError, true),
        (LookupError, IndexError, false),
        (IndexError, KeyError, false),
        (OverflowError, ArithmeticError, true),
        (RecursionError, RuntimeError, true),
        (UnicodeDecodeError, ValueError, true),
        (UnicodeDecodeError, Exception, true),
        (KeyboardInterrupt, Exception, false),
        (KeyboardInterrupt, BaseException, true),
        (BaseException, BaseException, true),
    ] {
        assert_eq!(
            vm.is_error(&Raised::new(error, ""), class),
            expected,
            "{error:?} {class:?}"
        );
    }
    assert!(!vm.is_error(&Raised::Stopped, BaseException));
}

/// The types of numbers will list these. `vm.to_int` asks them for a subclass, so they must
/// not ask back.
#[test]
fn the_shared_conversions_work_on_every_number() {
    let methods: [&'static NativeSpec; 3] = [&methods::INT, &methods::FLOAT, &methods::INDEX];
    let (mut vm, _) = new_vm(true);
    let subclass = class(&mut vm, "F", TypeId::FLOAT, &[]);
    let float = vm.alloc_as(crate::heap::Float { value: 2.5 }, subclass);
    let [to_int, to_float, index] = methods.map(|code| function(&vm, code));
    for (method, value, expected) in [
        (to_int, int(5), int(5)),
        (to_int, Value::TRUE, int(1)),
        (to_int, float, int(2)),
        (to_float, float, Value::float(2.5)),
        (to_float, int(5), Value::float(5.0)),
        (index, Value::TRUE, int(1)),
    ] {
        assert_eq!(vm.call(method, &[value]), Ok(expected));
    }
    assert!(vm.call(index, &[float]).is_err());
}

#[test]
fn class_epoch_tracks_cache_invalidating_changes() {
    let (mut vm, _) = new_vm(false);
    assert_eq!(vm.class_epoch(), 1);
    let total = vm.intern("total").unwrap();
    let helper = vm.intern("helper").unwrap();
    let missing = vm.intern("missing").unwrap();
    let counter = class(&mut vm, "Counter", TypeId::OBJECT, &[("total", int(0))]);
    assert_eq!(vm.class_epoch(), 1);

    // Updating plain class data (`Counter.total += 1`) must keep all caches.
    vm.set_class_attribute(counter, total, int(1)).unwrap();
    assert_eq!(vm.class_epoch(), 1);
    vm.set_class_attribute(counter, total, text(&vm, "one"))
        .unwrap();
    assert_eq!(vm.class_epoch(), 1);

    // Adding a new class attribute bumps the epoch.
    vm.set_class_attribute(counter, helper, int(0)).unwrap();
    let e2 = vm.class_epoch();
    assert!(e2 > 1);

    // Removing a missing attribute does not bump; removing an existing one does.
    assert_eq!(vm.remove_class_attribute(counter, missing), None);
    assert_eq!(vm.class_epoch(), e2);
    assert_eq!(vm.remove_class_attribute(counter, helper), Some(int(0)));
    let e3 = vm.class_epoch();
    assert!(e3 > e2);

    // Replacing data with a Python function, built-in function, method descriptor or
    // descriptor bumps, and replacing that back with plain data bumps too.
    let py_fn = vm.heap.alloc(crate::heap::Function {
        code: crate::interpreter::CodeId::for_tests(),
        defaults: Value::UNSET,
        keyword_defaults: Value::UNSET,
        closure: Box::new([]),
        details: None,
    });
    let builtin_fn = function(&vm, native!("f", ANY, |_, _| Ok(Value::NONE)));
    let desc_method = method(&vm, native!("m", ANY, |_, _| Ok(Value::NONE)));
    let prop = vm.heap.alloc(crate::heap::Property {
        getter: Value::UNSET,
        setter: Value::UNSET,
        deleter: Value::UNSET,
        doc: Value::UNSET,
        name: Value::UNSET,
    });
    let get_fn = method(&vm, native!("__get__", ANY, |_, _| Ok(Value::NONE)));
    let set_fn = method(&vm, native!("__set__", ANY, |_, _| Ok(Value::NONE)));
    let del_fn = method(&vm, native!("__delete__", ANY, |_, _| Ok(Value::NONE)));
    let getter_class = class(&mut vm, "GetDesc", TypeId::OBJECT, &[("__get__", get_fn)]);
    let setter_class = class(&mut vm, "SetDesc", TypeId::OBJECT, &[("__set__", set_fn)]);
    let deleter_class = class(
        &mut vm,
        "DelDesc",
        TypeId::OBJECT,
        &[("__delete__", del_fn)],
    );
    let getter = instance(&vm, getter_class);
    let setter = instance(&vm, setter_class);
    let deleter = instance(&vm, deleter_class);
    let mut epoch = vm.class_epoch();
    assert_eq!(epoch, e3);

    for candidate in [
        py_fn,
        builtin_fn,
        desc_method,
        prop,
        getter,
        setter,
        deleter,
    ] {
        vm.set_class_attribute(counter, total, candidate).unwrap();
        assert!(vm.class_epoch() > epoch);
        epoch = vm.class_epoch();
        vm.set_class_attribute(counter, total, int(4)).unwrap();
        assert!(vm.class_epoch() > epoch);
        epoch = vm.class_epoch();
    }

    // Mutating a special method on an existing class bumps the epoch.
    vm.set_class_attribute(counter, Special::Hash.symbol(), Value::NONE)
        .unwrap();
    assert!(vm.class_epoch() > epoch);
}

#[test]
fn type_flags_for_built_in_types() {
    let (mut vm, _) = new_vm(false);
    let object_flags = vm.type_object(TypeId::OBJECT).flags;
    assert!(object_flags.has_default_new());
    assert!(object_flags.has_default_init());
    assert!(object_flags.is_hashable());
    assert!(!object_flags.has_call());
    assert!(!object_flags.has_get_descriptor());
    assert!(!object_flags.is_data_descriptor());

    let list_flags = vm.type_object(TypeId::LIST).flags;
    assert!(!list_flags.has_default_new());
    assert!(!list_flags.is_hashable());
    assert!(!list_flags.has_call());

    let prop_flags = vm.type_object(TypeId::PROPERTY).flags;
    assert!(prop_flags.has_get_descriptor());
    assert!(prop_flags.is_data_descriptor());
    assert!(!prop_flags.has_call());

    for id in [
        TypeId::FUNCTION,
        TypeId::METHOD_DESCRIPTOR,
        TypeId::STATIC_METHOD,
    ] {
        let flags = vm.type_object(id).flags;
        assert!(flags.has_get_descriptor(), "{id:?}");
        assert!(!flags.is_data_descriptor(), "{id:?}");
        assert!(flags.has_call(), "{id:?}");
    }
    assert!(
        vm.type_object(TypeId::CLASS_METHOD)
            .flags
            .has_get_descriptor()
    );
    assert!(!vm.type_object(TypeId::CLASS_METHOD).flags.has_call());
    for id in [TypeId::BUILT_IN_FUNCTION, TypeId::BUILT_IN_METHOD] {
        assert!(!vm.type_object(id).flags.has_get_descriptor());
        assert!(vm.type_object(id).flags.has_call());
    }
    assert!(vm.type_object(TypeId::BUILT_IN_FUNCTION).flags.has_call());
    assert!(
        !vm.type_object(TypeId::BOUND_METHOD)
            .flags
            .has_get_descriptor()
    );
    assert!(vm.type_object(TypeId::BOUND_METHOD).flags.has_call());
    assert!(vm.type_object(TypeId::TYPE).flags.has_call());

    for raw in 0..u16::try_from(TypeId::BUILT_IN_COUNT).unwrap() {
        let id = TypeId(raw);
        let precomputed = vm.type_object(id).flags;
        vm.ensure_mro_filled(id).unwrap();
        assert_eq!(
            precomputed,
            vm.types.compute_flags(id),
            "built-in flags mismatch for {id:?}"
        );
    }
}

#[test]
fn type_flags_track_user_class_changes() {
    use crate::types::TypeFlags;

    let (mut vm, _) = new_vm(false);
    let base = class(&mut vm, "Base", TypeId::OBJECT, &[]);
    let child = class(&mut vm, "Child", base, &[]);
    let base_flags = vm.type_object(base).flags;
    assert!(base_flags.has_default_new());
    assert!(base_flags.has_default_init());
    assert!(base_flags.is_hashable());
    assert!(!base_flags.has_custom_getattribute());
    assert!(!base_flags.has_getattr());
    assert!(!base_flags.has_custom_setattr());
    assert!(!base_flags.has_custom_delattr());
    assert!(
        !base_flags.intersects(
            TypeFlags::IS_DATA_DESCRIPTOR
                .union(TypeFlags::HAS_GET_DESCRIPTOR)
                .union(TypeFlags::HAS_CALL)
        )
    );

    let stub = method(&vm, native!("stub", ANY, |_, _| Ok(Value::NONE)));
    for (special, flag) in [
        (Special::GetAttribute, TypeFlags::HAS_CUSTOM_GETATTRIBUTE),
        (Special::GetAttr, TypeFlags::HAS_GETATTR),
        (Special::SetAttr, TypeFlags::HAS_CUSTOM_SETATTR),
        (Special::DelAttr, TypeFlags::HAS_CUSTOM_DELATTR),
        (Special::Get, TypeFlags::HAS_GET_DESCRIPTOR),
        (Special::Set, TypeFlags::IS_DATA_DESCRIPTOR),
        (Special::Delete, TypeFlags::IS_DATA_DESCRIPTOR),
        (Special::Call, TypeFlags::HAS_CALL),
    ] {
        vm.set_class_attribute(base, special.symbol(), stub)
            .unwrap();
        assert!(vm.type_object(base).flags.contains(flag), "{special:?}");
        assert!(vm.type_object(child).flags.contains(flag), "{special:?}");
        vm.remove_class_attribute(base, special.symbol()).unwrap();
        assert!(!vm.type_object(base).flags.contains(flag), "{special:?}");
        assert!(!vm.type_object(child).flags.contains(flag), "{special:?}");
    }

    // Overriding `__new__`, `__init__` or disabling `__hash__` updates flags on subclasses.
    vm.set_class_attribute(base, Special::New.symbol(), stub)
        .unwrap();
    vm.set_class_attribute(base, Special::Init.symbol(), stub)
        .unwrap();
    vm.set_class_attribute(base, Special::Hash.symbol(), Value::NONE)
        .unwrap();
    let child_flags = vm.type_object(child).flags;
    assert!(!child_flags.has_default_new());
    assert!(!child_flags.has_default_init());
    assert!(!child_flags.is_hashable());

    vm.remove_class_attribute(base, Special::New.symbol())
        .unwrap();
    vm.remove_class_attribute(base, Special::Init.symbol())
        .unwrap();
    vm.remove_class_attribute(base, Special::Hash.symbol())
        .unwrap();
    let child_flags = vm.type_object(child).flags;
    assert!(child_flags.has_default_new());
    assert!(child_flags.has_default_init());
    assert!(child_flags.is_hashable());
}

#[test]
fn descriptor_and_class_flags_survive_recomputation() {
    let (mut vm, _) = new_vm(false);
    let base = class(&mut vm, "Base", TypeId::OBJECT, &[]);
    let child = class(&mut vm, "Child", base, &[]);
    let stub = method(&vm, native!("stub", ANY, |_, _| Ok(Value::NONE)));

    assert!(!vm.type_object(base).flags.has_data_descriptor_attr());
    assert!(!vm.type_object(child).flags.has_data_descriptor_attr());
    let prop_type = vm.type_value(TypeId::PROPERTY);
    let prop = vm.call(prop_type, &[stub]).unwrap();
    let x = vm.intern("x").unwrap();
    vm.set_class_attribute(base, x, prop).unwrap();
    assert!(vm.type_object(base).flags.has_data_descriptor_attr());
    assert!(vm.type_object(child).flags.has_data_descriptor_attr());
    vm.set_class_attribute(base, Special::Repr.symbol(), stub)
        .unwrap();
    assert!(vm.type_object(base).flags.has_data_descriptor_attr());
    assert!(vm.type_object(child).flags.has_data_descriptor_attr());
    vm.remove_class_attribute(base, Special::Repr.symbol())
        .unwrap();
    assert!(vm.type_object(base).flags.has_data_descriptor_attr());
    assert!(vm.type_object(child).flags.has_data_descriptor_attr());
    vm.remove_class_attribute(base, x).unwrap();
    assert!(!vm.type_object(base).flags.has_data_descriptor_attr());
    assert!(!vm.type_object(child).flags.has_data_descriptor_attr());

    vm.set_class_attribute(base, Special::GetAttribute.symbol(), stub)
        .unwrap();
    assert!(vm.type_object(base).flags.has_custom_class());
    assert!(vm.type_object(child).flags.has_custom_class());
    vm.set_class_attribute(base, Special::Repr.symbol(), stub)
        .unwrap();
    assert!(vm.type_object(base).flags.has_custom_class());
    assert!(vm.type_object(child).flags.has_custom_class());
    vm.remove_class_attribute(base, Special::Repr.symbol())
        .unwrap();
    vm.remove_class_attribute(base, Special::GetAttribute.symbol())
        .unwrap();
    assert!(!vm.type_object(base).flags.has_custom_class());
    assert!(!vm.type_object(child).flags.has_custom_class());
}
