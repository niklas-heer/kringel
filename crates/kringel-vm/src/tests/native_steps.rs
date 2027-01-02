//! Exact step budgets for operations that can run without fetching bytecode.

use super::*;
use crate::{Limit, RunError};

fn call(vm: &mut Vm, name: &str, arguments: &[Value]) -> Result<Value, Raised> {
    let name = vm.intern(name)?;
    vm.call(vm.interpreter.global(name), arguments)
}

fn run(
    vm: &mut Vm,
    steps: u64,
    body: impl FnOnce(&mut Vm) -> Result<Value, Raised>,
) -> Result<Value, RunError> {
    vm.step_limit = Some(steps);
    vm.with_entry(|vm| {
        let result = vm.without_collection(body);
        vm.finish(result)
    })
}

fn boundary(steps: u64, expected: Value, body: impl Fn(&mut Vm) -> Result<Value, Raised>) {
    let (mut vm, _) = new_vm(false);
    if let Some(short) = steps.checked_sub(1) {
        assert_eq!(
            run(&mut vm, short, &body),
            Err(RunError::Limit(Limit::Steps))
        );
    }
    assert_eq!(run(&mut vm, steps, body), Ok(expected));
}

#[test]
fn consuming_and_probing_for_exhaustion() {
    boundary(0, int(0), |vm| call(vm, "sum", &[list(vm, vec![])]));
    for name in ["sum", "min", "max"] {
        let expected = match name {
            "sum" => 6.5,
            "min" => 1.0,
            _ => 3.5,
        };
        for via_iter in [false, true] {
            boundary(3, Value::float(expected), |vm| {
                let values = list(vm, vec![int(2), Value::float(3.5), Value::float(1.0)]);
                let source = if via_iter { vm.iter(values)? } else { values };
                call(vm, name, &[source])
            });
        }
    }
    boundary(2, Value::TRUE, |vm| {
        call(vm, "any", &[list(vm, vec![int(0), int(1), int(2)])])
    });
    boundary(2, Value::FALSE, |vm| {
        call(vm, "all", &[list(vm, vec![int(1), int(0), int(2)])])
    });
    boundary(3, int(3), |vm| call(vm, "max", &[int(1), int(3), int(2)]));
}

#[test]
fn an_unpaid_item_stays_in_the_iterator() {
    let (mut vm, _) = new_vm(false);
    let values = list(&vm, vec![int(1), int(2)]);
    let iterator = vm.iter(values).unwrap();
    assert_eq!(
        run(&mut vm, 1, |vm| call(vm, "sum", &[iterator])),
        Err(RunError::Limit(Limit::Steps))
    );
    assert_eq!(
        run(&mut vm, 1, |vm| call(vm, "next", &[iterator])),
        Ok(int(2))
    );
    assert_eq!(
        run(&mut vm, 0, |vm| call(vm, "next", &[iterator, int(9)])),
        Ok(int(9))
    );
}

#[test]
fn native_adapters_count_inputs_including_rejected_items() {
    boundary(3, int(7), |vm| {
        let source = list(vm, vec![int(0), int(0), int(7)]);
        let filter = call(vm, "filter", &[Value::NONE, source])?;
        call(vm, "next", &[filter])
    });
    // Two input iterables at construction and two items from each.
    boundary(6, int(2), |vm| {
        let pair = vm.heap.alloc_tuple(&[int(3), int(4)])?;
        let zip = call(vm, "zip", &[pair, pair])?;
        vm.fold(zip, int(0), count)
    });
}

#[test]
fn endless_native_filter_stops_without_a_request_and_the_vm_is_reusable() {
    let (mut vm, _) = new_vm(true);
    let source = function(
        &vm,
        native!("zero", Parameters::NONE, |vm, _| {
            let name = vm.intern("calls")?;
            let calls = vm.interpreter.global(name).as_small_int().unwrap();
            assert!(calls < 20, "filter ignored its step budget");
            vm.interpreter.set_global(name, int(calls.strict_add(1)))?;
            Ok(int(0))
        }),
    );
    let calls = vm.intern("calls").unwrap();
    vm.interpreter.set_global(calls, int(0)).unwrap();
    let endless = call(&mut vm, "iter", &[source, Value::NONE]).unwrap();
    let filter = call(&mut vm, "filter", &[Value::NONE, endless]).unwrap();
    assert_eq!(
        run(&mut vm, 5, |vm| call(vm, "next", &[filter])),
        Err(RunError::Limit(Limit::Steps))
    );
    assert_eq!(vm.interpreter.global(calls), int(6));
    assert_eq!(run(&mut vm, 0, |_| Ok(int(1))), Ok(int(1)));
}

#[test]
fn unpack_charges_each_item_once_even_when_the_source_overlaps_a_target() {
    for op in [Op::Unpack, Op::UnpackRest] {
        let count = if op == Op::Unpack { 3 } else { 0x0101 };
        for via_iter in [false, true] {
            let (mut vm, _) = new_vm(true);
            let name = vm.intern("source").unwrap();
            let body = module(
                3,
                vec![
                    wide(Op::LoadGlobal, 1, 0),
                    abc(op, 0, 1, count),
                    abc(Op::Return, 0, 0, 0),
                ],
            );
            let code = program(&["source"], vec![], vec![body]);
            // Three instructions and three items.
            for steps in [5, 6] {
                let source = list(&vm, vec![int(4), int(5), int(6)]);
                let source = if via_iter {
                    vm.iter(source).unwrap()
                } else {
                    source
                };
                vm.interpreter.set_global(name, source).unwrap();
                vm.step_limit = Some(steps);
                let result = vm.run(&code);
                if steps == 5 {
                    assert_eq!(result, Err(RunError::Limit(Limit::Steps)));
                } else {
                    assert_eq!(result, Ok(()));
                }
            }
        }
    }
}

#[test]
fn fast_copies_searches_and_table_walks() {
    for via_iter in [false, true] {
        boundary(3, int(3), |vm| {
            let source = vm.heap.alloc_tuple(&[int(1), int(2), int(3)])?;
            let source = if via_iter { vm.iter(source)? } else { source };
            let copied = vm.list_from(source)?;
            call(vm, "len", &[copied])
        });
    }
    boundary(2, Value::TRUE, |vm| {
        let values = list(vm, vec![int(1), int(2), int(3)]);
        vm.contains(values, int(2)).map(Value::bool)
    });
    boundary(2, int(2), |vm| {
        let source = crate::types::dict::new(vm);
        crate::types::dict::insert(vm, source, int(1), int(8))?;
        crate::types::dict::insert(vm, source, int(2), int(9))?;
        let result = call(vm, "dict", &[source])?;
        call(vm, "len", &[result])
    });
}

#[test]
fn for_iter_charges_list_tuple_and_range_items_on_the_fast_path() {
    let code = program(
        &["source"],
        vec![],
        vec![module(
            2,
            vec![
                wide(Op::LoadGlobal, 0, 0),
                abc(Op::ForIter, 1, 0, 0),
                wide(Op::Jump, 0, 0),
                abc(Op::Return, 0, 0, 0),
            ],
        )],
    );
    let (mut vm, _) = new_vm(true);
    let name = vm.intern("source").unwrap();
    for kind in 0..3 {
        // A successful ForIter skips the jump. Three instructions plus one item.
        for steps in [3, 4] {
            let items = match kind {
                0 => vm.heap.alloc_tuple(&[int(1)]).unwrap(),
                1 => list(&vm, vec![int(1)]),
                _ => call(&mut vm, "range", &[int(1)]).unwrap(),
            };
            let iterator = vm.iter(items).unwrap();
            vm.interpreter.set_global(name, iterator).unwrap();
            vm.step_limit = Some(steps);
            let result = vm.run(&code);
            if steps == 3 {
                assert_eq!(result, Err(RunError::Limit(Limit::Steps)));
            } else {
                assert_eq!(result, Ok(()));
            }
        }
    }
}

#[test]
fn native_range_and_tuple_hashing() {
    boundary(4, int(6), |vm| {
        let range = call(vm, "range", &[int(4)])?;
        call(vm, "sum", &[range])
    });
    boundary(3, Value::NONE, |vm| {
        let dict = crate::types::dict::new(vm);
        let key = vm.heap.alloc_tuple(&[int(3), int(4), int(5)])?;
        crate::types::dict::insert(vm, dict, key, int(7))?;
        Ok(Value::NONE)
    });
}

#[test]
fn native_text_loops_count_items_once() {
    for input in ["a,b,c", "α,β,γ"] {
        boundary(3, int(3), |vm| {
            let split = vm.get_attr_str(text(vm, input), "split")?;
            let result = vm.call(split, &[text(vm, ",")])?;
            call(vm, "len", &[result])
        });
    }
    boundary(2, Value::FALSE, |vm| {
        let is_alpha = vm.get_attr_str(text(vm, "α2b"), "isalpha")?;
        vm.call(is_alpha, &[])
    });
    for via_iter in [false, true] {
        boundary(2, int(3), |vm| {
            let join = vm.get_attr_str(text(vm, ","), "join")?;
            let values = list(vm, vec![text(vm, "a"), text(vm, "b")]);
            let items = if via_iter { vm.iter(values)? } else { values };
            let result = vm.call(join, &[items])?;
            call(vm, "len", &[result])
        });
    }
}

#[test]
fn byte_search_charges_rejected_candidates_and_a_match() {
    boundary(3, int(2), |vm| {
        let data = crate::types::bytes::try_new(vm, b"aaab".to_vec())?;
        let part = crate::types::bytes::try_new(vm, b"ab".to_vec())?;
        let find = vm.get_attr_str(data, "find")?;
        vm.call(find, &[part])
    });
}

#[test]
fn invalid_arguments_still_fail_before_an_oversized_result() {
    let (mut vm, _) = new_vm(false);
    let convert = vm.get_attr_str(int(-1), "to_bytes").unwrap();
    let error = vm.call(convert, &[int(1 << 40)]).unwrap_err();
    assert!(vm.is_error(&error, crate::ErrorKind::OverflowError));
    let pad = vm.get_attr_str(text(&vm, ""), "ljust").unwrap();
    let error = vm.call(pad, &[int(1 << 40), int(0)]).unwrap_err();
    assert!(vm.is_error(&error, crate::ErrorKind::TypeError));
}
