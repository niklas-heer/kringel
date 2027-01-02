//! Reading and changing attributes. The messages come from `CPython` 3.12.

use super::*;
use crate::heap::{ClassMethod, Property, StaticMethod};

fn describe(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let mut parts = Vec::new();
    for index in 0..args.rest_len() {
        parts.push(vm.type_name(args.rest(vm, index).unwrap()).to_owned());
    }
    vm.heap.alloc_str(&parts.join(" "))
}

fn attribute_error(message: &str) -> String {
    format!("AttributeError: {message}")
}

fn done(result: Result<(), Raised>) -> Result<Value, Raised> {
    result.map(|()| Value::NONE)
}

#[test]
fn an_instance_has_attributes_of_its_own() {
    let (mut vm, _) = new_vm(true);
    let object = object(&mut vm, &[("shared", int(1))]);
    let [shared, own] = ["shared", "own"].map(|name| vm.intern(name).unwrap());
    assert_eq!(vm.get_attr(object, shared), Ok(int(1)));
    assert_eq!(vm.find_attr(object, own), Ok(None));
    vm.set_attr(object, shared, int(2)).unwrap();
    vm.set_attr(object, own, int(3)).unwrap();
    assert_eq!(vm.get_attr(object, shared), Ok(int(2)));
    assert_eq!(vm.get_attr(object, own), Ok(int(3)));
    vm.delete_attr(object, shared).unwrap();
    assert_eq!(vm.get_attr(object, shared), Ok(int(1)));
    let result = done(vm.delete_attr(object, shared));
    let expected = attribute_error("'C' object has no attribute 'shared'");
    assert_eq!(show(&mut vm, result), expected);
}

#[test]
fn functions_become_methods() {
    let (mut vm, _) = new_vm(true);
    let code = native!("f", ANY, describe);
    let function = function(&vm, code);
    let method = method(&vm, code);
    let class_method = vm.heap.alloc(ClassMethod { function });
    let static_method = vm.heap.alloc(StaticMethod { function });
    let object = object(
        &mut vm,
        &[
            ("method", method),
            ("class_method", class_method),
            ("static_method", static_method),
            // Unlike a function of Python, a built-in one never becomes a method.
            ("function", function),
        ],
    );
    let class = vm.type_value(vm.type_of(object));
    for (name, of_object, of_class) in [
        ("method", "C int", "int"),
        ("class_method", "type int", "type int"),
        ("static_method", "int", "int"),
        ("function", "int", "int"),
    ] {
        let name = vm.intern(name).unwrap();
        for (value, expected) in [(object, of_object), (class, of_class)] {
            let function = vm.get_attr(value, name).unwrap();
            let result = vm.call(function, &[int(1)]);
            assert_eq!(show(&mut vm, result), format!("'{expected}'"));
        }
    }
    // Two reads create two methods, which are equal.
    let name = vm.intern("method").unwrap();
    let (first, second) = (vm.get_attr(object, name), vm.get_attr(object, name));
    assert_eq!(vm.equal(first.unwrap(), second.unwrap()), Ok(true));
}

/// Returns its object, or stores the value as `stored`.
fn access(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let object = args.rest(vm, 0).unwrap();
    let name = vm.intern("stored").unwrap();
    if let Some(value) = args.rest(vm, 1) {
        vm.set_attr(object, name, value)?;
        return Ok(Value::NONE);
    }
    Ok(vm.find_attr(object, name)?.unwrap_or(Value::NONE))
}

#[test]
fn properties() {
    let (mut vm, _) = new_vm(true);
    let access = native!("access", ANY, access);
    let function = function(&vm, access);
    let names = ["both", "readable", "writable"].map(|name| vm.intern(name).unwrap());
    let property = |vm: &mut Vm, getter, setter, name: &str| {
        let name = vm.heap.alloc_str(name).unwrap();
        vm.heap.alloc(Property {
            getter,
            setter,
            deleter: Value::UNSET,
            doc: Value::UNSET,
            name,
        })
    };
    let both = property(&mut vm, function, function, "both");
    let readable = property(&mut vm, function, Value::UNSET, "readable");
    let writable = property(&mut vm, Value::UNSET, function, "writable");
    let object = object(
        &mut vm,
        &[
            ("both", both),
            ("readable", readable),
            ("writable", writable),
        ],
    );
    let class = vm.type_value(vm.type_of(object));
    let [both_name, readable_name, writable_name] = names;
    assert_eq!(vm.get_attr(object, both_name), Ok(Value::NONE));
    assert_eq!(vm.set_attr(object, both_name, int(5)), Ok(()));
    assert_eq!(vm.get_attr(object, readable_name), Ok(int(5)));
    assert_eq!(vm.get_attr(class, both_name), Ok(both));
    for (result, expected) in [
        (
            done(vm.set_attr(object, readable_name, int(1))),
            "property 'readable' of 'C' object has no setter",
        ),
        (
            done(vm.delete_attr(object, readable_name)),
            "property 'readable' of 'C' object has no deleter",
        ),
        (
            vm.get_attr(object, writable_name),
            "property 'writable' of 'C' object has no getter",
        ),
    ] {
        assert_eq!(show(&mut vm, result), attribute_error(expected));
    }
}

#[test]
fn descriptors_of_a_program() {
    let (mut vm, _) = new_vm(true);
    let code = native!("__get__", ANY, describe);
    let describe = method(&vm, code);
    let nothing = method(&vm, native!("__set__", ANY, |_, _| Ok(Value::NONE)));
    let reading = object(&mut vm, &[("__get__", describe)]);
    let data = object(&mut vm, &[("__get__", describe), ("__set__", nothing)]);
    let writing = object(&mut vm, &[("__set__", nothing)]);
    let object = object(
        &mut vm,
        &[("reading", reading), ("data", data), ("writing", writing)],
    );
    let class = vm.type_value(vm.type_of(object));
    let names = ["reading", "data", "writing"].map(|name| vm.intern(name).unwrap());
    let [reading_name, data_name, writing_name] = names;
    let result = vm.get_attr(object, reading_name);
    assert_eq!(show(&mut vm, result), "'C C type'");
    let result = vm.get_attr(class, reading_name);
    assert_eq!(show(&mut vm, result), "'C NoneType type'");
    for name in names {
        vm.heap
            .set_attr(object, &mut vm.shapes, name, int(1))
            .unwrap();
    }
    // Only a descriptor that can also change the attribute wins over the instance.
    assert_eq!(vm.get_attr(object, reading_name), Ok(int(1)));
    let result = vm.get_attr(object, data_name);
    assert_eq!(show(&mut vm, result), "'C C type'");
    // This one says nothing about reading.
    assert_eq!(vm.get_attr(object, writing_name), Ok(int(1)));
    assert_eq!(vm.set_attr(object, writing_name, int(2)), Ok(()));
    assert_eq!(vm.get_attr(object, writing_name), Ok(int(1)));
    let result = done(vm.delete_attr(object, writing_name));
    assert_eq!(show(&mut vm, result), attribute_error("__delete__"));
}

#[test]
fn wrong_attributes_raise_the_errors_of_cpython() {
    let (mut vm, _) = new_vm(true);
    let items = list(&vm, vec![]);
    let integer = vm.type_value(TypeId::INT);
    let plain = vm.type_value(TypeId::OBJECT);
    let plain = vm.call(plain, &[]).unwrap();
    let id = class(&mut vm, "P", TypeId::OBJECT, &[]);
    let class = vm.type_value(id);
    let [foo, len] = ["foo", "__len__"].map(|name| vm.intern(name).unwrap());
    for (result, expected) in [
        (
            vm.get_attr(int(5), foo),
            "'int' object has no attribute 'foo'",
        ),
        (
            vm.get_attr(Value::NONE, foo),
            "'NoneType' object has no attribute 'foo'",
        ),
        (
            vm.get_attr(integer, foo),
            "type object 'int' has no attribute 'foo'",
        ),
        (
            vm.get_attr(class, foo),
            "type object 'P' has no attribute 'foo'",
        ),
        (
            done(vm.set_attr(int(5), foo, int(1))),
            "'int' object has no attribute 'foo'",
        ),
        (
            done(vm.set_attr(plain, foo, int(1))),
            "'object' object has no attribute 'foo'",
        ),
        (
            done(vm.delete_attr(class, foo)),
            "type object 'P' has no attribute 'foo'",
        ),
        (
            done(vm.set_attr(items, len, int(1))),
            "'list' object attribute '__len__' is read-only",
        ),
    ] {
        assert_eq!(show(&mut vm, result), attribute_error(expected));
    }
    for result in [
        done(vm.set_attr(integer, foo, int(1))),
        done(vm.delete_attr(integer, foo)),
    ] {
        let expected = "TypeError: cannot set 'foo' attribute of immutable type 'int'";
        assert_eq!(show(&mut vm, result), expected);
    }
    vm.set_attr(class, foo, int(1)).unwrap();
    assert_eq!(vm.get_attr(class, foo), Ok(int(1)));
    vm.delete_attr(class, foo).unwrap();
    assert_eq!(vm.find_attr(class, foo), Ok(None));
}

/// Replaces the docstring of the class in the global `class`, and allows a collection like a
/// Python function. Raises `AttributeError`.
fn replace_doc(vm: &mut Vm, _: Args) -> Result<Value, Raised> {
    let [class, doc] = ["class", "__doc__"].map(|name| vm.intern(name).unwrap());
    let class = vm.interpreter.global(class);
    let new = text(vm, "the new text");
    vm.set_attr(class, doc, new)?;
    vm.maybe_collect();
    Err(Raised::attribute_error("nope"))
}

/// A static method asks its function for the docstring first, and that can run any code.
#[test]
fn a_docstring_can_change_while_it_is_read() {
    let (mut vm, _) = new_vm(true);
    let get = method(&vm, native!("__getattribute__", ANY, replace_doc));
    let function = object(&mut vm, &[("__getattribute__", get)]);
    let old = text(&vm, "the old text");
    let id = class(&mut vm, "S", TypeId::STATIC_METHOD, &[("__doc__", old)]);
    let class = vm.type_value(id);
    let global = vm.intern("class").unwrap();
    vm.interpreter.set_global(global, class).unwrap();
    let doc = vm.intern("__doc__").unwrap();
    let method = vm.call(class, &[function]).unwrap();
    let result = vm.with_roots(&[method], |vm| vm.get_attr_in_registers(method, doc));
    assert_eq!(show(&mut vm, result), "'the new text'");
    assert_at_rest(&vm);
}
