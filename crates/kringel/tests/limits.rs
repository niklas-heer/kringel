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
