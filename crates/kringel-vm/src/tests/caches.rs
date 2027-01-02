//! What instructions remember about attributes. `tests/cases/attribute_caches.py` has more
//! events. These tests look at the entries themselves, and Miri can run them.

use kringel_bytecode::{Function, Instruction, Op, Program};

use super::{ANY, class, function, instance, int, list, log, method, native, new_vm, show};
use crate::error::Raised;
use crate::heap::{List, Property, TypeId};
use crate::interpreter::CacheKind;
use crate::interpreter::programs::{Output, abc, function as code, module, wide};
use crate::native::Parameters;
use crate::types::shape::Symbol;
use crate::types::testing::Random;
use crate::types::{NameTable, NewClass};
use crate::value::Value;
use crate::vm::Vm;

const SELF: Parameters = Parameters::positional(&["self"]);

/// An engine with one instruction of each kind, which all use the attribute `a`.
struct Engine {
    vm: Vm,
    output: Output,
    /// `lambda x: x.a`
    read: Value,
    /// `def write(x, value): x.a = value; return value`
    write: Value,
    /// `lambda x: x.a()`
    call: Value,
    /// A collection keeps what is in this list.
    kept: Value,
    a: Symbol,
}

fn with_site(name: &str, parameters: u16, instructions: Vec<Instruction>) -> Function {
    let locals = ["x", "value"];
    Function {
        sites: vec![0],
        ..code(
            name,
            parameters,
            &locals[..usize::from(parameters)],
            3,
            instructions,
        )
    }
}

impl Engine {
    fn new() -> Self {
        let (mut vm, output) = new_vm(false);
        let read = vec![abc(Op::GetAttr, 2, 0, 0), abc(Op::Return, 2, 0, 0)];
        let write = vec![abc(Op::SetAttr, 0, 1, 0), abc(Op::Return, 1, 0, 0)];
        let call = vec![
            abc(Op::LoadMethod, 1, 0, 0),
            abc(Op::CallMethod, 1, 1, 0),
            abc(Op::Return, 1, 0, 0),
        ];
        let mut main = Vec::new();
        for index in 0..3_i32 {
            main.push(wide(Op::MakeFunction, 0, index.strict_add(1)));
            main.push(wide(Op::StoreGlobal, 0, index));
        }
        main.push(abc(Op::Return, 0, 0, 0));
        let globals = ["read", "write", "call"];
        let program = Program {
            file_name: "app.py".to_owned(),
            globals: globals.map(str::to_owned).to_vec(),
            names: vec!["a".to_owned()],
            constants: vec![],
            functions: vec![
                module(1, main),
                with_site("read", 1, read),
                with_site("write", 2, write),
                with_site("call", 1, call),
            ],
        };
        let program = kringel_bytecode::load(&program.to_bytes()).unwrap();
        vm.run(&program).unwrap();
        let [read, write, call] = globals.map(|name| {
            let name = vm.intern(name).unwrap();
            vm.interpreter.global(name)
        });
        let kept = list(&vm, Vec::new());
        class(&mut vm, "Kept", TypeId::OBJECT, &[("objects", kept)]);
        let a = vm.intern("a").unwrap();
        Self {
            vm,
            output,
            read,
            write,
            call,
            kept,
            a,
        }
    }

    fn keep(&mut self, value: Value) -> Value {
        let kept = self.vm.object_mut::<List>(self.kept).unwrap();
        kept.items.push(value);
        value
    }

    fn class(&mut self, base: TypeId, attributes: &[(&str, Value)]) -> TypeId {
        class(&mut self.vm, "C", base, attributes)
    }

    fn instance(&mut self, class: TypeId) -> Value {
        let object = instance(&self.vm, class);
        self.keep(object)
    }

    fn read(&mut self, object: Value) -> Result<Value, Raised> {
        self.vm.call(self.read, &[object])
    }

    fn write(&mut self, object: Value, value: Value) -> Result<Value, Raised> {
        self.vm.call(self.write, &[object, value])
    }

    fn call(&mut self, object: Value) -> Result<Value, Raised> {
        self.vm.call(self.call, &[object])
    }

    fn set(&mut self, object: Value, name: &str, value: Value) {
        let name = self.vm.intern(name).unwrap();
        self.vm.set_attr(object, name, value).unwrap();
    }

    fn set_in_class(&mut self, class: TypeId, name: &str, value: Value) {
        let name = self.vm.intern(name).unwrap();
        self.vm.set_class_attribute(class, name, value).unwrap();
    }

    fn remove_from_class(&mut self, class: TypeId, name: &str) {
        let name = self.vm.intern(name).unwrap();
        self.vm.remove_class_attribute(class, name).unwrap();
    }

    /// Checks the entry of an instruction for an object.
    #[track_caller]
    fn expect(&self, function: Value, object: Value, expected: Option<(&str, u8)>) {
        let found = self.vm.remembered(function, object);
        let expected = expected.map(|(kind, slot)| (kind.to_owned(), slot));
        assert_eq!(found, expected);
    }
}

/// A property that prints when it is used.
fn property(vm: &Vm) -> Value {
    let get = native!("get", SELF, |vm, _| {
        log(vm, "get ");
        Ok(int(-1))
    });
    let set = native!("set", ANY, |vm, _| {
        log(vm, "set ");
        Ok(Value::NONE)
    });
    vm.heap.alloc(Property {
        getter: function(vm, get),
        setter: function(vm, set),
        deleter: Value::UNSET,
        doc: Value::UNSET,
        name: Value::UNSET,
    })
}

fn returns(vm: &Vm, number: i64) -> Value {
    method(
        vm,
        match number {
            1 => native!("one", SELF, |_, _| Ok(int(1))),
            2 => native!("two", SELF, |_, _| Ok(int(2))),
            _ => native!("three", SELF, |_, _| Ok(int(3))),
        },
    )
}

#[test]
fn reading_remembers_the_place() {
    let mut e = Engine::new();
    let id = e.class(TypeId::OBJECT, &[]);
    let (x, y) = (e.instance(id), e.instance(id));
    for (object, other) in [(x, 10), (y, 20)] {
        e.set(object, "b", int(other));
        e.set(object, "a", int(other + 1));
    }
    e.expect(e.read, x, None);
    assert_eq!(e.read(x), Ok(int(11)));
    e.expect(e.read, x, Some(("Inline", 1)));
    e.expect(e.read, y, Some(("Inline", 1)));
    assert_eq!(e.read(y), Ok(int(21)));

    // Without `b`, `a` is at another position.
    let b = e.vm.intern("b").unwrap();
    e.vm.delete_attr(x, b).unwrap();
    e.expect(e.read, x, None);
    assert_eq!(e.read(x), Ok(int(11)));
    e.expect(e.read, x, Some(("Inline", 0)));
    e.expect(e.read, y, None);
    assert_eq!(e.read(y), Ok(int(21)));
}

#[test]
fn writing_remembers_the_place_and_the_new_shape() {
    let mut e = Engine::new();
    let id = e.class(TypeId::OBJECT, &[]);
    let (x, y) = (e.instance(id), e.instance(id));
    assert_eq!(e.write(x, int(1)), Ok(int(1)));
    e.expect(e.write, x, None);
    e.expect(e.write, y, Some(("InlineAddition", 0)));
    assert_eq!(e.write(y, int(2)), Ok(int(2)));
    assert_eq!(e.vm.heap.shape(x), e.vm.heap.shape(y));
    assert_eq!(e.write(y, int(3)), Ok(int(3)));
    e.expect(e.write, y, Some(("Inline", 0)));
    assert_eq!(e.write(x, int(4)), Ok(int(4)));
    assert_eq!((e.read(x), e.read(y)), (Ok(int(4)), Ok(int(3))));
    // The object also knows how many attributes it has.
    e.set(y, "b", int(5));
    let b = e.vm.intern("b").unwrap();
    assert_eq!(e.vm.get_attr(y, b), Ok(int(5)));
    assert_eq!(e.read(y), Ok(int(3)));
}

#[test]
fn places_outside_of_the_object() {
    let mut e = Engine::new();
    let id = e.class(TypeId::OBJECT, &[]);
    let objects = [e.instance(id), e.instance(id), e.instance(id)];
    for object in objects {
        for name in ["b", "c", "d", "e"] {
            e.set(object, name, int(0));
        }
    }
    let [x, y, z] = objects;
    assert_eq!(e.write(x, int(1)), Ok(int(1)));
    e.expect(e.write, y, Some(("Addition", 4)));
    assert_eq!(e.write(y, int(2)), Ok(int(2)));
    assert_eq!(e.write(y, int(3)), Ok(int(3)));
    e.expect(e.write, x, Some(("Place", 4)));
    assert_eq!(e.write(x, int(4)), Ok(int(4)));
    assert_eq!((e.read(x), e.read(y)), (Ok(int(4)), Ok(int(3))));
    e.expect(e.read, x, Some(("Place", 4)));
    e.expect(e.read, z, None);

    // A list has its attributes after its own fields.
    let id = e.class(TypeId::LIST, &[]);
    let items = vec![int(7)];
    let is_sorting = false;
    let object = e.vm.alloc_as(List { items, is_sorting }, id);
    e.keep(object);
    for number in [1, 2, 3] {
        assert_eq!(e.write(object, int(number)), Ok(int(number)));
        assert_eq!(e.read(object), Ok(int(number)));
    }
    e.expect(e.read, object, Some(("Place", 0)));
    e.expect(e.write, object, Some(("Place", 0)));
    assert_eq!(show(&mut e.vm, Ok(object)), "[7]");
}

/// The places of all attributes around the last one inside the object.
#[test]
fn every_number_of_other_attributes() {
    let names = ["b", "c", "d", "e", "f"];
    let other = |index: i64, position: i64| index.strict_mul(10).strict_add(position);
    for count in 0..=names.len() {
        let mut e = Engine::new();
        let id = e.class(TypeId::OBJECT, &[]);
        let objects = [e.instance(id), e.instance(id), e.instance(id)];
        for (object, index) in objects.into_iter().zip(0_i64..) {
            for (name, position) in names[..count].iter().zip(0..) {
                e.set(object, name, int(other(index, position)));
            }
        }
        let slot = u8::try_from(count).unwrap();
        let (addition, place) = if count < 4 {
            ("InlineAddition", "Inline")
        } else {
            ("Addition", "Place")
        };
        assert_eq!(e.write(objects[0], int(100)), Ok(int(100)));
        for (object, index) in objects.into_iter().zip(0_i64..).skip(1) {
            e.expect(e.write, object, Some((addition, slot)));
            assert_eq!(
                e.write(object, int(100_i64.strict_add(index))),
                Ok(int(100_i64.strict_add(index)))
            );
        }
        assert_eq!(e.write(objects[0], int(200)), Ok(int(200)));
        e.expect(e.write, objects[1], Some((place, slot)));
        assert_eq!(e.write(objects[1], int(201)), Ok(int(201)));
        e.vm.collect();
        let values = objects.map(|object| e.read(object));
        assert_eq!(values, [Ok(int(200)), Ok(int(201)), Ok(int(102))]);
        e.expect(e.read, objects[0], Some((place, slot)));
        for (object, index) in objects.into_iter().zip(0_i64..) {
            for (name, position) in names[..count].iter().zip(0..) {
                let name = e.vm.intern(name).unwrap();
                let expected = int(other(index, position));
                assert_eq!(e.vm.get_attr(object, name), Ok(expected));
            }
        }

        // Without the attribute, reading fails and writing adds it again.
        assert_eq!(e.vm.delete_attr(objects[0], e.a), Ok(()));
        assert!(e.read(objects[0]).is_err());
        for number in [300, 301] {
            assert_eq!(e.write(objects[0], int(number)), Ok(int(number)));
            assert_eq!(e.read(objects[0]), Ok(int(number)));
        }
        // An attribute in front of it moves it down. After the failed read, the instruction
        // searches only now and then.
        if count > 0 {
            let first = e.vm.intern(names[0]).unwrap();
            assert_eq!(e.vm.delete_attr(objects[0], first), Ok(()));
            for _ in 0..16 {
                assert_eq!(e.read(objects[0]), Ok(int(301)));
            }
            e.expect(
                e.read,
                objects[0],
                Some((
                    if count < 5 { "Inline" } else { "Place" },
                    slot.strict_sub(1),
                )),
            );
        }
        assert_eq!(e.read(objects[1]), Ok(int(201)));
    }
}

#[test]
fn an_object_with_a_table_is_never_remembered() {
    let mut e = Engine::new();
    let id = e.class(TypeId::OBJECT, &[]);
    let x = e.instance(id);
    e.set(x, "a", int(1));
    for index in 0..130 {
        e.set(x, &format!("other_{index}"), int(index));
    }
    for number in [2, 3] {
        assert_eq!(e.write(x, int(number)), Ok(int(number)));
        assert_eq!(e.read(x), Ok(int(number)));
    }
    e.expect(e.read, x, None);
    e.expect(e.write, x, None);
    let removed = e.vm.delete_attr(x, e.a);
    assert_eq!(removed, Ok(()));
    let missing = e.read(x);
    assert_eq!(
        show(&mut e.vm, missing),
        "AttributeError: 'C' object has no attribute 'a'"
    );
}

#[test]
fn methods_are_remembered_until_a_class_changes() {
    let mut e = Engine::new();
    let one = returns(&e.vm, 1);
    let base = e.class(TypeId::OBJECT, &[("a", one)]);
    let id = e.class(base, &[]);
    let x = e.instance(id);
    assert_eq!(e.call(x), Ok(int(1)));
    e.expect(e.call, x, Some(("Method", 0)));
    assert_eq!(e.call(x), Ok(int(1)));

    let two = returns(&e.vm, 2);
    e.set_in_class(base, "a", two);
    e.expect(e.call, x, None);
    // Nothing holds the old function any more.
    e.vm.collect();
    assert_eq!(e.call(x), Ok(int(2)));
    let three = returns(&e.vm, 3);
    e.set_in_class(id, "a", three);
    assert_eq!(e.call(x), Ok(int(3)));
    e.vm.collect();
    e.remove_from_class(id, "a");
    e.vm.collect();
    assert_eq!(e.call(x), Ok(int(2)));

    // The object's own attribute wins, and only for this object.
    let y = e.instance(id);
    let own = function(
        &e.vm,
        native!("own", ANY, |_, args| Ok(int(if args.rest_len() == 0 {
            40
        } else {
            41
        }))),
    );
    e.set(x, "a", own);
    assert_eq!((e.call(x), e.call(y)), (Ok(int(40)), Ok(int(2))));
    assert_eq!((e.call(x), e.call(y)), (Ok(int(40)), Ok(int(2))));
}

/// A class has no shape, so it leaves the entry as it is. That means all of the entry.
#[test]
fn an_object_without_an_entry_does_not_change_the_old_one() {
    let mut e = Engine::new();
    let one = returns(&e.vm, 1);
    let id = e.class(TypeId::OBJECT, &[("a", one)]);
    let x = e.instance(id);
    let two = native!("two", ANY, |_, _| Ok(int(2)));
    let metaclass = e.class(TypeId::TYPE, &[]);
    let two = method(&e.vm, two);
    e.set_in_class(metaclass, "a", two);
    let other = NewClass {
        name: "Other".to_owned(),
        bases: vec![TypeId::OBJECT],
        mro: e.vm.type_object(TypeId::OBJECT).mro.to_vec(),
        metaclass,
        attributes: NameTable::new(),
    };
    let other = e.vm.add_class(other).unwrap();
    let other = e.vm.type_value(other);
    for _ in 0..3 {
        assert_eq!(e.call(x), Ok(int(1)));
        e.expect(e.call, x, Some(("Method", 0)));
        assert_eq!(e.call(other), Ok(int(2)));
        e.expect(e.call, x, Some(("Method", 0)));
    }
}

#[test]
fn plain_values_in_a_class_keep_the_entries() {
    let mut e = Engine::new();
    let one = returns(&e.vm, 1);
    let id = e.class(TypeId::OBJECT, &[("a", one), ("total", int(0))]);
    let x = e.instance(id);
    assert_eq!(e.call(x), Ok(int(1)));
    e.set_in_class(id, "total", int(1));
    e.expect(e.call, x, Some(("Method", 0)));
    // The entry says where the value is, so the instruction sees each new one.
    e.set_in_class(id, "a", int(5));
    for number in [6, 7] {
        e.set_in_class(id, "a", int(number));
        assert_eq!(e.read(x), Ok(int(number)));
        e.expect(e.read, x, Some(("ClassValue", 0)));
    }
    // It does not hide an attribute of the object.
    assert_eq!(e.write(x, int(8)), Ok(int(8)));
    assert_eq!(e.read(x), Ok(int(8)));
    e.set_in_class(id, "a", int(9));
    e.expect(e.read, x, Some(("Inline", 0)));
    assert_eq!(e.read(x), Ok(int(8)));
}

#[test]
fn a_descriptor_wins_over_the_entries() {
    let mut e = Engine::new();
    let base = e.class(TypeId::OBJECT, &[]);
    let id = e.class(base, &[("a", int(0))]);
    let x = e.instance(id);
    for number in [1, 2] {
        assert_eq!(e.write(x, int(number)), Ok(int(number)));
        assert_eq!(e.read(x), Ok(int(number)));
    }
    let property = property(&e.vm);
    e.set_in_class(id, "a", property);
    assert_eq!(e.read(x), Ok(int(-1)));
    assert_eq!(e.write(x, int(3)), Ok(int(3)));
    assert_eq!(e.output.take(), "get set ");
    e.expect(e.read, x, Some(("Nothing", 0)));
    e.expect(e.write, x, Some(("Nothing", 0)));
    // The object still has its own value.
    e.set_in_class(id, "a", int(0));
    assert_eq!(e.read(x), Ok(int(2)));
    assert_eq!(e.write(x, int(4)), Ok(int(4)));
    assert_eq!(e.read(x), Ok(int(4)));
    assert_eq!(e.output.take(), "");
}

#[test]
fn methods_of_the_class_that_decide_about_attributes() {
    let mut e = Engine::new();
    let one = returns(&e.vm, 1);
    let base = e.class(TypeId::OBJECT, &[]);
    let id = e.class(base, &[("m", one)]);
    let x = e.instance(id);
    assert_eq!(e.write(x, int(1)), Ok(int(1)));
    assert_eq!(e.write(x, int(2)), Ok(int(2)));
    assert_eq!(e.read(x), Ok(int(2)));

    let get = native!("__getattribute__", ANY, |_, _| Ok(int(50)));
    let set = native!("__setattr__", ANY, |vm, _| {
        log(vm, "set ");
        Ok(Value::NONE)
    });
    let (get, set) = (method(&e.vm, get), method(&e.vm, set));
    e.set_in_class(base, "__getattribute__", get);
    assert_eq!((e.read(x), e.read(x)), (Ok(int(50)), Ok(int(50))));
    e.set_in_class(base, "__setattr__", set);
    assert_eq!(e.write(x, int(3)), Ok(int(3)));
    assert_eq!(e.output.take(), "set ");
    e.remove_from_class(base, "__getattribute__");
    e.remove_from_class(base, "__setattr__");
    assert_eq!((e.read(x), e.read(x)), (Ok(int(2)), Ok(int(2))));
    assert_eq!(e.write(x, int(4)), Ok(int(4)));
    assert_eq!(e.read(x), Ok(int(4)));
}

#[test]
fn a_function_with_the_address_of_a_freed_one() {
    let mut e = Engine::new();
    let id = e.class(TypeId::OBJECT, &[]);
    let x = e.instance(id);
    // Nothing guarantees that the system uses freed memory again soon, so this waits for it.
    // Miri and AddressSanitizer keep freed memory for a while.
    let keeps_memory = cfg!(miri)
        || option_env!("RUSTFLAGS").is_some_and(|flags| flags.contains("sanitizer=address"));
    let rounds = if keeps_memory { 20 } else { 10_000 };
    let mut addresses = Vec::new();
    let mut reused = 0;
    for round in 0..rounds {
        let number = round % 3 + 1;
        let next = returns(&e.vm, number);
        reused += i32::from(addresses.contains(&next.raw_addr()));
        addresses.push(next.raw_addr());
        e.set_in_class(id, "a", next);
        assert_eq!(e.call(x), Ok(int(number)));
        assert_eq!(e.call(x), Ok(int(number)));
        e.remove_from_class(id, "a");
        e.vm.collect();
        if reused == 10 {
            break;
        }
    }
    // Otherwise this checks nothing.
    assert!(keeps_memory || reused == 10);
}

/// Only a damaged file does this. The list must not get something that is no value.
#[test]
fn append_without_a_value() {
    let (mut vm, _) = new_vm(false);
    // `x.append(1)` gives the list room for more, and the second call uses an empty register.
    let append = vec![
        wide(Op::LoadInt, 3, 1),
        abc(Op::LoadMethod, 1, 0, 0),
        abc(Op::CallMethod, 1, 1, 1),
        abc(Op::LoadMethod, 1, 0, 1),
        abc(Op::CallMethod, 1, 1, 1),
        abc(Op::Return, 0, 0, 0),
    ];
    let main = vec![
        wide(Op::MakeFunction, 0, 1),
        wide(Op::StoreGlobal, 0, 0),
        abc(Op::Return, 0, 0, 0),
    ];
    for (register, expected) in [(3_u16, "[1, 1]"), (4, "error")] {
        let mut instructions = append.clone();
        instructions[3] = abc(Op::LoadMethod, register.strict_sub(2), 0, 1);
        instructions[4] = abc(
            Op::CallMethod,
            register.strict_sub(2),
            register.strict_sub(2),
            1,
        );
        let program = Program {
            file_name: "app.py".to_owned(),
            globals: vec!["append".to_owned()],
            names: vec!["append".to_owned()],
            constants: vec![],
            functions: vec![
                module(1, main.clone()),
                Function {
                    sites: vec![0, 0],
                    ..code("append", 1, &["x"], 5, instructions)
                },
            ],
        };
        let program = kringel_bytecode::load(&program.to_bytes()).unwrap();
        vm.run(&program).unwrap();
        let name = vm.intern("append").unwrap();
        let append = vm.interpreter.global(name);
        let items = list(&vm, Vec::new());
        class(&mut vm, "Kept", TypeId::OBJECT, &[("items", items)]);
        let result = vm.call(append, &[items]);
        if expected == "error" {
            assert!(result.is_err());
            assert_eq!(show(&mut vm, Ok(items)), "[1]");
        } else {
            assert_eq!(show(&mut vm, result), expected);
        }
    }
}

/// Random changes. After each one, all instructions must agree with the functions that
/// remember nothing, for every object.
#[test]
fn random_changes_agree_with_the_slow_way() {
    let rounds = if cfg!(miri) { 25 } else { 4000 };
    for seed in 1..=3 {
        let mut e = Engine::new();
        let mut random = Random(seed);
        let mut below = |limit: u64| usize::try_from(random.next() % limit).unwrap();
        let base = e.class(TypeId::OBJECT, &[]);
        let middle = e.class(base, &[]);
        let other = e.class(base, &[]);
        let last = e.class(middle, &[]);
        let classes = [base, middle, other, last];
        // Writing changes the first object of each pair with the instruction, and the second
        // one without it.
        let mut pairs = Vec::new();
        for id in classes {
            pairs.push((e.instance(id), e.instance(id)));
            pairs.push((e.instance(id), e.instance(id)));
        }
        for round in 0..rounds {
            let number = int(i64::from(round));
            let class = classes[below(4)];
            let (x, y) = pairs[below(8)];
            let name = ["a", "b", "c", "d", "e", "a"][below(6)];
            let symbol = e.vm.intern(name).unwrap();
            match below(8) {
                0 => {
                    let value = match below(5) {
                        0 => property(&e.vm),
                        1 => number,
                        kind => returns(&e.vm, i64::try_from(kind).unwrap() - 1),
                    };
                    e.set_in_class(class, name, value);
                }
                1 => {
                    e.vm.remove_class_attribute(class, symbol);
                }
                2 | 3 => {
                    let results = [x, y].map(|object| e.vm.delete_attr(object, symbol));
                    assert_eq!(results[0].is_ok(), results[1].is_ok());
                }
                4 => {
                    for object in [x, y] {
                        e.vm.set_attr(object, symbol, number).unwrap();
                    }
                }
                _ => {
                    assert_eq!(e.write(x, number), Ok(number));
                    e.vm.set_attr(y, e.a, number).unwrap();
                }
            }
            e.vm.collect();
            for &(x, y) in &pairs {
                assert_eq!(e.vm.heap.shape(x), e.vm.heap.shape(y));
                for object in [x, y] {
                    let slow = e.vm.get_attr(object, e.a);
                    let slow = show(&mut e.vm, slow);
                    let fast = e.read(object);
                    // The text of a method has its address, and each read creates one.
                    let fast = show(&mut e.vm, fast);
                    let is_method = slow.starts_with('<');
                    assert_eq!(fast.starts_with('<'), is_method, "{fast} {slow}");
                    if is_method {
                        let slow = e.vm.get_attr(object, e.a).unwrap();
                        let slow = e.vm.call(slow, &[]);
                        assert_eq!(e.call(object), slow, "round {round}");
                    } else {
                        assert_eq!(fast, slow, "round {round}");
                    }
                }
            }
        }
    }
}

/// A static method shows some attributes of its function. The shape does not say whether it has
/// a function already.
#[test]
fn attributes_that_a_static_method_gets_from_its_function() {
    let mut e = Engine::new();
    let own = method(&e.vm, native!("own", SELF, |_, _| Ok(int(1))));
    let methods = [("__doc__", own), ("a", own)];
    let id = e.class(TypeId::STATIC_METHOD, &methods);
    // The instructions use the name `a`, so this checks the search behind the entries.
    let doc = e.vm.intern("__doc__").unwrap();
    let class = e.vm.type_value(id);
    let new = e.vm.intern("__new__").unwrap();
    let new = e.vm.get_attr(class, new).unwrap();
    let empty = e.vm.call(new, &[class]).unwrap();
    e.keep(empty);
    let wrapped = e.class(TypeId::OBJECT, &[("__doc__", int(5))]);
    let wrapped = e.instance(wrapped);
    let full = e.vm.call(class, &[wrapped]).unwrap();
    e.keep(full);
    assert_eq!(e.vm.heap.shape(empty), e.vm.heap.shape(full));
    for object in [empty, full] {
        let found = e.vm.find_method(object, doc).unwrap();
        assert_eq!(found.kind, CacheKind::Nothing);
        assert_eq!(e.call(object), Ok(int(1)));
        e.expect(e.call, full, Some(("Method", 0)));
    }
    assert_eq!(e.vm.get_attr(full, doc), Ok(int(5)));
}

/// An instruction without an entry does not search for each new shape, but finds the attribute
/// of a later object in the end.
#[test]
fn an_instruction_without_an_entry_searches_now_and_then() {
    let mut e = Engine::new();
    let computed = property(&e.vm);
    let computed = e.class(TypeId::OBJECT, &[("a", computed)]);
    let other = e.class(TypeId::OBJECT, &[]);
    let [x, y] = [computed, other].map(|class| e.instance(class));
    assert_eq!(e.write(y, int(2)), Ok(int(2)));
    e.read(x).unwrap();
    e.expect(e.read, x, Some(("Nothing", 0)));
    let mut tries = 0;
    while e.vm.remembered(e.read, y).is_none() {
        assert_eq!(e.read(y), Ok(int(2)));
        tries += 1;
    }
    assert_eq!(tries, 16);
    e.expect(e.read, y, Some(("Inline", 0)));
}

#[test]
fn plain_values_of_a_class_are_found_again() {
    let mut e = Engine::new();
    let base = e.class(TypeId::OBJECT, &[("b", int(0)), ("a", int(1))]);
    let class = e.class(base, &[("c", int(9))]);
    let x = e.instance(class);
    let read = e.read;
    let position = |e: &Engine, class: TypeId| {
        let position = e.vm.type_object(class).attributes.position(e.a).unwrap();
        u8::try_from(position).unwrap()
    };
    let first = position(&e, base);
    for _ in 0..2 {
        assert_eq!(e.read(x), Ok(int(1)));
        e.expect(read, x, Some(("ClassValue", first)));
    }

    // Another plain value keeps the entry, and the instruction reads the new one.
    e.set_in_class(base, "a", int(2));
    e.expect(read, x, Some(("ClassValue", first)));
    assert_eq!(e.read(x), Ok(int(2)));

    // The positions change when the class loses a name.
    e.remove_from_class(base, "b");
    e.expect(read, x, None);
    assert_eq!(e.read(x), Ok(int(2)));
    e.expect(read, x, Some(("ClassValue", position(&e, base))));

    // A class in front of the other one gets the name.
    e.set_in_class(class, "a", int(3));
    e.expect(read, x, None);
    assert_eq!(e.read(x), Ok(int(3)));
    e.expect(read, x, Some(("ClassValue", position(&e, class))));

    // The object gets the name itself, and loses it again.
    e.set(x, "a", int(4));
    e.expect(read, x, None);
    assert_eq!(e.read(x), Ok(int(4)));
    e.vm.remove_own_attribute(x, e.a).unwrap();
    assert_eq!(e.read(x), Ok(int(3)));
    e.expect(read, x, Some(("ClassValue", position(&e, class))));

    // Values that are bound to the object have no such entry.
    let bound = property(&e.vm);
    e.set_in_class(class, "a", bound);
    e.expect(read, x, None);
    e.read(x).unwrap();
    e.expect(read, x, Some(("Nothing", 0)));
    let function = returns(&e.vm, 5);
    e.set_in_class(class, "a", function);
    e.read(x).unwrap();
    e.expect(read, x, Some(("Nothing", 0)));
}
