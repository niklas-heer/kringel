//! Host budgets are per entry and survive Python and Rust exception handlers.

#![cfg(feature = "compiler")]

use kringel::{Context, Engine, HostError, Limit, Module, RunError, compile};

#[test]
fn a_zero_step_limit_rejects_the_first_instruction() {
    let code = compile("x = 1", "first.py").unwrap();
    let mut engine = Engine::builder().step_limit(0).build().unwrap();
    assert_eq!(engine.run(&code), Err(RunError::Limit(Limit::Steps)));
    assert!(matches!(engine.get("x"), Err(HostError::UnknownGlobal(_))));
    engine.close().unwrap();
}

#[test]
fn converting_each_list_item_or_dictionary_entry_costs_a_step() {
    let mut vm = Engine::builder().step_limit(2).build().unwrap();
    assert_eq!(vm.call::<usize>("len", (vec![1, 2],)).unwrap(), 2);
    for result in [
        vm.call::<usize>("len", (vec![1, 2, 3],)),
        vm.call::<usize>("len", ([(1, 2), (3, 4), (5, 6)],)),
    ] {
        assert!(matches!(
            result,
            Err(HostError::Run(RunError::Limit(Limit::Steps)))
        ));
    }

    let mut tools = Module::new("tools");
    tools.function("many", || vec![1; 100]).unwrap();
    let mut vm = Engine::builder()
        .step_limit(40)
        .module(tools)
        .build()
        .unwrap();
    vm.run(
        &compile(
            "import tools\ndef items(): return [0] * 100\ndef via_rust(): return tools.many()",
            "items.py",
        )
        .unwrap(),
    )
    .unwrap();
    for name in ["items", "via_rust"] {
        assert!(matches!(
            vm.call::<Vec<i32>>(name, ()),
            Err(HostError::Run(RunError::Limit(Limit::Steps)))
        ));
    }
}

#[test]
fn neither_an_exception_handler_nor_a_rust_callback_can_hide_exhaustion() {
    let mut tools = Module::new("tools");
    tools
        .try_function("ignore", &[], |ctx: &mut Context<'_>| {
            let _ = ctx.call::<()>("looping", ());
            Ok(())
        })
        .unwrap();
    let code = compile(
        "import tools\n\
         def looping():\n    while True: pass\n\
         def ignore():\n    try: tools.ignore()\n    except BaseException: pass\n\
         def ok(): return 42\n\
         def many(): return sum(range(10000))",
        "limit.py",
    )
    .unwrap();
    let mut engine = Engine::builder()
        .step_limit(100)
        .module(tools)
        .build()
        .unwrap();
    engine.run(&code).unwrap();
    let ok = engine.get("ok").unwrap();
    for name in ["looping", "ignore", "many"] {
        assert!(matches!(
            engine.call::<()>(name, ()),
            Err(HostError::Run(RunError::Limit(Limit::Steps)))
        ));
        assert_eq!(engine.call_handle::<i64>(&ok, ()).unwrap(), 42);
    }
    engine.close().unwrap();
}

#[test]
fn setup_and_module_registration_share_the_memory_budget() {
    assert!(matches!(
        Engine::builder().memory_limit(0).build(),
        Err(HostError::Run(RunError::Limit(Limit::Memory)))
    ));
    let mut engine = Engine::builder()
        .memory_limit(1 << 20)
        .step_limit(1000)
        .build()
        .unwrap();
    let parent = engine.register(Module::new("tools")).unwrap();
    let mut oversized = Module::new("tools.extra");
    oversized.value("data", "x".repeat(1 << 20)).unwrap();
    assert!(matches!(
        engine.register(oversized),
        Err(HostError::Run(RunError::Limit(Limit::Memory)))
    ));
    engine.collect().unwrap();
    engine
        .run_in(&parent, &compile("value = 7", "parent.py").unwrap())
        .unwrap();
    engine.register(Module::new("tools.extra")).unwrap();
    engine
        .run(&compile("import tools.extra\nassert tools.value == 7", "main.py").unwrap())
        .unwrap();
}

#[test]
fn memory_survives_calls_and_collection_frees_space_for_retry() {
    let code = compile(
        "data = []\ndef keep(): data.append('x' * 32768)\ndef clear(): data.clear()\ndef count(): return len(data)",
        "retain.py",
    ).unwrap();
    let mut engine = Engine::builder().memory_limit(1 << 20).build().unwrap();
    engine.run(&code).unwrap();
    let mut count = 0;
    while count < 40 {
        match engine.call::<()>("keep", ()) {
            Ok(()) => count += 1,
            Err(HostError::Run(RunError::Limit(Limit::Memory))) => break,
            other => panic!("unexpected result {other:?}"),
        }
    }
    assert!((1..40).contains(&count));
    assert_eq!(engine.call::<i64>("count", ()).unwrap(), count);
    engine.call::<()>("clear", ()).unwrap();
    engine.collect().unwrap();
    engine.call::<()>("keep", ()).unwrap();
    assert_eq!(engine.call::<i64>("count", ()).unwrap(), 1);
    engine.close().unwrap();
}

#[test]
fn a_nested_callback_cannot_swallow_a_memory_limit() {
    let mut tools = Module::new("tools");
    tools
        .try_function("ignore", &[], |ctx: &mut Context<'_>| {
            let _ = ctx.call::<()>("allocate", ());
            Ok(())
        })
        .unwrap();
    let mut engine = Engine::builder()
        .module(tools)
        .memory_limit(1 << 20)
        .build()
        .unwrap();
    let program = compile(
        "import tools\ndef allocate():\n    try: x = [0] * 1000000\n    except BaseException: pass\ndef ok(): return 42\ndef nested(): tools.ignore()",
        "nested.py",
    ).unwrap();
    engine.run(&program).unwrap();
    for name in ["allocate", "nested"] {
        assert!(matches!(
            engine.call::<()>(name, ()),
            Err(HostError::Run(RunError::Limit(Limit::Memory)))
        ));
        assert_eq!(engine.call::<i64>("ok", ()).unwrap(), 42);
    }
}
