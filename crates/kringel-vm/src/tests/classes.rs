//! Types and creating objects. The messages come from `CPython` 3.12.

use super::*;
use crate::native::Keywords;
use crate::types::{PropertySpec, Special, TypeSpec, methods};

fn type_error(message: &str) -> String {
    format!("TypeError: {message}")
}

#[test]
fn built_in_types_know_their_bases() {
    let (vm, _) = new_vm(false);
    for (id, name, mro) in [
        (TypeId::OBJECT, "object", vec![TypeId::OBJECT]),
        (TypeId::INT, "int", vec![TypeId::INT, TypeId::OBJECT]),
        (
            TypeId::BOOL,
            "bool",
            vec![TypeId::BOOL, TypeId::INT, TypeId::OBJECT],
        ),
        (
            TypeId::MAPPING_PROXY,
            "mappingproxy",
            vec![TypeId::MAPPING_PROXY, TypeId::OBJECT],
        ),
    ] {
        let object = vm.type_object(id);
        assert_eq!(object.name, name);
        assert_eq!(object.mro.as_ref(), mro.as_slice());
        assert_eq!(object.layout, id);
        assert_eq!(object.bases.first(), mro.get(1));
        assert_eq!(vm.type_of(vm.type_value(id)), TypeId::TYPE);
    }
    assert!(vm.type_object(TypeId::INT).can_be_base);
    assert!(!vm.type_object(TypeId::BOOL).can_be_base);
    assert!(vm.is_instance(Value::TRUE, TypeId::INT));
    assert!(!vm.is_instance(int(1), TypeId::BOOL));
    // An id of another engine is harmless.
    let unknown = vm.type_object(TypeId(u16::MAX));
    assert_eq!(unknown.name, "");
    assert_eq!(unknown.mro.as_ref(), &[]);
}

#[test]
fn a_class_without_init_takes_no_arguments() {
    let (mut vm, _) = new_vm(true);
    let id = class(&mut vm, "P", TypeId::OBJECT, &[]);
    let class = vm.type_value(id);
    let object = vm.call(class, &[]).unwrap();
    assert_eq!(vm.type_of(object), id);
    let result = vm.call(class, &[int(1)]);
    assert_eq!(show(&mut vm, result), type_error("P() takes no arguments"));
    let plain = vm.type_value(TypeId::OBJECT);
    let object = vm.call(plain, &[]).unwrap();
    assert_eq!(vm.type_of(object), TypeId::OBJECT);
    let result = vm.call(plain, &[int(1)]);
    assert_eq!(
        show(&mut vm, result),
        type_error("object() takes no arguments")
    );
    let iterator = vm.type_value(TypeId::LIST_ITERATOR);
    let result = vm.call(iterator, &[]);
    let expected = type_error("cannot create 'list_iterator' instances");
    assert_eq!(show(&mut vm, result), expected);
    assert_at_rest(&vm);
}

/// Stores its argument as `x`.
fn store(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let (itself, value) = (args.required(vm, 0), args.required(vm, 1));
    let name = vm.intern("x").unwrap();
    vm.set_attr(itself, name, value)?;
    Ok(Value::NONE)
}

#[test]
fn init_gets_the_new_object_and_the_arguments() {
    let (mut vm, _) = new_vm(true);
    let init = native!(
        "__init__",
        Parameters::positional(&["self", "x"]).positional_only(1),
        store
    );
    let init = method(&vm, init);
    let id = class(&mut vm, "P", TypeId::OBJECT, &[("__init__", init)]);
    let class = vm.type_value(id);
    let argument = text(&vm, "text");
    let object = vm.call(class, &[argument]).unwrap();
    let name = vm.intern("x").unwrap();
    let value = vm.get_attr(object, name);
    assert_eq!(show(&mut vm, value), "'text'");

    let wrong = native!("__init__", ANY, |_, _| Ok(int(1)));
    let wrong = method(&vm, wrong);
    let init = vm.intern("__init__").unwrap();
    vm.set_class_attribute(id, init, wrong).unwrap();
    let result = vm.call(class, &[]);
    let expected = type_error("__init__() should return None, not 'int'");
    assert_eq!(show(&mut vm, result), expected);
    assert_at_rest(&vm);
}

#[test]
fn new_and_init_both_get_the_arguments() {
    let (mut vm, output) = new_vm(true);
    let new = native!("__new__", ANY, |vm, args| {
        let class = args.rest(vm, 0).unwrap();
        let given = args.rest_len();
        log(vm, &format!("new {given} "));
        if args.rest(vm, 1) == Some(int(0)) {
            return Ok(int(0));
        }
        let plain = vm.type_value(TypeId::OBJECT);
        let name = vm.intern("__new__").unwrap();
        let create = vm.get_attr(plain, name)?;
        vm.call(create, &[class])
    });
    let init = native!("__init__", ANY, |vm, args| {
        let given = args.rest_len();
        log(vm, &format!("init {given} "));
        Ok(Value::NONE)
    });
    let (new, init) = (function(&vm, new), method(&vm, init));
    let id = class(
        &mut vm,
        "P",
        TypeId::OBJECT,
        &[("__new__", new), ("__init__", init)],
    );
    let class = vm.type_value(id);
    let object = vm.call(class, &[int(1), int(2)]).unwrap();
    assert_eq!(vm.type_of(object), id);
    assert_eq!(output.take(), "new 3 init 3 ");
    // Another object is not initialized.
    assert_eq!(vm.call(class, &[int(0)]), Ok(int(0)));
    assert_eq!(output.take(), "new 2 ");
    assert_at_rest(&vm);
}

#[test]
fn constructors_check_their_class() {
    let (mut vm, _) = new_vm(true);
    let name = vm.intern("__new__").unwrap();
    let boolean = vm.type_value(TypeId::BOOL);
    let integer = vm.type_value(TypeId::INT);
    let new = vm.get_attr(boolean, name).unwrap();
    assert_eq!(vm.call(new, &[boolean, int(3)]), Ok(Value::TRUE));
    for (arguments, expected) in [
        (vec![], "bool.__new__(): not enough arguments"),
        (
            vec![int(1)],
            "bool.__new__(X): X is not a type object (int)",
        ),
        (
            vec![integer],
            "bool.__new__(int): int is not a subtype of bool",
        ),
        (
            vec![boolean, int(1), int(2)],
            "bool expected at most 1 argument, got 2",
        ),
    ] {
        let result = vm.call(new, &arguments);
        assert_eq!(show(&mut vm, result), type_error(expected));
    }
    let plain = vm.type_value(TypeId::OBJECT);
    let new = vm.get_attr(plain, name).unwrap();
    let result = vm.call(new, &[integer]);
    let expected = type_error("object.__new__(int) is not safe, use int.__new__()");
    assert_eq!(show(&mut vm, result), expected);
}

#[test]
fn constructor_without_arguments_does_not_read_freed_register() {
    let (mut vm, _) = new_vm(false);
    // Leave three new lists in registers above `stack_end()` and collect them.
    let sink = function(&vm, native!("sink", ANY, |_, _| Ok(Value::NONE)));
    let items = [
        list(&vm, vec![int(1)]),
        list(&vm, vec![int(2)]),
        list(&vm, vec![int(3)]),
    ];
    assert_eq!(vm.call(sink, &items), Ok(Value::NONE));
    vm.collect();
    for (id, expected) in [
        (TypeId::BOOL, "bool.__new__(): not enough arguments"),
        (TypeId::OBJECT, "object.__new__(): not enough arguments"),
    ] {
        let class = vm.type_value(id);
        let new = vm.get_attr(class, Special::New.symbol()).unwrap();
        let result = vm.call(new, &[]);
        assert_eq!(show(&mut vm, result), type_error(expected));
    }
    for (id, expected) in [
        (
            TypeId::OBJECT,
            "descriptor '__init__' of 'object' object needs an argument",
        ),
        (
            TypeId::LIST,
            "descriptor '__init__' of 'list' object needs an argument",
        ),
    ] {
        let class = vm.type_value(id);
        let init = vm.get_attr(class, Special::Init.symbol()).unwrap();
        let result = vm.call(init, &[]);
        assert_eq!(show(&mut vm, result), type_error(expected));
    }
    assert_at_rest(&vm);
}

#[test]
fn type_returns_the_class_of_an_object() {
    let (mut vm, _) = new_vm(true);
    let of_types = vm.type_value(TypeId::TYPE);
    let integer = vm.type_value(TypeId::INT);
    assert_eq!(vm.call(of_types, &[int(5)]), Ok(integer));
    assert_eq!(vm.call(of_types, &[integer]), Ok(of_types));
    let result = vm.call(of_types, &[]);
    assert_eq!(
        show(&mut vm, result),
        type_error("type() takes 1 or 3 arguments")
    );
    // This is what `super().__call__(...)` in a metaclass uses.
    let name = vm.intern("__call__").unwrap();
    let call = vm
        .lookup_type(TypeId::TYPE, name)
        .unwrap()
        .into_option()
        .unwrap();
    let boolean = vm.type_value(TypeId::BOOL);
    assert_eq!(vm.call(call, &[boolean, int(3)]), Ok(Value::TRUE));
}

#[allow(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "this runs in a constant"
)]
const FIRST_NEW_ID: TypeId = TypeId(TypeId::BUILT_IN_COUNT as u16);

/// A type of its own for this test, like the documentation describes it.
static CELSIUS: TypeSpec = TypeSpec {
    id: FIRST_NEW_ID,
    name: "celsius",
    base: Some(TypeId::OBJECT),
    methods: &[
        &NativeSpec::new("double", Parameters::SELF, |vm, args| {
            let degrees = degrees(vm, args)?;
            vm.binary(crate::types::Operator::Mul, degrees, int(2))
        }),
        &NativeSpec::new("__len__", Parameters::SELF, degrees),
    ],
    static_methods: &[NativeSpec::new("freezing", Parameters::NONE, |_, _| {
        Ok(int(0))
    })],
    class_methods: &[NativeSpec::new(
        "name",
        Parameters::positional(&["cls"]),
        |vm, args| {
            let class = args.class(vm, CELSIUS.id)?;
            vm.heap.alloc_str(&vm.type_object(class).name)
        },
    )],
    properties: &[PropertySpec::new("degrees", degrees, Some(set_degrees))],
    new: None,
    can_be_base: true,
    hashable: false,
    missing: "",
};

fn degrees(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let items = &vm.object::<List>(args.receiver(vm))?.items;
    Ok(items.first().copied().unwrap_or(Value::NONE))
}

fn set_degrees(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let value = args.required(vm, 1);
    vm.object_mut::<List>(args.receiver(vm))?.items = vec![value];
    Ok(Value::NONE)
}

#[test]
fn a_type_specification_becomes_a_type() {
    let (mut vm, _) = new_vm(true);
    vm.add_test_type(&CELSIUS);
    let items = List {
        items: vec![int(20)],
        is_sorting: false,
    };
    let warm = vm.heap.alloc_with_type(items, CELSIUS.id);
    let class = vm.type_value(CELSIUS.id);
    let names = ["double", "freezing", "name", "degrees"].map(|name| vm.intern(name).unwrap());
    let [double, freezing, name, degrees] = names;
    for object in [warm, class] {
        let function = vm.get_attr(object, freezing).unwrap();
        assert_eq!(vm.call(function, &[]), Ok(int(0)));
        let function = vm.get_attr(object, name).unwrap();
        let result = vm.call(function, &[]);
        assert_eq!(show(&mut vm, result), "'celsius'");
    }
    let function = vm.get_attr(warm, double).unwrap();
    assert_eq!(vm.call(function, &[]), Ok(int(40)));
    let function = vm.get_attr(class, double).unwrap();
    assert_eq!(vm.call(function, &[warm]), Ok(int(40)));
    let result = vm.call(function, &[int(1)]);
    let expected = "descriptor 'double' for 'celsius' objects doesn't apply to a 'int' object";
    assert_eq!(show(&mut vm, result), type_error(expected));

    assert_eq!(vm.len(warm), Ok(20));
    assert_eq!(vm.get_attr(warm, degrees), Ok(int(20)));
    assert_eq!(vm.set_attr(warm, degrees, int(5)), Ok(()));
    assert_eq!(vm.get_attr(warm, degrees), Ok(int(5)));
    assert!(vm.hash(warm).is_err());
}

/// The table of `protocol.rs` and the lists of the types must fit together.
#[test]
fn every_listed_method_belongs_to_its_type() {
    let (mut vm, _) = new_vm(false);
    let values = [
        Value::NONE,
        Value::ELLIPSIS,
        Value::NOT_IMPLEMENTED,
        Value::TRUE,
        int(1),
        text(&vm, "a"),
        list(&vm, vec![]),
        vm.heap.alloc_tuple(&[]).unwrap(),
    ];
    let shared = [
        &methods::LEN,
        &methods::ITER,
        &methods::REPR,
        &methods::GET_ITEM,
        &methods::NEG,
    ];
    for value in values {
        let id = vm.type_of(value);
        vm.ensure_mro_filled(id).unwrap();
        for &method in &shared {
            let name = vm.intern(method.name).unwrap();
            let Some(function) = vm.type_object(id).attributes.get(name) else {
                continue;
            };
            let mut arguments = vec![value];
            arguments.resize(method.parameters.positional.len(), int(0));
            let result = vm.call(function, &arguments);
            let result = show(&mut vm, result);
            assert!(
                !result.contains("this special method"),
                "{} of {id:?}",
                method.name
            );
        }
    }
}

#[test]
fn built_in_types_fill_lazily_and_preserve_identity_order_and_subclasses() {
    let (mut vm, _) = new_vm(true);
    // Built-in types start unfilled, with only named globals on the heap.
    assert!(!vm.type_object(TypeId::OBJECT).filled);
    assert!(!vm.type_object(TypeId::LIST).filled);
    assert!(
        vm.type_object(TypeId::OBJECT)
            .subclasses
            .contains(&TypeId::LIST)
    );
    assert_eq!(vm.type_object(TypeId::INT).subclasses, vec![TypeId::BOOL]);
    // Each built-in function is an object, and most of them need one more for their name.
    let startup_objects = vm.heap.live_objects();
    assert!(
        startup_objects < 120,
        "expected lazy startup, got {startup_objects} live objects"
    );

    // Calling a built-in constructor like `range(3)` does not fill `range`'s method table.
    let range_type = vm.type_value(TypeId::RANGE);
    let _ = vm.call(range_type, &[int(3)]).unwrap();
    assert!(!vm.type_object(TypeId::RANGE).filled);

    // Filling `object` first must never shadow an unfilled subclass's own `__repr__`.
    let object_class = vm.type_value(TypeId::OBJECT);
    let list_class = vm.type_value(TypeId::LIST);
    let repr = Special::Repr.symbol();
    let object_repr = vm.get_attr(object_class, repr).unwrap();
    assert!(vm.type_object(TypeId::OBJECT).filled);
    assert!(!vm.type_object(TypeId::LIST).filled);
    let list_repr = vm.get_attr(list_class, repr).unwrap();
    assert!(vm.type_object(TypeId::LIST).filled);
    assert_ne!(list_repr, object_repr);

    // `list.append is list.append` stays true across lookups and collections.
    let append = vm.intern("append").unwrap();
    let first = vm.get_attr(list_class, append).unwrap();
    vm.collect();
    let second = vm.get_attr(list_class, append).unwrap();
    assert_eq!(first, second);

    // Built-in attributes keep their exact `TypeSpec` declaration order.
    let names: Vec<_> = vm
        .type_object(TypeId::LIST)
        .attributes
        .iter()
        .map(|(symbol, _)| vm.symbol_name(symbol).to_owned())
        .collect();
    let expected_prefix: Vec<_> = crate::types::list::TYPE
        .methods
        .iter()
        .map(|spec| spec.name.to_owned())
        .collect();
    assert_eq!(&names[..expected_prefix.len()], expected_prefix.as_slice());
    assert_eq!(names.last().map(String::as_str), Some("__hash__"));
}

/// The body of a class can delete `__classcell__`. Then only the interpreter knows its value.
#[test]
fn the_cell_of_a_class_body_stays_alive() {
    let (mut vm, _) = new_vm(true);
    let cell = text(&vm, "a text of its own");
    vm.interpreter.replace_class_cell(cell);
    vm.collect();
    let cell = vm.interpreter.replace_class_cell(Value::UNSET);
    assert_eq!(show(&mut vm, Ok(cell)), "'a text of its own'");
}

/// Renames the property in the global `old`, and allows a collection like a Python function.
fn rename_old(vm: &mut Vm, _: Args) -> Result<Value, Raised> {
    let old = vm.intern("old").unwrap();
    let old = vm.interpreter.global(old);
    let name = text(vm, "the new name");
    vm.name_property(old, name)?;
    vm.maybe_collect();
    Ok(Value::NONE)
}

/// `property.setter` creates a new object, and its `__init__` can change the old one.
#[test]
fn a_changed_property_gets_the_name_that_the_old_one_has_afterwards() {
    let (mut vm, _) = new_vm(true);
    let init = method(&vm, native!("__init__", ANY, rename_old));
    let id = class(&mut vm, "P", TypeId::PROPERTY, &[("__init__", init)]);
    let new = vm.intern("__new__").unwrap();
    let new = vm.get_attr(vm.type_value(id), new).unwrap();
    let old = vm.call(new, &[vm.type_value(id)]).unwrap();
    let name = text(&vm, "the old name");
    vm.name_property(old, name).unwrap();
    let global = vm.intern("old").unwrap();
    vm.interpreter.set_global(global, old).unwrap();
    let setter = vm.intern("setter").unwrap();
    let setter = vm.get_attr(old, setter).unwrap();
    let changed = vm
        .call_values(setter, None, &[Value::NONE], Keywords::None)
        .unwrap();
    let object = text(&vm, "x");
    let result = vm.read_property(changed, object);
    assert_eq!(
        show(&mut vm, result),
        "AttributeError: property 'the new name' of 'str' object has no getter"
    );
    assert_at_rest(&vm);
}
