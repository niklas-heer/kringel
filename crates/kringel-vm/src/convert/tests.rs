use std::collections::{BTreeMap, HashMap};

use super::*;
use crate::Engine;
use crate::types::list;

fn vm() -> Vm {
    Engine::builder().collect_always(true).build().0
}

fn convert<T: IntoPython, R: FromPython>(vm: &mut Vm, input: T) -> Result<R, ConvertError> {
    let value = encode(vm, input)?;
    vm.with_registers(1, &[value], |vm, _| decode(vm, value))
}

#[test]
fn integer_limits() {
    let vm = &mut vm();
    macro_rules! limits {
        ($($ty:ty),+) => {$(
            for number in [<$ty>::MIN, <$ty>::MAX] {
                assert_eq!(convert::<_, $ty>(vm, number).unwrap(), number);
            }
            for number in [num_bigint::BigInt::from(<$ty>::MIN) - 1, num_bigint::BigInt::from(<$ty>::MAX) + 1] {
                let value = vm.big_int(number);
                let error = vm.with_registers(1, &[value], |vm, _| decode::<$ty>(vm, value)).unwrap_err();
                assert!(matches!(error, ConvertError::Host(HostError::Conversion(e)) if e.is_overflow()));
            }
        )+};
    }
    limits!(
        i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize
    );
}

#[test]
fn floats_check_range_and_keep_special_values() {
    let vm = &mut vm();
    for x in [f32::MIN, f32::MAX, -0.0, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(convert::<_, f32>(vm, x).unwrap().to_bits(), x.to_bits());
    }
    assert!(convert::<_, f64>(vm, f64::NAN).unwrap().is_nan());
    assert_eq!(
        convert::<_, f64>(vm, f64::MAX).unwrap().to_bits(),
        f64::MAX.to_bits()
    );
    assert!(
        matches!(convert::<_, f32>(vm, f64::MAX), Err(ConvertError::Host(HostError::Conversion(e))) if e.is_overflow())
    );
}

#[test]
fn python_types_stay_distinct() {
    let vm = &mut vm();
    assert_eq!(encode(vm, false).unwrap(), Value::FALSE);
    assert_eq!(encode(vm, 1_u8).unwrap(), Value::from_i32(1));
    assert!(convert::<_, bool>(vm, true).unwrap());
    assert!(convert::<_, i32>(vm, true).is_err());
    assert!(convert::<_, bool>(vm, 0).is_err());
    assert!(convert::<_, i32>(vm, 1.0).is_err());
    assert!(convert::<_, f64>(vm, 1).is_err());
    let bytes = Bytes(vec![0, 0xff]);
    assert!(convert::<_, Vec<u8>>(vm, bytes.clone()).is_err());
    assert!(convert::<_, Bytes>(vm, bytes.0.clone()).is_err());
    assert_eq!(convert::<_, Bytes>(vm, bytes.clone()).unwrap(), bytes);
    assert_eq!(convert::<_, Vec<u8>>(vm, bytes.0.clone()).unwrap(), bytes.0);
    let text = "Grüße\0🐍e\u{301}";
    assert_eq!(convert::<_, String>(vm, text).unwrap(), text);
}

#[test]
fn outer_tuple_supplies_arguments_and_nested_tuples_are_values() {
    let vm = &mut vm();
    assert_eq!(arguments(vm, ()).unwrap(), []);
    assert_eq!(arguments(vm, ((),)).unwrap(), [Value::NONE]);
    assert!(convert::<_, ()>(vm, ()).is_ok());
    assert_eq!(
        convert::<_, EmptyTuple>(vm, EmptyTuple).unwrap(),
        EmptyTuple
    );
    assert!(convert::<_, ()>(vm, EmptyTuple).is_err());
    assert!(convert::<_, EmptyTuple>(vm, ()).is_err());
    assert!(convert::<_, (i32,)>(vm, (1, 2)).is_err());
    assert!(convert::<_, (i32,)>(vm, vec![1]).is_err());
    let args = arguments(vm, (EmptyTuple, ("one",), (2, 3), (4, 5, 6))).unwrap();
    vm.with_reserved_registers(args.len(), &args, |vm, _| {
        vm.can_collect(&args);
        assert_eq!(args.len(), 4);
        for (index, &value) in args.iter().enumerate() {
            assert_eq!(vm.tuple(value).unwrap().len(), index);
        }
        assert_eq!(decode::<(String,)>(vm, args[1]).unwrap().0, "one");
    })
    .unwrap();
}

#[test]
fn dictionaries_and_partial_containers_survive_collection() {
    type Row = (String, (i32, i32), bool, EmptyTuple);
    let vm = &mut vm();
    let data = BTreeMap::from([
        (
            "α",
            vec![
                ("a", (1, 2), true, EmptyTuple),
                ("b", (3, 4), false, EmptyTuple),
            ],
        ),
        ("β", vec![]),
    ]);
    let output: HashMap<String, Vec<Row>> = convert(vm, data).unwrap();
    assert_eq!(output["α"][1], ("b".to_owned(), (3, 4), false, EmptyTuple));
    assert_eq!(output["β"], []);
    let back: BTreeMap<String, Vec<Row>> = convert(vm, output).unwrap();
    assert_eq!(back["α"][0], ("a".to_owned(), (1, 2), true, EmptyTuple));
    assert!(vm.is_at_rest());
}

#[test]
fn duplicate_python_keys_and_raising_hashes() {
    let vm = &mut vm();
    let one: Handle = convert(vm, 1).unwrap();
    let yes: Handle = convert(vm, true).unwrap();
    let error = arguments(vm, (0, vec![([(one, "a"), (yes, "b")],)])).unwrap_err();
    assert!(
        matches!(error, ConvertError::Host(HostError::Conversion(e)) if e.path() == "arguments[1][0][0][1].key" && e.message().contains("duplicate"))
    );
    let error = encode(vm, BTreeMap::from([(vec![1], "x")])).unwrap_err();
    assert!(
        matches!(error, ConvertError::Raised(e) if vm.is_error(&e, crate::ErrorKind::TypeError))
    );
    assert!(vm.is_at_rest());
}

#[test]
fn nested_failure_reports_the_element_and_drops_partial_handles() {
    let vm = &mut vm();
    let input = BTreeMap::from([("names", vec![("first", 1), ("second", 256)])]);
    let error = convert::<_, BTreeMap<String, Vec<(Handle, u8)>>>(vm, input).unwrap_err();
    let ConvertError::Host(HostError::Conversion(error)) = error else {
        panic!()
    };
    assert!(error.is_overflow());
    assert_eq!(error.path(), "[0].value[1][1]");
    assert!(error.to_string().contains("u8"));
    assert_eq!(
        vm.interpreter
            .handles
            .live(&mut vm.interpreter.memory)
            .count(),
        0
    );
    assert!(vm.is_at_rest());
    assert_eq!(convert::<_, u8>(vm, 42).unwrap(), 42);
}

#[test]
fn foreign_handles_fail_even_inside_an_argument() {
    let other: Handle = convert(&mut vm(), "foreign").unwrap();
    let vm = &mut vm();
    let local: Handle = convert(vm, "local").unwrap();
    let error = arguments(vm, ("first", vec![(local.clone(),), (other,)])).unwrap_err();
    assert!(matches!(
        error,
        ConvertError::Host(HostError::InvalidHandle)
    ));
    assert!(vm.is_at_rest());
    assert_eq!(convert::<_, String>(vm, &local).unwrap(), "local");
}

#[test]
fn handles_preserve_a_recursive_list() {
    let vm = &mut vm();
    let cycle = list::new(vm, Vec::new());
    list::append(vm, cycle, cycle).unwrap();
    let handle = vm
        .with_reserved_registers(1, &[cycle], |vm, _| {
            assert!(decode::<Vec<Vec<i32>>>(vm, cycle).is_err());
            decode::<Vec<Handle>>(vm, cycle).unwrap().pop().unwrap()
        })
        .unwrap();
    vm.can_collect(&[cycle]);
    assert_eq!(encode(vm, handle).unwrap(), cycle);
}

#[test]
fn separate_python_keys_cannot_overwrite_one_rust_key() {
    use crate::heap::TypeId;
    use crate::types::{NameTable, NewClass};

    // A str subclass with identity comparison has two keys with the same text.
    let vm = &mut vm();
    vm.reset();
    let mut attributes = NameTable::new();
    for name in ["__hash__", "__eq__"] {
        let method = vm
            .get_attr_str(vm.type_value(TypeId::OBJECT), name)
            .unwrap();
        attributes.set(vm.intern(name).unwrap(), method).unwrap();
    }
    let id = vm
        .add_class(NewClass {
            name: "Key".to_owned(),
            bases: vec![TypeId::STR],
            mro: vm.type_object(TypeId::STR).mro.to_vec(),
            metaclass: TypeId::TYPE,
            attributes,
        })
        .unwrap();
    let mut key = || {
        let value = vm.alloc_str_as("name", id).unwrap();
        vm.with_registers(1, &[value], |vm, _| decode::<Handle>(vm, value))
            .unwrap()
    };
    let input = [(key(), 1), (key(), 2)];
    let dict = encode(vm, input).unwrap();
    let error = vm
        .with_registers(1, &[dict], |vm, _| decode::<HashMap<String, i32>>(vm, dict))
        .unwrap_err();
    assert!(
        matches!(error, ConvertError::Host(HostError::Conversion(e)) if e.path() == "[1].key" && e.message().contains("duplicate"))
    );
}
