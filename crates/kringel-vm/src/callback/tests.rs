use super::*;
use crate::{Engine, RunError};

#[test]
fn nested_errors_retain_identity_and_reject_other_engines() {
    fn require_send<T: Send>() {}
    require_send::<CallbackError>();
    let mut vm = Engine::builder().collect_always(true).build().0;
    let original = vm.materialize(Raised::value_error("original")).unwrap();
    let error = vm.raise_object(original);
    let error = CallbackError::capture(&mut vm, error);
    vm.collect();
    let restored = error.raise(&mut vm);
    assert_eq!(vm.materialize(restored.clone()).unwrap(), original);
    let other = CallbackError::capture(&mut vm, restored);
    let mut fresh = Engine::builder().build().0;
    let invalid = other.raise(&mut fresh);
    assert!(fresh.is_error(&invalid, ErrorKind::RuntimeError));
}

#[test]
fn a_callback_can_keep_calling_python_after_a_conversion_failure() {
    let mut engine = Engine::builder().collect_always(true).build();
    let len = engine.get("len").unwrap();
    engine
        .0
        .with_entry(|vm| {
            let mut ctx = Context::new(vm);
            let overflow = ctx.call::<u8>("len", ("a".repeat(256),)).unwrap_err();
            let raised = overflow.raise(ctx.vm);
            assert!(ctx.vm.is_error(&raised, ErrorKind::OverflowError));
            let bad = ctx.call_handle::<String>(&len, ("abc",)).unwrap_err();
            let raised = bad.raise(ctx.vm);
            assert!(ctx.vm.is_error(&raised, ErrorKind::TypeError));
            let good = ctx.call_handle::<usize>(&len, ("αβγ",)).unwrap();
            assert_eq!(good, 3);
            Ok::<_, RunError>(())
        })
        .unwrap();
}

#[test]
fn a_callback_cannot_erase_a_stop_by_ignoring_the_error() {
    let mut engine = Engine::builder().build();
    let stop = engine.stop_handle();
    let result = engine.0.with_entry(|vm| {
        let mut ctx = Context::new(vm);
        stop.stop();
        assert!(ctx.check_stop().is_err());
        assert!(ctx.call::<usize>("len", ("hi",)).is_err());
        Ok::<_, RunError>(())
    });
    assert_eq!(result, Err(RunError::Stopped));
    assert_eq!(engine.call::<usize>("len", ("hi",)).unwrap(), 2);
}

#[test]
fn the_callback_slot_rejects_recursion_and_restores_captured_state() {
    let mut engine = Engine::builder().collect_always(true).build();
    let mut calls = 0;
    let callback = Fallible::wrap(move |ctx: &mut Context<'_>, n: u32| {
        calls += 1;
        if n == 0 {
            ctx.call::<u32>("f", (1,))?;
        }
        Ok(calls)
    });
    let vm = &mut engine.0;
    let value = callback.install(vm, "tools", "f", Some(&["n"])).unwrap();
    let name = vm.intern("f").unwrap();
    vm.interpreter.set_global(name, value).unwrap();
    let result = engine.call::<u32>("f", (0,));
    let Err(HostError::Run(RunError::Python(error))) = result else {
        panic!("same mutable callback ran recursively");
    };
    assert_eq!(error.kind, Some(ErrorKind::RuntimeError));
    assert_eq!(engine.call_kw::<u32>("f", (), [("n", 2)]).unwrap(), 2);
}

#[test]
fn a_callback_can_reenter_before_reading_a_keyword_list_again() {
    let mut engine = Engine::builder().collect_always(true).build();
    let callback = Fallible::wrap(|ctx: &mut Context<'_>, items: Handle| {
        ctx.call::<Vec<i64>>("list", (vec![1, 2, 3],))?;
        ctx.call::<usize>("len", (items,))
    });
    let vm = &mut engine.0;
    let value = callback
        .install(vm, "tools", "size", Some(&["items"]))
        .unwrap();
    let name = vm.intern("size").unwrap();
    vm.interpreter.set_global(name, value).unwrap();
    assert_eq!(
        engine
            .call_kw::<usize>("size", (), [("items", vec!["a", "b"])])
            .unwrap(),
        2
    );
}

#[test]
fn the_collector_releases_a_closure_once_its_last_reference_is_gone() {
    use std::sync::Arc;
    let marker = Arc::new(());
    let capture = Arc::clone(&marker);
    let callback = Infallible::wrap(move || Arc::strong_count(&capture));
    let mut engine = Engine::builder().collect_always(true).build();
    let vm = &mut engine.0;
    let function = callback.install(vm, "tools", "refs", None).unwrap();
    let name = vm.intern("refs").unwrap();
    vm.interpreter.set_global(name, function).unwrap();
    let handle = engine.get("refs").unwrap();
    engine.0.interpreter.set_global(name, Value::NONE).unwrap();
    engine.collect().unwrap();
    assert_eq!(engine.call_handle::<usize>(&handle, ()).unwrap(), 2);
    drop(handle);
    engine.collect().unwrap();
    assert_eq!(Arc::strong_count(&marker), 1);
    engine.close().unwrap();
    assert_eq!(Arc::strong_count(&marker), 1);
}

#[cfg(panic = "unwind")]
#[test]
fn an_unwinding_host_can_use_its_callback_again() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let mut first = true;
    let callback = Infallible::wrap(move || {
        assert!(!std::mem::take(&mut first), "first call");
        42
    });
    let mut engine = Engine::builder().build();
    let vm = &mut engine.0;
    let function = callback.install(vm, "tools", "retry", None).unwrap();
    let name = vm.intern("retry").unwrap();
    vm.interpreter.set_global(name, function).unwrap();
    assert!(catch_unwind(AssertUnwindSafe(|| engine.call::<i32>("retry", ()))).is_err());
    assert_eq!(engine.call::<i32>("retry", ()).unwrap(), 42);
}

#[test]
fn a_foreign_handle_in_a_callback_result_raises_type_error() {
    let foreign = Engine::builder().build().get("len").unwrap();
    let callback = Infallible::wrap(move || vec![(foreign.clone(),)]);
    let mut engine = Engine::builder().collect_always(true).build();
    let vm = &mut engine.0;
    let function = callback.install(vm, "tools", "invalid", None).unwrap();
    let name = vm.intern("invalid").unwrap();
    vm.interpreter.set_global(name, function).unwrap();
    let Err(HostError::Run(RunError::Python(error))) = engine.call::<Handle>("invalid", ()) else {
        panic!("expected an invalid result");
    };
    assert_eq!(error.kind, Some(ErrorKind::TypeError));
    assert_eq!(engine.call::<usize>("len", ("hi",)).unwrap(), 2);
}
