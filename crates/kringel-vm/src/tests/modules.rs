//! Imports through the compiled file format and the engine's private registry.

use super::*;
use crate::error::{ErrorKind, RunError};
use crate::interpreter::programs::program_with_names;
use crate::types::dict;
use kringel_bytecode::Constant;

fn register(vm: &mut Vm, name: &str) -> Value {
    vm.register_module(name, dict::new(vm)).unwrap()
}

#[test]
fn the_registry_keeps_modules_and_their_namespaces_alive_between_runs() {
    // import tools as t
    // from tools import answer as n
    // print(t.answer is n, n)
    let mut main = module(
        5,
        vec![
            wide(Op::Import, 0, 0),
            wide(Op::Import, 1, 0),
            wide(Op::LoadConst, 2, 0),
            abc(Op::ImportFrom, 2, 1, 2),
            abc(Op::GetAttr, 3, 0, 0),
            abc(Op::Is, 3, 3, 2),
            abc(Op::Move, 4, 2, 0),
            wide(Op::LoadGlobal, 2, 0),
            abc(Op::Call, 2, 2, 2),
            abc(Op::Return, 2, 0, 0),
        ],
    );
    main.sites = vec![1];
    let program = program_with_names(
        &["print"],
        &["tools", "answer"],
        vec![Constant::Str("answer".into())],
        vec![main],
    );
    let (mut vm, output) = new_vm(true);
    let namespace = dict::new(&vm);
    let key = text(&vm, "answer");
    let value = list(&vm, vec![int(42)]);
    dict::insert(&mut vm, namespace, key, value).unwrap();
    let tools = vm.register_module("tools", namespace).unwrap();
    for _ in 0..2 {
        vm.collect_and_check(&[tools, namespace, value], &[]);
        assert_eq!(vm.import_module("tools"), Ok(tools));
        vm.run(&program).unwrap();
        assert_eq!(output.take(), "True [42]\n");
    }

    let (mut other, other_output) = new_vm(true);
    let Err(RunError::Python(error)) = other.run(&program) else {
        panic!("a second engine should start with an empty registry");
    };
    assert_eq!(error.kind, Some(ErrorKind::ModuleNotFoundError));
    let other_tools = register(&mut other, "tools");
    let answer = other.intern("answer").unwrap();
    other.set_attr(other_tools, answer, int(7)).unwrap();
    other.run(&program).unwrap();
    assert_eq!(other_output.take(), "True 7\n");
    vm.run(&program).unwrap();
    assert_eq!(output.take(), "True [42]\n");
}

#[test]
fn packages_prefer_attributes_then_fall_back_to_registered_children() {
    let (mut vm, _) = new_vm(true);
    let error = vm.register_module("pkg.tools", dict::new(&vm)).unwrap_err();
    assert!(vm.is_error(&error, ErrorKind::ModuleNotFoundError));
    let package = register(&mut vm, "pkg");
    let tools = register(&mut vm, "pkg.tools");
    let leaf = register(&mut vm, "pkg.tools.leaf");
    assert_eq!(vm.get_attr_str(package, "tools"), Ok(tools));
    assert_eq!(vm.get_attr_str(tools, "leaf"), Ok(leaf));
    let name = vm.get_attr_str(leaf, "__name__").unwrap();
    assert_eq!(vm.heap.str(name).unwrap().as_str(), "pkg.tools.leaf");

    let child = vm.intern("tools").unwrap();
    vm.set_attr(package, child, int(5)).unwrap();
    assert_eq!(vm.import_from(package, text(&vm, "tools")), Ok(int(5)));
    vm.delete_attr(package, child).unwrap();
    vm.collect();
    assert_eq!(vm.find_attr(package, child), Ok(None));
    assert_eq!(vm.import_from(package, text(&vm, "tools")), Ok(tools));
    let error = vm.import_from(package, text(&vm, "missing")).unwrap_err();
    assert!(vm.is_error(&error, ErrorKind::ImportError));
    assert!(!vm.is_error(&error, ErrorKind::ModuleNotFoundError));
    let exc = vm.materialize(error).unwrap();
    let name = vm.get_attr_str(exc, "name").unwrap();
    assert_eq!(vm.heap.str(name).unwrap().as_str(), "pkg");
    let msg = vm.get_attr_str(exc, "msg").unwrap();
    assert_eq!(
        vm.heap.str(msg).unwrap().as_str(),
        "cannot import name 'missing' from 'pkg' (unknown location)"
    );
}

#[test]
fn module_attributes_share_the_dictionary_even_for_dynamic_names() {
    let (mut vm, _) = new_vm(true);
    let namespace = dict::new(&vm);
    let tools = vm.register_module("tools", namespace).unwrap();
    assert_eq!(vm.get_attr_str(tools, "__dict__"), Ok(namespace));
    let key = text(&vm, "dynamic_name");
    dict::insert(&mut vm, namespace, key, int(1)).unwrap();
    assert_eq!(vm.get_attr_str(tools, "dynamic_name"), Ok(int(1)));
    vm.set_attr_value(tools, key, int(2)).unwrap();
    assert_eq!(dict::get(&mut vm, namespace, key), Ok(Some(int(2))));
    vm.delete_attr_value(tools, key).unwrap();
    assert_eq!(dict::get(&mut vm, namespace, key), Ok(None));
    let error = vm.register_module("tools", dict::new(&vm)).unwrap_err();
    assert!(vm.is_error(&error, ErrorKind::ValueError));
    assert_eq!(vm.import_module("tools"), Ok(tools));
    let error = vm.register_module("bad", Value::NONE).unwrap_err();
    assert!(vm.is_error(&error, ErrorKind::TypeError));
    for name in ["", ".bad", "bad..name", "bad."] {
        let error = vm.register_module(name, dict::new(&vm)).unwrap_err();
        assert!(vm.is_error(&error, ErrorKind::ValueError));
    }
}

#[test]
fn import_from_checks_both_inputs_before_overwriting_either() {
    let (mut vm, _) = new_vm(true);
    let tools = register(&mut vm, "tools");
    let answer = vm.intern("answer").unwrap();
    vm.set_attr(tools, answer, int(42)).unwrap();
    for (source, name) in [(0, 1), (0, 2), (1, 1), (2, 1), (0, 0)] {
        let main = module(
            3,
            vec![
                wide(Op::Import, 0, 0),
                wide(Op::LoadConst, 1, 0),
                abc(Op::ImportFrom, 0, source, name),
                wide(Op::StoreGlobal, 0, 0),
                abc(Op::Return, 0, 0, 0),
            ],
        );
        let program = program_with_names(
            &["alias"],
            &["tools"],
            vec![Constant::Str("answer".into())],
            vec![main],
        );
        let result = vm.run(&program);
        if (source, name) == (0, 1) {
            result.unwrap();
            let alias = vm.intern("alias").unwrap();
            assert_eq!(vm.interpreter.global(alias), int(42));
        } else {
            assert!(
                matches!(result, Err(RunError::Python(error)) if error.kind == Some(ErrorKind::TypeError))
            );
        }
    }
}
