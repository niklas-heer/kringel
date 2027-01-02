//! Exercise each hierarchy before another call can populate its base classes.

use super::*;
use crate::error::{ChainLink, ErrorKind, RunError};
use crate::heap::{Bytes, ExceptionObject};

#[test]
fn each_exception_can_be_the_first_type_used() {
    for &kind in ErrorKind::ALL {
        let (mut vm, _) = new_vm(false);
        let id = kind.type_id();
        let main = module(
            1,
            vec![wide(Op::LoadGlobal, 0, 0), abc(Op::Return, 0, 0, 0)],
        );
        vm.run(&program(&[kind.class_name()], vec![], vec![main]))
            .unwrap();
        let symbol = vm.intern(kind.class_name()).unwrap();
        let class = vm.interpreter.global(symbol);
        let x = text(&vm, "x");
        let args = match kind {
            ErrorKind::UnicodeEncodeError | ErrorKind::UnicodeDecodeError => {
                let input = if kind == ErrorKind::UnicodeEncodeError {
                    x
                } else {
                    vm.heap.alloc(Bytes {
                        data: Box::new([0xff]),
                    })
                };
                vec![x, input, int(0), int(1), x]
            }
            _ => vec![x],
        };
        let value = vm.call(class, &args).unwrap();
        let actual = vm.get_attr_str(value, "args").unwrap();
        assert_eq!(vm.tuple(actual).unwrap(), args, "{kind:?}");
        assert_eq!(vm.get_attr_str(value, "__traceback__"), Ok(Value::NONE));
        assert_eq!(vm.type_of(value), id);
        assert!(vm.is_subclass(id, TypeId::BASE_EXCEPTION));
        assert!(
            vm.type_object(id)
                .mro
                .iter()
                .all(|&base| vm.type_object(base).filled)
        );
    }
}

#[test]
fn forwarding_preserves_identity_attributes_and_context() {
    let (mut vm, _) = new_vm(true);
    let id = class(&mut vm, "Failure", TypeId::BASE_EXCEPTION, &[]);
    let value = vm.call(vm.type_value(id), &[]).unwrap();
    let note = vm.intern("note").unwrap();
    vm.set_attr(value, note, text(&vm, "saved")).unwrap();
    let first = vm.raise_object(value);
    assert!(vm.is_error(&first, ErrorKind::BaseException));
    assert!(!vm.is_error(&first, ErrorKind::Exception));
    let second = vm.raise_object(value);
    vm.collect();
    assert_eq!(vm.materialize(first), Ok(value));
    vm.collect_and_check(&[value], &[]);
    assert_eq!(vm.materialize(second), Ok(value));
    let saved = vm.get_attr(value, note).unwrap();
    assert_eq!(vm.heap.str(saved).unwrap().as_str(), "saved");
    let invalid = vm.raise_object(int(3));
    assert!(vm.is_error(&invalid, ErrorKind::TypeError));
    assert_eq!(vm.materialize(Raised::Stopped), Err(Raised::Stopped));
}

#[test]
fn rust_callbacks_forward_the_inner_context_once() {
    let (mut vm, _) = new_vm(true);
    let outer = vm
        .materialize(Raised::new(ErrorKind::IndexError, "outer"))
        .unwrap();
    vm.interpreter.handled.push(outer);
    let cb = function(
        &vm,
        native!("cb", ANY, |vm, _| {
            let missing = Raised::key_error(vm, int(9));
            let inner = vm.materialize(missing)?;
            vm.interpreter.handled.push(inner);
            let value = vm.materialize(Raised::value_error("inside"))?;
            let error = vm.raise_object(value);
            vm.interpreter.handled.pop();
            Err(error)
        }),
    );
    let mapped = vm
        .call(vm.type_value(TypeId::MAP), &[cb, list(&vm, vec![int(1)])])
        .unwrap();
    let error = vm.call(vm.type_value(TypeId::LIST), &[mapped]).unwrap_err();
    vm.interpreter.handled.clear();
    vm.collect();
    let RunError::Python(error) = vm.run_error(error) else {
        panic!()
    };
    assert_eq!(error.type_name, "ValueError");
    assert_eq!(error.chain.len(), 2);
    assert_eq!(error.chain[0].link, ChainLink::Context);
    assert_eq!(error.chain[0].type_name, "KeyError");
    assert_eq!(error.chain[0].message, "9");
    assert_eq!(error.chain[1].type_name, "IndexError");
}

#[test]
fn cyclic_causes_and_nested_failures_leave_an_owned_error() {
    let error = {
        let (mut vm, _) = new_vm(true);
        let fail = method(
            &vm,
            native!("__str__", ANY, |vm, _| {
                let other = Raised::key_error(vm, int(1));
                vm.collect();
                Err(other)
            }),
        );
        let id = class(
            &mut vm,
            "Problem",
            TypeId::BASE_EXCEPTION,
            &[("__str__", fail)],
        );
        let value = vm.call(vm.type_value(id), &[]).unwrap();
        let cause = vm.materialize(Raised::type_error("cause")).unwrap();
        vm.object_mut::<ExceptionObject>(value).unwrap().cause = cause;
        vm.object_mut::<ExceptionObject>(cause).unwrap().cause = value;
        let error = vm.raise_object(value);
        vm.run_error(error)
    };
    let RunError::Python(error) = error else {
        panic!()
    };
    assert_eq!(error.type_name, "Problem");
    assert_eq!(error.kind, None);
    assert_eq!(error.message, "<exception str() failed>");
    assert_eq!(error.chain.len(), 1);
    assert_eq!(error.chain[0].link, ChainLink::Cause);
    assert_eq!(error.chain[0].message, "cause");
    assert!(error.to_string().contains("direct cause"));
}

#[test]
fn key_errors_delay_repr_and_keep_the_actual_key() {
    let (mut vm, _) = new_vm(true);
    let fail = method(
        &vm,
        native!("__repr__", ANY, |_, _| Err(Raised::value_error("bad key"))),
    );
    let key = object(&mut vm, &[("__repr__", fail)]);
    let error = Raised::key_error(&vm, key);
    assert!(vm.is_error(&error, ErrorKind::LookupError));
    vm.collect();
    let exc = vm.materialize(error.clone()).unwrap();
    let args = vm.object::<ExceptionObject>(exc).unwrap().args;
    assert_eq!(vm.tuple(args).unwrap(), [key]);
    let RunError::Python(error) = vm.run_error(error) else {
        panic!()
    };
    assert_eq!(error.kind, Some(ErrorKind::KeyError));
    assert_eq!(error.message, "<exception str() failed>");
}

#[test]
fn roots_are_engine_local_and_expire_even_when_collection_waits() {
    let (mut vm, _) = new_vm(false);
    let (mut other, _) = new_vm(false);
    let raised = Raised::key_error(&vm, int(1));
    assert!(!other.is_error(&raised, ErrorKind::BaseException));
    assert!(other.materialize(raised.clone()).is_err());
    drop(raised);
    vm.collect();
    let before = vm.heap.live_objects();
    vm.without_collection(|vm| {
        for _ in 0..500 {
            drop(Raised::key_error(vm, int(1)));
        }
        assert!(vm.interpreter.error_roots.len() < 100);
    });
    vm.collect();
    assert_eq!(vm.interpreter.error_roots.len(), 0);
    assert_eq!(vm.heap.live_objects(), before);
}

#[test]
fn assertion_keeps_its_argument_and_line_when_formatting_fails() {
    let (mut vm, _) = new_vm(true);
    let mut body = crate::interpreter::programs::function(
        "check",
        1,
        &["item"],
        1,
        vec![abc(Op::RaiseAssertion, 0, 1, 0), abc(Op::Return, 0, 0, 0)],
    );
    body.lines[0].line = 31;
    let check = python(&mut vm, vec![body])[0];
    let bad = method(
        &vm,
        native!("__str__", ANY, |_, _| Err(Raised::type_error("failed"))),
    );
    let item = object(&mut vm, &[("__str__", bad)]);
    let error = vm.call(check, &[item]).unwrap_err();
    vm.collect();
    let exc = vm.materialize(error.clone()).unwrap();
    let args = vm.get_attr_str(exc, "args").unwrap();
    assert_eq!(vm.tuple(args).unwrap(), [item]);
    let tb = vm.get_attr_str(exc, "__traceback__").unwrap();
    assert_eq!(vm.get_attr_str(tb, "tb_lineno"), Ok(int(31)));
    assert_eq!(vm.get_attr_str(tb, "tb_next"), Ok(Value::NONE));
    let RunError::Python(error) = vm.run_error(error) else {
        panic!()
    };
    assert_eq!(error.type_name, "AssertionError");
    assert_eq!(error.message, "<exception str() failed>");
    assert_eq!(error.traceback[0].line, 31);
}

#[test]
fn native_failures_keep_lookup_and_codec_details() {
    let (mut vm, _) = new_vm(true);
    let missing = crate::interpreter::programs::function(
        "lookup",
        0,
        &[],
        1,
        vec![wide(Op::LoadGlobal, 0, 0), abc(Op::Return, 0, 0, 0)],
    );
    let main = module(
        1,
        vec![
            wide(Op::MakeFunction, 0, 1),
            wide(Op::StoreGlobal, 0, 1),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    vm.run(&program(
        &["unknown", "lookup"],
        vec![],
        vec![main, missing],
    ))
    .unwrap();
    let name = vm.intern("lookup").unwrap();
    let raised = vm.call(vm.interpreter.global(name), &[]).unwrap_err();
    let exc = vm.materialize(raised).unwrap();
    let name = vm.get_attr_str(exc, "name").unwrap();
    assert_eq!(vm.heap.str(name).unwrap().as_str(), "unknown");

    let obj = list(&vm, vec![]);
    let raised = vm.get_attr_str(obj, "unknown").unwrap_err();
    let exc = vm.materialize(raised).unwrap();
    assert_eq!(vm.get_attr_str(exc, "obj"), Ok(obj));
    let name = vm.get_attr_str(exc, "name").unwrap();
    assert_eq!(vm.heap.str(name).unwrap().as_str(), "unknown");

    let input = text(&vm, "aé€");
    let raised = crate::types::str::encoding::encode(&vm, input, Some("ascii"), None).unwrap_err();
    vm.collect();
    let exc = vm.materialize(raised).unwrap();
    let args = vm.get_attr_str(exc, "args").unwrap();
    let args = vm.tuple(args).unwrap();
    assert_eq!(&args[1..4], &[input, int(1), int(3)]);
    assert_eq!(vm.get_attr_str(exc, "object"), Ok(input));
}

#[test]
fn an_explicit_raise_can_replace_context_without_creating_a_cycle() {
    let (mut vm, _) = new_vm(true);
    let first = vm.materialize(Raised::type_error("first")).unwrap();
    vm.interpreter.handled.push(first);
    let second = vm.materialize(Raised::value_error("second")).unwrap();
    vm.interpreter.handled.extend([second, Value::NONE]);
    vm.attach_context(first);
    let raised = vm.raise_object(first);
    vm.interpreter.handled.clear();
    vm.collect();
    assert_eq!(vm.get_attr_str(first, "__context__"), Ok(second));
    assert_eq!(vm.get_attr_str(second, "__context__"), Ok(Value::NONE));
    vm.object_mut::<ExceptionObject>(first)
        .unwrap()
        .suppress_context = true;
    let RunError::Python(error) = vm.run_error(raised) else {
        panic!()
    };
    assert_eq!(error.chain, []);
}

#[test]
fn memory_denial_during_exception_reporting_preserves_the_original_root() {
    let limit = usize::MAX - 1;
    let mut vm = Vm::try_new(crate::Engine::builder().options, limit).unwrap();
    let exc = vm.materialize(Raised::value_error("original")).unwrap();
    let error = vm.raise_object(exc);
    let account = std::sync::Arc::clone(vm.interrupt());
    let held = limit - account.retained();
    account.charge_memory(held).unwrap();
    assert_eq!(
        vm.run_error(error.clone()),
        RunError::Limit(crate::Limit::Memory)
    );
    assert!(!account.is_stop_requested());
    assert_eq!(vm.enter_repr(exc), Err(Raised::Stopped));
    assert!(account.take_memory_denial());
    account.release_memory(held);
    assert_eq!(vm.enter_repr(exc), Ok(true));
    vm.leave_repr(exc);
    vm.collect();
    assert!(vm.is_error(&error, ErrorKind::ValueError));
    assert!(matches!(vm.run_error(error.clone()), RunError::Python(p) if p.message == "original"));
    vm.collect();
    let live = account.retained();
    let copy = vm.raise_object(exc);
    assert_eq!(account.retained(), live + size_of::<[usize; 2]>());
    drop(copy);
    vm.collect();
    assert_eq!(account.retained(), live);
    drop(error);
}

#[test]
fn compilation_errors_keep_their_context_and_source_details() {
    use kringel_bytecode::{CompileError, CompileErrorKind, SyntaxLocation};

    let path = format!("pkg{}test.py", std::path::MAIN_SEPARATOR);
    let (mut vm, _) = new_vm(true);
    let outer = vm.materialize(Raised::value_error("outer")).unwrap();
    vm.interpreter.handled.push(outer);
    for (diagnostic, kind) in [
        (CompileErrorKind::Syntax, ErrorKind::SyntaxError),
        (CompileErrorKind::Indentation, ErrorKind::IndentationError),
        (CompileErrorKind::Tab, ErrorKind::TabError),
    ] {
        let error = CompileError {
            file: path.clone(),
            kind: diagnostic,
            message: "compiler message".to_owned(),
            line: 2,
            location: Some(Box::new(SyntaxLocation {
                line: 2,
                offset: 7,
                end_line: 2,
                end_offset: 8,
                text: Some("café =\n".to_owned()),
                message: Some("invalid syntax".to_owned()),
            })),
        };
        let raised = vm.compilation_error(error, "pass\ncafé =");
        vm.collect();
        assert!(vm.is_error(&raised, ErrorKind::SyntaxError));
        let exc = vm.materialize(raised.clone()).unwrap();
        assert_eq!(vm.type_of(exc), kind.type_id());
        assert_eq!(vm.get_attr_str(exc, "__context__"), Ok(outer));
        let args = vm.get_attr_str(exc, "args").unwrap();
        let &[msg, details] = vm.tuple(args).unwrap() else {
            panic!()
        };
        assert_eq!(vm.get_attr_str(exc, "msg"), Ok(msg));
        assert_eq!(vm.heap.str(msg).unwrap().as_str(), "invalid syntax");
        let fields = vm.tuple(details).unwrap();
        let &[file, line, offset, source, end_line, end_offset] = fields else {
            panic!()
        };
        assert_eq!(vm.heap.str(file).unwrap().as_str(), path);
        assert_eq!(vm.heap.str(source).unwrap().as_str(), "café =\n");
        assert_eq!(
            [line, offset, end_line, end_offset],
            [int(2), int(7), int(2), int(8)]
        );
        for (name, value) in [
            "filename",
            "lineno",
            "offset",
            "text",
            "end_lineno",
            "end_offset",
        ]
        .into_iter()
        .zip(fields.to_vec())
        {
            assert_eq!(vm.get_attr_str(exc, name), Ok(value));
        }
        let RunError::Python(report) = vm.run_error(raised) else {
            panic!()
        };
        assert_eq!(report.kind, Some(kind));
        assert_eq!(report.message, "invalid syntax (test.py, line 2)");
        assert_eq!(report.chain[0].kind, Some(ErrorKind::ValueError));
    }
}

#[test]
fn compilation_failures_without_a_location() {
    use kringel_bytecode::{CompileError, CompileErrorKind};

    let (mut vm, _) = new_vm(true);
    let error = CompileError {
        file: "test.py".to_owned(),
        kind: CompileErrorKind::Syntax,
        message: "source code cannot contain null bytes".to_owned(),
        line: 1,
        location: None,
    };
    let raised = vm.compilation_error(error.clone(), "x\0");
    let exc = vm.materialize(raised).unwrap();
    let msg = vm.get_attr_str(exc, "msg").unwrap();
    assert_eq!(
        vm.heap.str(msg).unwrap().as_str(),
        "source code string cannot contain null bytes"
    );
    assert_eq!(vm.get_attr_str(exc, "filename"), Ok(Value::NONE));
    let args = vm.get_attr_str(exc, "args").unwrap();
    assert_eq!(vm.tuple(args).unwrap(), &[msg]);
    let unsupported = CompileError {
        kind: CompileErrorKind::Unsupported,
        message: "a complex number is not supported yet".to_owned(),
        ..error
    };
    let raised = vm.compilation_error(unsupported, "1j");
    assert!(vm.is_error(&raised, ErrorKind::NotImplementedError));
    assert!(!vm.is_error(&raised, ErrorKind::SyntaxError));
}
