//! Which values a collection keeps. Miri also reports every use of a freed one.

use super::*;

/// 2^60, which is too large for a small integer.
fn big(vm: &Vm) -> Value {
    vm.int(1_i64 << 60)
}

#[test]
fn a_symbol_keeps_its_text() {
    let (mut vm, _) = new_vm(false);
    let symbol = vm.intern("a name that nothing else holds").unwrap();
    vm.collect();
    let value = vm.symbol_value(symbol).unwrap();
    assert_eq!(show(&mut vm, Ok(value)), "'a name that nothing else holds'");
    assert_eq!(vm.symbol_name(symbol), "a name that nothing else holds");
    assert_eq!(vm.intern("a name that nothing else holds").unwrap(), symbol);
    assert_eq!(vm.find_symbol("another name"), None);

    // Fixed special names allocate their Python string on demand and keep it rooted.
    let len = crate::types::Special::Len.symbol();
    assert_eq!(vm.find_symbol("__len__"), Some(len));
    assert_eq!(vm.symbol_name(len), "__len__");
    let first = vm.symbol_value(len).unwrap();
    vm.collect();
    assert_eq!(vm.symbol_value(len).unwrap(), first);
    assert_eq!(show(&mut vm, Ok(first)), "'__len__'");
}

#[test]
fn symbol_cache_denial_does_not_publish_a_module() {
    use crate::types::{Special, dict};
    use crate::{Engine, Limit, RunError};

    let limit = usize::MAX - 1;
    let mut vm = Vm::try_new(Engine::builder().options, limit).unwrap();
    let namespace = dict::new(&vm);
    let before = vm.interrupt().retained();
    let held = limit.checked_sub(before).unwrap();
    vm.interrupt().charge_memory(held).unwrap();
    let len = Special::Len.symbol();
    assert_eq!(vm.intern("__len__"), Ok(len));
    let register = |vm: &mut Vm| {
        vm.with_entry(|vm| {
            vm.register_module("__len__", namespace)
                .map_err(|error| vm.run_error(error))
        })
    };
    assert_eq!(register(&mut vm), Err(RunError::Limit(Limit::Memory)));
    assert_eq!(vm.modules.get(len), None);
    assert_eq!(dict::len(&vm, namespace), Ok(0));
    assert_eq!(vm.interrupt().retained(), limit);
    vm.interrupt().release_memory(held);

    let value = vm.symbol_value(len).unwrap();
    let after = vm.interrupt().retained();
    assert!(after.saturating_sub(before) >= size_of::<[Value; Special::COUNT]>());
    assert_eq!(vm.symbol_value(len), Ok(value));
    assert_eq!(vm.interrupt().retained(), after);
    let module = register(&mut vm).unwrap();
    assert_eq!(vm.modules.get(len), Some(module));
}

#[test]
fn the_types_survive_a_collection() {
    let (mut vm, _) = new_vm(false);
    let built_in = vm.heap.live_objects();
    vm.collect();
    assert_eq!(vm.heap.live_objects(), built_in);
    let value = text(&vm, "text");
    let class = class(&mut vm, "C", TypeId::OBJECT, &[("name", value)]);
    vm.collect();
    let name = vm.intern("name").unwrap();
    let value = vm.types.lookup(class, name).unwrap();
    assert_eq!(show(&mut vm, Ok(value)), "'text'");
}

/// The arguments are only in the registers of the call.
#[test]
fn arguments_survive_a_nested_call_and_a_collection() {
    let (mut vm, _) = new_vm(true);
    let keep = native!(
        "keep",
        Parameters::positional(&["function", "first"])
            .rest()
            .keyword_only(&["key"])
            .extra_keywords(),
        |vm, args| {
            let function = args.required(vm, 0);
            // This gets registers of its own and changes them.
            vm.call(function, &[int(1), int(2)])?;
            let before = vm.heap.live_objects();
            text(vm, "garbage");
            vm.maybe_collect();
            assert!(vm.heap.live_objects() <= before);
            let mut parts = vec![args.required(vm, 1), args.rest(vm, 0).unwrap()];
            parts.push(args.get(vm, 2).unwrap());
            let extra = args.extra_keywords(vm).unwrap();
            let table = &vm.object::<crate::heap::Dict>(extra)?.table;
            let (_, name, value) = table.entry(0).unwrap();
            parts.extend([name, value]);
            let parts: Vec<String> = parts.into_iter().map(|part| show(vm, Ok(part))).collect();
            vm.heap.alloc_str(&parts.join(" "))
        }
    );
    let keep = function(&vm, keep);
    let subtract = vec![abc(Op::Sub, 0, 0, 1), abc(Op::Return, 0, 0, 0)];
    let subtract = crate::interpreter::programs::function("f", 2, &["a", "b"], 2, subtract);
    let subtract = python(&mut vm, vec![subtract]).remove(0);

    let dict = vm.heap.alloc(crate::heap::Dict {
        table: crate::table::Table::new(),
    });
    for name in ["key", "other"] {
        let (key, value) = (text(&vm, name), text(&vm, "of a keyword"));
        vm.add_keyword(dict, key, value).unwrap();
    }
    let arguments = [subtract, text(&vm, "first"), text(&vm, "rest")];
    // Unlike `call`, this allows collections, as the main loop does.
    let keywords = crate::native::Keywords::Dict(dict);
    let result = vm.with_registers(1, &[dict], |vm, _| {
        vm.call_values(keep, None, &arguments, keywords)
    });
    assert_eq!(
        show(&mut vm, result),
        "''first' 'rest' 'of a keyword' 'other' 'of a keyword''"
    );
    assert_at_rest(&vm);
}

/// Adds a new object to the state, so each step creates one and leaves one behind.
fn sum(vm: &mut Vm, state: Value, item: Value) -> Result<ControlFlow<Value, Value>, Raised> {
    text(vm, "garbage");
    let sum = vm.binary(crate::types::Operator::Add, state, item)?;
    Ok(ControlFlow::Continue(sum))
}

#[test]
fn fold_collects_between_two_items() {
    let (mut vm, _) = new_vm(true);
    let items = vec![big(&vm); 20];
    let items = list(&vm, items);
    let start = big(&vm);
    let before = vm.heap.live_objects();
    let result = vm.fold(items, start, sum).unwrap();
    // The last collection ran before the end, so only the result and the iterator are
    // new. Without collections there would be 40 more.
    assert!(vm.heap.live_objects() <= before + 2);
    assert_eq!(show(&mut vm, Ok(result)), (21_i128 << 60).to_string());
    assert_at_rest(&vm);
}

#[test]
fn fold_ends_early_with_a_break() {
    let (mut vm, _) = new_vm(true);
    let items = list(&vm, vec![int(1), int(2), int(3)]);
    let result = vm.fold(items, int(0), |_, state, item| {
        Ok(if item == int(2) {
            ControlFlow::Break(state)
        } else {
            ControlFlow::Continue(item)
        })
    });
    assert_eq!(result, Ok(int(1)));
    let empty = list(&vm, vec![]);
    assert_eq!(vm.fold(empty, int(7), count), Ok(int(7)));
}

/// This is the mistake that the documentation of `fold` warns about. With
/// `collect_always` it always frees the value, so a test of such code fails.
#[test]
fn a_value_in_a_rust_variable_does_not_survive_a_fold() {
    let (mut vm, _) = new_vm(true);
    let items = list(&vm, vec![int(1)]);
    vm.with_reserved_registers(1, &[items], |vm, _| {
        vm.maybe_collect();
        let before = vm.heap.live_objects();
        let _forgotten = text(vm, "forgotten");
        vm.fold(items, int(0), count).unwrap();
        vm.maybe_collect();
        assert_eq!(vm.heap.live_objects(), before);

        let kept = text(vm, "kept");
        let kept = vm.with_roots(&[kept], |vm| {
            vm.fold(items, int(0), count)?;
            vm.maybe_collect();
            assert_eq!(vm.heap.live_objects(), before + 1);
            Ok(show(vm, Ok(kept)))
        });
        assert_eq!(kept, Ok("'kept'".to_owned()));

        // The root ends with the body, also after an error.
        let failed = text(vm, "failed");
        let failed: Result<(), _> = vm.with_roots(&[failed], |_| Err(Raised::memory_error()));
        assert!(failed.is_err());
        vm.maybe_collect();
        assert_eq!(vm.heap.live_objects(), before);
    })
    .unwrap();
    assert_at_rest(&vm);
}

/// The caller holds a value and calls a function that would collect if it could.
#[test]
fn nothing_is_collected_inside_a_call_from_rust() {
    let (mut vm, _) = new_vm(true);
    let folding = native!("folding", Parameters::positional(&["items"]), |vm, args| {
        vm.maybe_collect();
        vm.fold(args.required(vm, 0), int(0), count)
    });
    let holding = native!("holding", ANY, |vm, args| {
        let (function, items) = (args.rest(vm, 0).unwrap(), args.rest(vm, 1).unwrap());
        let held = text(vm, "held");
        assert_eq!(vm.call(function, &[items])?, int(3));
        let special = vm.call_special(items, crate::types::Special::Len, &[])?;
        assert_eq!(special.into_option(), Some(int(3)));
        Ok(held)
    });
    let (folding, holding) = (function(&vm, folding), function(&vm, holding));
    let items = list(&vm, vec![int(1), int(2), int(3)]);
    let none = crate::native::Keywords::None;
    let held = vm.call_values(holding, None, &[folding, items], none);
    assert_eq!(show(&mut vm, held), "'held'");
    assert_at_rest(&vm);
    // The request was only put off.
    assert!(vm.interrupt().is_collection_requested());
}

#[test]
fn collections_are_allowed_again_after_an_error() {
    let (mut vm, _) = new_vm(true);
    let fail = native!("fail", ANY, |vm, _| {
        vm.maybe_collect();
        Err(Raised::value_error("from Rust"))
    });
    let fail = method(&vm, fail);
    let names = [
        "__len__", "__eq__", "__add__", "__iter__", "__repr__", "__hash__",
    ];
    let object = object(&mut vm, &names.map(|name| (name, fail)));
    assert!(vm.call(fail, &[object]).is_err());
    assert!(vm.len(object).is_err());
    assert!(vm.equal(object, int(1)).is_err());
    assert!(
        vm.binary(crate::types::Operator::Add, object, int(1))
            .is_err()
    );
    assert!(vm.fold(object, int(0), count).is_err());
    assert!(vm.repr(object).is_err());
    assert!(vm.hash(object).is_err());
    let items = list(&vm, vec![int(1)]);
    let result = vm.fold(items, int(0), |_, _, _| {
        Err(Raised::value_error("from a step"))
    });
    assert_eq!(show(&mut vm, result), "ValueError: from a step");
    assert_at_rest(&vm);
    text(&vm, "garbage");
    let before = vm.heap.live_objects();
    vm.maybe_collect();
    assert!(vm.heap.live_objects() < before);
}

/// The main loop has a pointer to its registers, and the function moves them.
#[test]
fn the_stack_can_move_during_a_call_from_the_main_loop() {
    let (mut vm, output) = new_vm(true);
    let grow = native!("grow", ANY, |vm, args| {
        vm.with_reserved_registers(3_000, &[], |vm, _| vm.maybe_collect())?;
        Ok(args.rest(vm, 0).unwrap_or(Value::NONE))
    });
    vm.add_function(grow).unwrap();
    // print(grow('a'), local), where `local` was set before the call
    let main = vec![
        wide(Op::LoadConst, 0, 0),
        wide(Op::LoadGlobal, 1, 0),
        wide(Op::LoadGlobal, 2, 1),
        wide(Op::LoadConst, 3, 1),
        abc(Op::Call, 2, 2, 1),
        abc(Op::Move, 3, 0, 0),
        abc(Op::Call, 1, 1, 2),
        abc(Op::Return, 1, 0, 0),
    ];
    let constants = ["local", "a"].map(|text| kringel_bytecode::Constant::Str(text.to_owned()));
    let main = program(
        &["print", "grow"],
        constants.to_vec(),
        vec![module(4, main)],
    );
    assert_eq!(vm.run(&main), Ok(()));
    assert_eq!(output.take(), "a local\n");
}

/// The same for operators and conditions, which call special methods.
#[test]
fn the_stack_can_move_during_an_operator() {
    let (mut vm, output) = new_vm(true);
    let grow = native!("grow", ANY, |vm, args| {
        vm.with_reserved_registers(3_000, &[], |vm, _| vm.maybe_collect())?;
        Ok(match args.rest_len() {
            1 => Value::TRUE,
            _ => vm.int(1_i64 << 60),
        })
    });
    let grow = method(&vm, grow);
    let names = ["__add__", "__lt__", "__neg__", "__bool__", "__iadd__"];
    let object = object(&mut vm, &names.map(|name| (name, grow)));
    let name = vm.intern("x").unwrap();
    vm.interpreter.set_global(name, object).unwrap();
    for op in [Op::Add, Op::InPlaceAdd, Op::Lt, Op::Neg, Op::Not] {
        // The first run of each engine moves the stack, so every operator needs its own.
        let main = vec![
            wide(Op::LoadGlobal, 0, 1),
            wide(Op::LoadConst, 1, 0),
            wide(Op::LoadGlobal, 2, 0),
            abc(op, 3, 0, 1),
            abc(Op::Move, 4, 1, 0),
            abc(Op::Call, 2, 2, 2),
            abc(Op::Return, 2, 0, 0),
        ];
        let constants = vec![kringel_bytecode::Constant::Str("text".to_owned())];
        let main = program(&["print", "x"], constants, vec![module(5, main)]);
        vm.interpreter.shrink_stack().unwrap();
        assert_eq!(vm.run(&main), Ok(()));
        let expected = match op {
            Op::Neg => "True text\n",
            Op::Not => "False text\n",
            _ => "1152921504606846976 text\n",
        };
        assert_eq!(output.take(), expected, "{op:?}");
    }
}

/// The method is only an attribute of the class, and it removes itself.
#[test]
fn a_special_method_can_disappear_while_it_runs() {
    let (mut vm, _) = new_vm(true);
    let vanish = native!("__call__", ANY, |vm, args| {
        let itself = args.rest(vm, 0).unwrap();
        let object = args.rest(vm, 1).unwrap();
        let class = vm.type_of(object);
        let name = vm.intern("__len__").unwrap();
        assert_eq!(vm.remove_class_attribute(class, name), Some(itself));
        text(vm, "garbage");
        vm.maybe_collect();
        // Both are still here, because they are arguments.
        assert_eq!(vm.type_name(args.rest(vm, 0).unwrap()), "C");
        assert_eq!(vm.type_name(args.rest(vm, 1).unwrap()), "D");
        Ok(int(3))
    });
    let vanish = method(&vm, vanish);
    let callable = object(&mut vm, &[("__call__", vanish)]);
    let object = class(&mut vm, "D", TypeId::OBJECT, &[]);
    let instance = instance(&vm, object);
    // A bound method passes the object, and nothing but the class holds it.
    let name = vm.intern("__len__").unwrap();
    vm.set_class_attribute(object, name, callable).unwrap();
    let result = vm.with_registers(1, &[instance], |vm, _| {
        vm.call_special_in_registers(instance, crate::types::Special::Len, &[instance])
    });
    assert_eq!(
        result.map(crate::value::MaybeValue::into_option),
        Ok(Some(int(3)))
    );
    let result = vm.len(instance);
    assert!(result.is_err());
    assert_at_rest(&vm);
}

#[test]
fn a_change_counts_the_new_memory() {
    let (mut vm, _) = new_vm(false);
    let items = list(&vm, vec![]);
    let before = vm.heap.bytes();
    let length = vm.change(items, |list: &mut List| {
        list.items.resize(100, int(0));
        list.items.len()
    });
    assert_eq!(length, Ok(100));
    let capacity = vm.object::<List>(items).unwrap().items.capacity();
    let grown = capacity.strict_mul(size_of::<Value>());
    assert_eq!(vm.heap.bytes(), before.strict_add(grown));
    // Less memory counts only at the next collection.
    let shrink = |list: &mut List| list.items = Vec::new();
    vm.change(items, shrink).unwrap();
    assert_eq!(vm.heap.bytes(), before.strict_add(grown));
    assert!(vm.change(int(1), shrink).is_err());
}

#[test]
fn contains_in_registers_collects_between_items() {
    let (mut vm, _) = new_vm(true);
    let range_type = vm.type_value(TypeId::RANGE);
    let start = vm.big_int(num_bigint::BigInt::from(1_u128 << 70));
    let stop = vm.big_int((num_bigint::BigInt::from(1_u128 << 70)) + 30_u32);
    let range = vm.call(range_type, &[start, stop]).unwrap();
    let needle = text(&vm, "x");
    vm.with_reserved_registers(2, &[range, needle], |vm, _| {
        vm.maybe_collect();
        let before = vm.heap.live_objects();
        let found = vm.contains_in_registers(range, needle);
        assert_eq!(found, Ok(crate::value::Truth::FALSE));
        // Without collections between items, 30 steps of a long range leave ~60 big ints.
        assert!(vm.heap.live_objects() <= before + 6);
        assert_eq!(show(vm, Ok(needle)), "'x'");
    })
    .unwrap();
    assert_at_rest(&vm);
}

#[test]
#[cfg_attr(miri, ignore = "this needs many objects")]
fn contains_in_registers_keeps_long_range_memory_bounded() {
    let (mut vm, _) = new_vm(false);
    let range_type = vm.type_value(TypeId::RANGE);
    let start = vm.big_int(num_bigint::BigInt::from(1_u128 << 70));
    let stop = vm.big_int((num_bigint::BigInt::from(1_u128 << 70)) + 200_000_u32);
    let range = vm.call(range_type, &[start, stop]).unwrap();
    let needle = text(&vm, "x");
    vm.with_reserved_registers(2, &[range, needle], |vm, _| {
        let found = vm.contains_in_registers(range, needle);
        assert_eq!(found, Ok(crate::value::Truth::FALSE));
        assert!(
            vm.heap.bytes() < 4 << 20,
            "heap grew to {} bytes",
            vm.heap.bytes()
        );
    })
    .unwrap();
    assert_at_rest(&vm);
}

fn built_in(vm: &mut Vm, name: &str) -> Value {
    let sym = vm.intern(name).unwrap();
    vm.interpreter.global(sym)
}

#[test]
fn unknown_attribute_queries_do_not_grow_symbols() {
    const COUNT: usize = if cfg!(miri) { 40 } else { 100_000 };
    let (mut vm, _) = new_vm(false);
    let plain = object(&mut vm, &[("known", int(1))]);
    let object_cls = vm.type_value(TypeId::OBJECT);
    let obj_getattribute = vm
        .get_attr(object_cls, crate::types::Special::GetAttribute.symbol())
        .unwrap();
    let hasattr_fn = built_in(&mut vm, "hasattr");
    let getattr_fn = built_in(&mut vm, "getattr");
    let delattr_fn = built_in(&mut vm, "delattr");
    let default = int(7);

    // Warm up built-in types once before recording the baseline symbol count.
    let warm = text(&vm, "warm_missing");
    assert_eq!(vm.call(hasattr_fn, &[plain, warm]), Ok(Value::FALSE));
    let _ = vm.call(obj_getattribute, &[plain, warm]);

    let before_symbols = vm.symbol_count();
    let kept = [plain, obj_getattribute, hasattr_fn, getattr_fn, delattr_fn];
    vm.with_roots(&kept, |vm| {
        for i in 0..COUNT {
            let name = text(vm, &format!("dyn_{i}"));
            assert_eq!(vm.call(hasattr_fn, &[plain, name])?, Value::FALSE);
            if i < 200 {
                assert_eq!(vm.call(getattr_fn, &[plain, name, default])?, default);
                assert!(vm.call(getattr_fn, &[plain, name]).is_err());
                assert!(vm.call(delattr_fn, &[plain, name]).is_err());
                assert!(vm.call(obj_getattribute, &[plain, name]).is_err());
            }
            if i.is_multiple_of(4096) {
                vm.maybe_collect();
            }
        }
        Ok(())
    })
    .unwrap();

    assert_eq!(vm.symbol_count(), before_symbols);
    vm.collect();
    assert!(
        vm.heap.bytes() < 4 << 20,
        "heap grew to {} bytes",
        vm.heap.bytes()
    );
    assert_at_rest(&vm);
}

#[test]
fn attribute_hooks_format_and_failed_slots_do_not_grow_symbols() {
    const COUNT: usize = if cfg!(miri) { 20 } else { 200 };
    let (mut vm, _) = new_vm(false);
    let plain = object(&mut vm, &[("known", int(1))]);
    let echo = method(
        &vm,
        native!("__getattr__", ANY, |vm, args| {
            Ok(args.rest(vm, 1).unwrap())
        }),
    );
    let with_getattr = object(&mut vm, &[("__getattr__", echo)]);
    let delegate = method(
        &vm,
        native!("__getattribute__", ANY, |vm, args| {
            let receiver = args.rest(vm, 0).unwrap();
            let name = args.rest(vm, 1).unwrap();
            let object_type = vm.type_value(TypeId::OBJECT);
            let getattribute = crate::types::Special::GetAttribute.symbol();
            let super_get = vm.get_attr(object_type, getattribute)?;
            vm.call(super_get, &[receiver, name])
        }),
    );
    let with_both = object(
        &mut vm,
        &[("__getattribute__", delegate), ("__getattr__", echo)],
    );
    let noop = method(&vm, native!("hook", ANY, |_, _| Ok(Value::NONE)));
    let with_write_hooks = object(&mut vm, &[("__setattr__", noop), ("__delattr__", noop)]);
    let base_id = class(&mut vm, "Base", TypeId::OBJECT, &[]);
    let sub_id = class(&mut vm, "Sub", base_id, &[]);
    let bad_bases = vm
        .heap
        .alloc_tuple(&[vm.type_value(base_id), vm.type_value(sub_id)])
        .unwrap();
    let type_cls = vm.type_value(TypeId::TYPE);
    let int_cls = vm.type_value(TypeId::INT);
    let slots_key = text(&vm, "__slots__");
    let bad_name = text(&vm, "Bad");
    let format_sym = vm.intern("format").unwrap();
    let getattr_fn = built_in(&mut vm, "getattr");
    let setattr_fn = built_in(&mut vm, "setattr");
    let delattr_fn = built_in(&mut vm, "delattr");
    let default = int(7);

    let warm = text(&vm, "warm_hook");
    assert_eq!(vm.call(getattr_fn, &[with_getattr, warm]), Ok(warm));
    assert_eq!(vm.call(getattr_fn, &[with_both, warm]), Ok(warm));
    let _ = vm.call(setattr_fn, &[int(1), warm, default]);
    let _ = vm.call(setattr_fn, &[int_cls, warm, default]);
    let format_warm = text(&vm, "{0.warm_hook}");
    let fmt = vm.get_attr(format_warm, format_sym).unwrap();
    let _ = vm.call(fmt, &[with_getattr]);
    let _ = vm.call(fmt, &[plain]);
    let warm_slots = vm.heap.alloc_tuple(&[warm]).unwrap();
    let warm_ns = crate::types::dict::new(&vm);
    crate::types::dict::insert(&mut vm, warm_ns, slots_key, warm_slots).unwrap();
    let _ = vm.call(type_cls, &[bad_name, bad_bases, warm_ns]);

    let before_symbols = vm.symbol_count();
    let kept = [
        plain,
        with_getattr,
        with_both,
        with_write_hooks,
        bad_bases,
        type_cls,
        int_cls,
        slots_key,
        bad_name,
        getattr_fn,
        setattr_fn,
        delattr_fn,
    ];
    vm.with_roots(&kept, |vm| {
        for i in 0..COUNT {
            let name = text(vm, &format!("hook_{i}"));
            assert_eq!(vm.call(getattr_fn, &[with_getattr, name])?, name);
            assert_eq!(vm.call(getattr_fn, &[with_both, name])?, name);
            let set = vm.call(setattr_fn, &[with_write_hooks, name, default])?;
            assert_eq!(set, Value::NONE);
            let del = vm.call(delattr_fn, &[with_write_hooks, name])?;
            assert_eq!(del, Value::NONE);
            assert!(vm.call(setattr_fn, &[int(1), name, default]).is_err());
            assert!(vm.call(setattr_fn, &[int_cls, name, default]).is_err());
            let tmpl = text(vm, &format!("{{0.hook_{i}}}"));
            let fmt = vm.get_attr(tmpl, format_sym)?;
            let formatted = vm.call(fmt, &[with_getattr])?;
            let shown = vm.heap.str(formatted).unwrap().as_str();
            assert_eq!(shown, format!("hook_{i}"));
            assert!(vm.call(fmt, &[plain]).is_err());
            let slot_tuple = vm.heap.alloc_tuple(&[name])?;
            let ns = crate::types::dict::new(vm);
            crate::types::dict::insert(vm, ns, slots_key, slot_tuple)?;
            assert!(vm.call(type_cls, &[bad_name, bad_bases, ns]).is_err());
        }
        Ok(())
    })
    .unwrap();

    assert_eq!(vm.symbol_count(), before_symbols);
    assert_at_rest(&vm);
}

#[test]
fn getattr_finds_unfilled_built_in_attributes_without_interning_unknowns() {
    let (mut vm, _) = new_vm(false);
    let getattr_fn = built_in(&mut vm, "getattr");
    let hasattr_fn = built_in(&mut vm, "hasattr");

    // `str` is lazily filled, so `"swapcase"` is not interned yet on a fresh engine.
    assert_eq!(vm.find_symbol("swapcase"), None);
    let sample = text(&vm, "aB");
    let method_name = text(&vm, "swapcase");
    let bound = vm.call(getattr_fn, &[sample, method_name]).unwrap();
    let result = vm.call(bound, &[]);
    assert_eq!(show(&mut vm, result), "'Ab'");

    // Unsupported CPython attributes still raise `NotImplementedError` without interning.
    let before = vm.symbol_count();
    let missing_cpython = text(&vm, "casefold");
    let error = vm.call(hasattr_fn, &[sample, missing_cpython]).unwrap_err();
    assert!(vm.is_error(&error, crate::error::ErrorKind::NotImplementedError));
    assert_eq!(vm.symbol_count(), before);
    assert_at_rest(&vm);
}

#[test]
fn dynamic_symbol_cache_clears_across_collections() {
    let (mut vm, _) = new_vm(true);
    let target = object(&mut vm, &[]);
    let first = vm.intern("aa").unwrap();
    let second = vm.intern("bb").unwrap();
    vm.set_attr(target, first, int(11)).unwrap();
    vm.set_attr(target, second, int(22)).unwrap();
    let getattr_fn = built_in(&mut vm, "getattr");
    let setattr_fn = built_in(&mut vm, "setattr");

    // Repeatedly allocate equal-length strings and collect so slab slots are reused.
    let kept = [target, getattr_fn, setattr_fn];
    vm.with_roots(&kept, |vm| {
        for round in 0..32_i32 {
            let name_a = text(vm, "aa");
            assert_eq!(
                vm.call(getattr_fn, &[target, name_a])?,
                int(11_i64.strict_add(round.into()))
            );
            vm.collect();
            let name_b = text(vm, "bb");
            assert_eq!(
                vm.call(getattr_fn, &[target, name_b])?,
                int(22_i64.strict_add(round.into()))
            );
            vm.call(
                setattr_fn,
                &[target, name_b, int(23_i64.strict_add(round.into()))],
            )?;
            vm.collect();
            let name_a2 = text(vm, "aa");
            vm.call(
                setattr_fn,
                &[target, name_a2, int(12_i64.strict_add(round.into()))],
            )?;
            vm.collect();
        }
        Ok(())
    })
    .unwrap();
    assert_at_rest(&vm);
}
